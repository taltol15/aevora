//! TLS for the kernel's TCP client, so `fetch` can open `https://` pages.
//!
//! rustls does the protocol (TLS 1.3 and 1.2) in `no_std` mode, with portable
//! RustCrypto primitives. Certificates are checked against Mozilla's root
//! store, the real-time clock decides whether they are still valid, and keys
//! come from the hardware entropy driver. rustls's "unbuffered" API keeps all
//! I/O on our side: it says what to send and what it needs, and we move the
//! bytes over the kernel's own TCP.
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::time::Duration;

use rustls::client::UnbufferedClientConnection;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::time_provider::TimeProvider;
use rustls::unbuffered::{ConnectionState, EncodeError, EncryptError, UnbufferedStatus};
use rustls::{CertificateError, ClientConfig, RootCertStore};
use spin::Mutex;

use crate::net::{self, Error, Tcp, TlsFailure};
use crate::{rtc, serial_println, virtio};

// ── Randomness for the crypto crates ───────────────────────────────────────

fn rdrand() -> Option<u64> {
    // CPUID.1:ECX bit 30 says RDRAND exists.
    let ecx = core::arch::x86_64::__cpuid(1).ecx;
    if ecx & (1 << 30) == 0 {
        return None;
    }
    for _ in 0..10 {
        let (v, ok): (u64, u8);
        unsafe { core::arch::asm!("rdrand {}", "setc {}", out(reg) v, out(reg_byte) ok, options(nomem, nostack)) };
        if ok == 1 {
            return Some(v);
        }
    }
    None
}

fn kernel_random(buf: &mut [u8]) -> Result<(), getrandom::Error> {
    if buf.chunks_mut(4096).all(|c| virtio::random(c).is_ok()) {
        return Ok(());
    }
    for chunk in buf.chunks_mut(8) {
        let v = rdrand().ok_or(getrandom::Error::UNSUPPORTED)?.to_le_bytes();
        chunk.copy_from_slice(&v[..chunk.len()]);
    }
    Ok(())
}

getrandom::register_custom_getrandom!(kernel_random);

// ── Configuration ──────────────────────────────────────────────────────────

#[derive(Debug)]
struct RealTimeClock;

impl TimeProvider for RealTimeClock {
    fn current_time(&self) -> Option<UnixTime> {
        Some(UnixTime::since_unix_epoch(Duration::from_secs(rtc::now().unix())))
    }
}

/// Extra trust anchors (DER). Only the self-test boot adds one.
static EXTRA_ROOTS: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());
static CONFIG: Mutex<Option<Arc<ClientConfig>>> = Mutex::new(None);

pub fn add_trust_anchor(der: &[u8]) {
    EXTRA_ROOTS.lock().push(der.to_vec());
    *CONFIG.lock() = None;
}

pub fn root_count() -> usize {
    webpki_roots::TLS_SERVER_ROOTS.len() + EXTRA_ROOTS.lock().len()
}

fn config() -> Result<Arc<ClientConfig>, Error> {
    if let Some(c) = CONFIG.lock().as_ref() {
        return Ok(c.clone());
    }
    let mut roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    for der in EXTRA_ROOTS.lock().iter() {
        roots.add(CertificateDer::from(der.clone())).map_err(|_| Error::Tls(TlsFailure::BadCertificate))?;
    }
    let config = ClientConfig::builder_with_details(Arc::new(rustls_rustcrypto::provider()), Arc::new(RealTimeClock))
        .with_safe_default_protocol_versions()
        .map_err(|_| Error::Tls(TlsFailure::Handshake))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let config = Arc::new(config);
    *CONFIG.lock() = Some(config.clone());
    Ok(config)
}

fn failure(e: rustls::Error) -> Error {
    serial_println!("tls: {e}");
    Error::Tls(match e {
        rustls::Error::InvalidCertificate(c) => match c {
            CertificateError::UnknownIssuer => TlsFailure::UnknownIssuer,
            CertificateError::Expired | CertificateError::NotValidYet => TlsFailure::Expired,
            CertificateError::ExpiredContext { .. } | CertificateError::NotValidYetContext { .. } => TlsFailure::Expired,
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => TlsFailure::NameMismatch,
            _ => TlsFailure::BadCertificate,
        },
        rustls::Error::AlertReceived(_) => TlsFailure::Alert,
        _ => TlsFailure::Handshake,
    })
}

// ── A TLS connection ───────────────────────────────────────────────────────

/// What one round of rustls's state machine produced.
enum Progress {
    /// New plaintext is in `plain`.
    Data,
    /// The handshake is done and nothing is pending.
    Ready,
    /// Our payload was encrypted and sent.
    Written,
    /// rustls needs more bytes from the network.
    NeedInput,
    Closed,
}

/// TLS over one of the kernel's TCP connections.
pub struct TlsStream {
    conn: UnbufferedClientConnection,
    tcp: Tcp,
    incoming: Vec<u8>,
    in_used: usize,
    outgoing: Vec<u8>,
    out_used: usize,
    /// Decrypted bytes not handed out yet.
    plain: Vec<u8>,
    eof: bool,
}

impl TlsStream {
    /// Run the handshake (certificate checked) over `tcp`.
    pub async fn connect(tcp: Tcp, host: &str) -> Result<TlsStream, Error> {
        let name = ServerName::try_from(alloc::string::String::from(host)).map_err(|_| Error::BadAddress)?;
        let conn = UnbufferedClientConnection::new(config()?, name).map_err(failure)?;
        let mut s = TlsStream { conn, tcp, incoming: vec![0; 16 * 1024], in_used: 0, outgoing: vec![0; 16 * 1024], out_used: 0, plain: Vec::new(), eof: false };
        loop {
            match s.pump(None).await? {
                Progress::Ready | Progress::Data => return Ok(s),
                Progress::NeedInput => s.fill(10_000).await?,
                Progress::Closed | Progress::Written => return Err(Error::Tls(TlsFailure::Handshake)),
            }
        }
    }

    pub fn tcp(&self) -> Tcp {
        self.tcp
    }

    /// One pass of the state machine. Sends whatever rustls wants sent.
    async fn pump(&mut self, payload: Option<&[u8]>) -> Result<Progress, Error> {
        loop {
            let TlsStream { conn, incoming, in_used, outgoing, out_used, plain, .. } = self;
            let UnbufferedStatus { mut discard, state } = conn.process_tls_records(&mut incoming[..*in_used]);
            let mut transmit = false;
            let result = match state.map_err(failure)? {
                ConnectionState::ReadTraffic(mut traffic) => {
                    while let Some(record) = traffic.next_record() {
                        let record = record.map_err(failure)?;
                        discard += record.discard;
                        plain.extend_from_slice(record.payload);
                    }
                    Some(Progress::Data)
                }
                ConnectionState::EncodeTlsData(mut encode) => {
                    let n = loop {
                        match encode.encode(&mut outgoing[*out_used..]) {
                            Ok(n) => break n,
                            Err(EncodeError::InsufficientSize(s)) => outgoing.resize(*out_used + s.required_size, 0),
                            Err(EncodeError::AlreadyEncoded) => break 0,
                        }
                    };
                    *out_used += n;
                    None
                }
                ConnectionState::TransmitTlsData(t) => {
                    // rustls only needs to hear that it went out; the bytes are in `outgoing`.
                    t.done();
                    transmit = true;
                    None
                }
                ConnectionState::BlockedHandshake => Some(Progress::NeedInput),
                ConnectionState::WriteTraffic(mut write) => match payload {
                    Some(data) => {
                        let n = loop {
                            match write.encrypt(data, &mut outgoing[*out_used..]) {
                                Ok(n) => break n,
                                Err(EncryptError::InsufficientSize(s)) => outgoing.resize(*out_used + s.required_size, 0),
                                Err(_) => return Err(Error::Tls(TlsFailure::Handshake)),
                            }
                        };
                        *out_used += n;
                        transmit = true;
                        Some(Progress::Written)
                    }
                    None => Some(Progress::Ready),
                },
                ConnectionState::PeerClosed | ConnectionState::Closed => Some(Progress::Closed),
                _ => Some(Progress::NeedInput),
            };
            if discard > 0 {
                incoming.copy_within(discard..*in_used, 0);
                *in_used -= discard;
            }
            if transmit && *out_used > 0 {
                let n = *out_used;
                *out_used = 0;
                net::tcp_send(self.tcp, &self.outgoing[..n]).await?;
            }
            if let Some(p) = result {
                return Ok(p);
            }
        }
    }

    /// Read more ciphertext from TCP (waits up to `ms`).
    async fn fill(&mut self, ms: u64) -> Result<(), Error> {
        if self.eof {
            return Err(Error::Reset);
        }
        match net::tcp_recv_some(self.tcp, ms).await? {
            Some(data) => {
                if self.in_used + data.len() > self.incoming.len() {
                    self.incoming.resize(self.in_used + data.len(), 0);
                }
                self.incoming[self.in_used..self.in_used + data.len()].copy_from_slice(&data);
                self.in_used += data.len();
                Ok(())
            }
            None => {
                self.eof = true;
                Ok(())
            }
        }
    }

    pub async fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        loop {
            match self.pump(Some(data)).await? {
                Progress::Written => return Ok(()),
                Progress::Closed => return Err(Error::Reset),
                Progress::NeedInput => self.fill(10_000).await?,
                Progress::Data | Progress::Ready => {} // got data first; try again
            }
        }
    }

    /// Some decrypted bytes; `Ok(None)` once the other side has closed.
    /// `Err(Error::NoAnswer)` if nothing came within `ms`.
    pub async fn read(&mut self, ms: u64) -> Result<Option<Vec<u8>>, Error> {
        loop {
            if !self.plain.is_empty() {
                return Ok(Some(core::mem::take(&mut self.plain)));
            }
            match self.pump(None).await? {
                Progress::Data => continue,
                Progress::Closed => return Ok(None),
                Progress::Ready | Progress::NeedInput | Progress::Written => {
                    if self.eof {
                        return Ok(None);
                    }
                    self.fill(ms).await?;
                }
            }
        }
    }

    /// Say goodbye (close_notify) and close the TCP connection.
    pub async fn close(mut self) {
        let mut buf = vec![0u8; 256];
        let n = match self.conn.process_tls_records(&mut []).state {
            Ok(ConnectionState::WriteTraffic(mut w)) => w.queue_close_notify(&mut buf).unwrap_or(0),
            _ => 0,
        };
        if n > 0 {
            let _ = net::tcp_send(self.tcp, &buf[..n]).await;
        }
        net::tcp_close(self.tcp).await;
    }
}

/// Open TLS over `tcp` to `host`, send `request`, and return everything the
/// server answers until it closes. (The caller closes the TCP connection.)
pub async fn exchange(tcp: Tcp, host: &str, request: &[u8]) -> Result<Vec<u8>, Error> {
    let mut s = TlsStream::connect(tcp, host).await?;
    s.write(request).await?;
    let mut response = Vec::new();
    loop {
        match s.read(10_000).await {
            Ok(Some(data)) => response.extend_from_slice(&data),
            Ok(None) => break,
            // Many servers just close the TCP connection after the response.
            Err(Error::Reset) if !response.is_empty() => break,
            Err(e) => return Err(e),
        }
    }
    Ok(response)
}
