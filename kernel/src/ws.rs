//! A WebSocket client (RFC 6455) over the kernel's TCP, or TLS for wss://.
//! Used for live file sync with Aevora Cloud.
use alloc::string::String;
use alloc::vec::Vec;

use crate::net::{self, Error, Tcp};
use crate::tls::TlsStream;

/// The byte stream under the WebSocket.
enum Stream {
    Plain(Tcp),
    Tls(TlsStream),
}

impl Stream {
    async fn write(&mut self, data: &[u8]) -> Result<(), Error> {
        match self {
            Stream::Plain(t) => net::tcp_send(*t, data).await,
            Stream::Tls(s) => s.write(data).await,
        }
    }

    async fn read(&mut self, ms: u64) -> Result<Option<Vec<u8>>, Error> {
        match self {
            Stream::Plain(t) => net::tcp_recv_some(*t, ms).await,
            Stream::Tls(s) => s.read(ms).await,
        }
    }

    async fn close(self) {
        match self {
            Stream::Plain(t) => net::tcp_close(t).await,
            Stream::Tls(s) => s.close().await,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
    /// The server closed the connection.
    Close,
}

pub struct WebSocket {
    stream: Stream,
    buf: Vec<u8>,
    fragments: Vec<u8>,
    fragment_text: bool,
}

const MAX_MESSAGE: usize = 1024 * 1024;

// ── SHA-1 and Base64, only for the handshake ───────────────────────────────

pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = data.to_vec();
    let bits = (data.len() as u64) * 8;
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bits.to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(block[4 * i..4 * i + 4].try_into().unwrap());
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, v) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

pub fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The Sec-WebSocket-Accept a server must answer for `key`.
pub fn accept_for(key: &str) -> String {
    let mut s = String::from(key);
    s.push_str("258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    base64(&sha1(s.as_bytes()))
}

/// Encode one client frame (clients always mask).
pub fn frame(opcode: u8, payload: &[u8], mask: [u8; 4]) -> Vec<u8> {
    let mut f = Vec::with_capacity(payload.len() + 14);
    f.push(0x80 | opcode);
    match payload.len() {
        n if n < 126 => f.push(0x80 | n as u8),
        n if n <= 0xffff => {
            f.push(0x80 | 126);
            f.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            f.push(0x80 | 127);
            f.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    f.extend_from_slice(&mask);
    f.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    f
}

/// Parse one frame from the front of `buf`: (fin, opcode, payload, bytes used).
pub fn parse_frame(buf: &[u8]) -> Option<Result<(bool, u8, Vec<u8>, usize), Error>> {
    if buf.len() < 2 {
        return None;
    }
    let (fin, opcode, masked) = (buf[0] & 0x80 != 0, buf[0] & 0x0f, buf[1] & 0x80 != 0);
    let (len, mut p) = match buf[1] & 0x7f {
        126 => (u16::from_be_bytes([*buf.get(2)?, *buf.get(3)?]) as usize, 4),
        127 => (u64::from_be_bytes(buf.get(2..10)?.try_into().ok()?) as usize, 10),
        n => (n as usize, 2),
    };
    if len > MAX_MESSAGE {
        return Some(Err(Error::BadResponse));
    }
    let mask = if masked {
        let m: [u8; 4] = buf.get(p..p + 4)?.try_into().ok()?;
        p += 4;
        Some(m)
    } else {
        None
    };
    let data = buf.get(p..p + len)?;
    let payload = match mask {
        Some(m) => data.iter().enumerate().map(|(i, b)| b ^ m[i % 4]).collect(),
        None => data.to_vec(),
    };
    Some(Ok((fin, opcode, payload, p + len)))
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    if crate::virtio::random(&mut b).is_err() {
        let t = crate::arch::ticks();
        for (i, x) in b.iter_mut().enumerate() {
            *x = (t.wrapping_mul(0x9E3779B97F4A7C15).rotate_left(i as u32 * 7) >> 24) as u8;
        }
    }
    b
}

impl WebSocket {
    /// Open `ws://` or `wss://host/path`, with extra request headers.
    pub async fn connect(url: &str, headers: &[(&str, &str)]) -> Result<WebSocket, Error> {
        let u = net::parse_url(url)?;
        let ip = net::resolve(u.host).await?;
        let tcp = net::tcp_connect(ip, u.port).await?;
        let mut stream = if u.secure {
            match TlsStream::connect(tcp, u.host).await {
                Ok(s) => Stream::Tls(s),
                Err(e) => {
                    net::tcp_close(tcp).await;
                    return Err(e);
                }
            }
        } else {
            Stream::Plain(tcp)
        };
        let key = base64(&random_bytes::<16>());
        let mut req = alloc::format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nUser-Agent: AevoraKernel/{}\r\n",
            u.path,
            u.hostport,
            env!("CARGO_PKG_VERSION")
        );
        for (k, v) in headers {
            if k.contains(['\r', '\n', ':']) || v.contains(['\r', '\n']) {
                stream.close().await;
                return Err(Error::BadAddress);
            }
            req += &alloc::format!("{k}: {v}\r\n");
        }
        req += "\r\n";
        let result = async {
            stream.write(req.as_bytes()).await?;
            let mut got = Vec::new();
            let end = loop {
                if let Some(p) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                    break p + 4;
                }
                if got.len() > 16 * 1024 {
                    return Err(Error::BadResponse);
                }
                match stream.read(10_000).await? {
                    Some(d) => got.extend_from_slice(&d),
                    None => return Err(Error::Reset),
                }
            };
            let head = net::parse_response(&got[..end]).ok_or(Error::BadResponse)?;
            if head.status != 101 {
                return Err(Error::Upgrade(head.status));
            }
            if head.header("sec-websocket-accept") != Some(accept_for(&key).as_str()) {
                return Err(Error::BadResponse);
            }
            Ok(got[end..].to_vec())
        }
        .await;
        match result {
            Ok(rest) => Ok(WebSocket { stream, buf: rest, fragments: Vec::new(), fragment_text: false }),
            Err(e) => {
                stream.close().await;
                Err(e)
            }
        }
    }

    async fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), Error> {
        let f = frame(opcode, payload, random_bytes::<4>());
        self.stream.write(&f).await
    }

    pub async fn send_text(&mut self, text: &str) -> Result<(), Error> {
        self.send_frame(1, text.as_bytes()).await
    }

    /// The next message. `Err(Error::NoAnswer)` if none came within `ms`.
    pub async fn recv(&mut self, ms: u64) -> Result<Message, Error> {
        loop {
            while let Some(parsed) = parse_frame(&self.buf) {
                let (fin, opcode, payload, used) = parsed?;
                self.buf.drain(..used);
                match opcode {
                    0x9 => self.send_frame(0xA, &payload).await?, // ping → pong
                    0xA => {}
                    0x8 => {
                        let _ = self.send_frame(0x8, &payload).await;
                        return Ok(Message::Close);
                    }
                    0x0 | 0x1 | 0x2 => {
                        if opcode != 0 {
                            self.fragments.clear();
                            self.fragment_text = opcode == 1;
                        }
                        if self.fragments.len() + payload.len() > MAX_MESSAGE {
                            return Err(Error::BadResponse);
                        }
                        self.fragments.extend_from_slice(&payload);
                        if fin {
                            let data = core::mem::take(&mut self.fragments);
                            return Ok(if self.fragment_text {
                                Message::Text(String::from_utf8(data).map_err(|_| Error::BadResponse)?)
                            } else {
                                Message::Binary(data)
                            });
                        }
                    }
                    _ => return Err(Error::BadResponse),
                }
            }
            match self.stream.read(ms).await? {
                Some(d) => self.buf.extend_from_slice(&d),
                None => return Ok(Message::Close),
            }
        }
    }

    pub async fn close(mut self) {
        let _ = self.send_frame(0x8, &1000u16.to_be_bytes()).await;
        self.stream.close().await;
    }
}
