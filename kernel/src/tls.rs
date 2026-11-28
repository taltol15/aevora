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

use crate::net::{self, Error, TlsFailure};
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

// ── A request over TLS ─────────────────────────────────────────────────────

/// Open TLS over the current TCP connection to `host`, send `request`, and
/// return everything the server answers until it closes.
pub async fn exchange(host: &str, request: &[u8]) -> Result<Vec<u8>, Error> {
    let name = ServerName::try_from(alloc::string::String::from(host)).map_err(|_| Error::BadAddress)?;
    let mut conn = UnbufferedClientConnection::new(config()?, name).map_err(failure)?;
    let mut incoming = vec![0u8; 16 * 1024];
    let mut in_used = 0;
    let mut outgoing = vec![0u8; 16 * 1024];
    let mut out_used = 0;
    let mut sent = false;
    let mut eof = false;
    let mut response = Vec::new();

    loop {
        let UnbufferedStatus { mut discard, state } = conn.process_tls_records(&mut incoming[..in_used]);
        let mut need_input = false;
        let mut finished = false;
        let mut transmit = false;
        match state.map_err(failure)? {
            ConnectionState::ReadTraffic(mut traffic) => {
                while let Some(record) = traffic.next_record() {
                    let record = record.map_err(failure)?;
                    discard += record.discard;
                    response.extend_from_slice(record.payload);
                }
            }
            ConnectionState::EncodeTlsData(mut encode) => {
                let n = loop {
                    match encode.encode(&mut outgoing[out_used..]) {
                        Ok(n) => break n,
                        Err(EncodeError::InsufficientSize(s)) => outgoing.resize(out_used + s.required_size, 0),
                        Err(EncodeError::AlreadyEncoded) => break 0,
                    }
                };
                out_used += n;
            }
            ConnectionState::TransmitTlsData(t) => {
                // rustls only needs to hear that it went out; the bytes are in `outgoing`.
                t.done();
                transmit = true;
            }
            ConnectionState::BlockedHandshake => need_input = true,
            ConnectionState::WriteTraffic(mut write) => {
                if sent {
                    need_input = true;
                } else {
                    let n = loop {
                        match write.encrypt(request, &mut outgoing[out_used..]) {
                            Ok(n) => break n,
                            Err(EncryptError::InsufficientSize(s)) => outgoing.resize(out_used + s.required_size, 0),
                            Err(_) => return Err(Error::Tls(TlsFailure::Handshake)),
                        }
                    };
                    out_used += n;
                    sent = true;
                    transmit = true;
                }
            }
            ConnectionState::PeerClosed | ConnectionState::Closed => finished = true,
            _ => need_input = true,
        }
        if discard > 0 {
            incoming.copy_within(discard..in_used, 0);
            in_used -= discard;
        }
        if transmit && out_used > 0 {
            net::tcp_send(&outgoing[..out_used]).await?;
            out_used = 0;
        }
        if finished {
            break;
        }
        if need_input {
            if eof {
                // Many servers just close the TCP connection after the response.
                if sent {
                    break;
                }
                return Err(Error::Reset);
            }
            match net::tcp_recv_some(10_000).await? {
                Some(data) => {
                    if in_used + data.len() > incoming.len() {
                        incoming.resize(in_used + data.len(), 0);
                    }
                    incoming[in_used..in_used + data.len()].copy_from_slice(&data);
                    in_used += data.len();
                }
                None => eof = true,
            }
        }
    }
    Ok(response)
}
