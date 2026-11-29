//! A small network stack on the virtio network card: Ethernet, ARP, IPv4,
//! ICMP (ping), UDP, a DHCP client, a DNS resolver and a TCP client, enough
//! to fetch a web page.
//!
//! Everything is driven from kernel tasks: waiting functions are `async` and
//! check the card each time the executor polls them (every timer tick or
//! sooner), handling whatever arrived. Incoming ARP and ping requests are
//! answered as a side effect.
use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use core::sync::atomic::{AtomicU16, Ordering};
use core::task::Poll;

use spin::Mutex;

use crate::{arch, virtio};

pub type Ip = [u8; 4];
pub type Mac = [u8; 6];

const BROADCAST_MAC: Mac = [0xff; 6];
const BROADCAST_IP: Ip = [255; 4];
const ANY_IP: Ip = [0; 4];

const ETH_ARP: u16 = 0x0806;
const ETH_IPV4: u16 = 0x0800;
const PROTO_ICMP: u8 = 1;
const PROTO_TCP: u8 = 6;
const PROTO_UDP: u8 = 17;

const TCP_FIN: u8 = 0x01;
const TCP_SYN: u8 = 0x02;
const TCP_RST: u8 = 0x04;
const TCP_PSH: u8 = 0x08;
const TCP_ACK: u8 = 0x10;
const TCP_WINDOW: u16 = 16384;
/// Most a fetch keeps.
const MAX_RESPONSE: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    NoCard,
    NotConfigured,
    NoAnswer,
    Unreachable,
    Refused,
    Reset,
    BadAddress,
    NotFound,
    Device(virtio::Error),
    Tls(TlsFailure),
    /// The server's answer wasn't valid HTTP.
    BadResponse,
    /// A WebSocket upgrade was refused with this HTTP status.
    Upgrade(u16),
}

/// Why a TLS connection failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsFailure {
    /// Not signed by any authority we trust.
    UnknownIssuer,
    /// The certificate is for another name.
    NameMismatch,
    Expired,
    BadCertificate,
    /// The server sent an alert.
    Alert,
    Handshake,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::NoCard => write!(f, "no network card"),
            Error::NotConfigured => write!(f, "no address yet (DHCP didn't answer)"),
            Error::NoAnswer => write!(f, "no answer (is the network reachable?)"),
            Error::Unreachable => write!(f, "host unreachable (no ARP reply)"),
            Error::Refused => write!(f, "connection refused"),
            Error::Reset => write!(f, "connection reset"),
            Error::BadAddress => write!(f, "not an address"),
            Error::NotFound => write!(f, "name not found"),
            Error::Device(e) => write!(f, "network card: {e}"),
            Error::BadResponse => write!(f, "the server's answer wasn't valid HTTP"),
            Error::Upgrade(401) => write!(f, "the server refused the session (signed out?)"),
            Error::Upgrade(s) => write!(f, "the server refused the live connection ({s})"),
            Error::Tls(t) => write!(f, "TLS: {}", match t {
                TlsFailure::UnknownIssuer => "the certificate isn't from an authority we trust",
                TlsFailure::NameMismatch => "the certificate is for a different name",
                TlsFailure::Expired => "the certificate has expired or isn't valid yet (check the clock)",
                TlsFailure::BadCertificate => "the certificate is invalid",
                TlsFailure::Alert => "the server ended the handshake",
                TlsFailure::Handshake => "the handshake failed",
            }),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub ip: Ip,
    pub mask: Ip,
    pub gateway: Ip,
    pub dns: Ip,
}

struct Datagram {
    from: Ip,
    from_port: u16,
    data: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TcpState {
    SynSent,
    Established,
    Closed,
}

struct Tcb {
    local_port: u16,
    remote: Ip,
    remote_mac: Mac,
    remote_port: u16,
    state: TcpState,
    snd_una: u32,
    snd_nxt: u32,
    rcv_nxt: u32,
    inbox: Vec<u8>,
    remote_fin: bool,
    reset: bool,
}

struct Iface {
    mac: Mac,
    cfg: Option<Config>,
    arp: BTreeMap<Ip, Mac>,
    udp: BTreeMap<u16, VecDeque<Datagram>>,
    pongs: Vec<u16>,
    /// Open TCP connections, by local port.
    tcp: BTreeMap<u16, Tcb>,
    ip_id: u16,
}

static IFACE: Mutex<Option<Iface>> = Mutex::new(None);
static NEXT_PORT: AtomicU16 = AtomicU16::new(49152);

/// Set up the stack if there's a network card. Returns its MAC.
pub fn init() -> Option<Mac> {
    let mac = crate::nic::mac()?;
    *IFACE.lock() = Some(Iface { mac, cfg: None, arp: BTreeMap::new(), udp: BTreeMap::new(), pongs: Vec::new(), tcp: BTreeMap::new(), ip_id: 1 });
    Some(mac)
}

pub fn config() -> Option<Config> {
    IFACE.lock().as_ref()?.cfg
}

pub fn mac() -> Option<Mac> {
    IFACE.lock().as_ref().map(|i| i.mac)
}

fn ephemeral_port() -> u16 {
    let p = NEXT_PORT.fetch_add(1, Ordering::Relaxed);
    if p == u16::MAX {
        NEXT_PORT.store(49152, Ordering::Relaxed);
    }
    p
}

fn random_u32() -> u32 {
    let mut b = [0u8; 4];
    if crate::rng::fill(&mut b).is_err() {
        let t = arch::ticks() as u32;
        return t.wrapping_mul(2_654_435_761) ^ 0xae0f_a11a;
    }
    u32::from_be_bytes(b)
}

pub fn format_ip(ip: Ip) -> String {
    alloc::format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3])
}

pub fn format_mac(m: Mac) -> String {
    alloc::format!("{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", m[0], m[1], m[2], m[3], m[4], m[5])
}

pub fn parse_ip(s: &str) -> Option<Ip> {
    let mut ip = [0u8; 4];
    let mut parts = s.split('.');
    for b in ip.iter_mut() {
        *b = parts.next()?.parse().ok()?;
    }
    parts.next().is_none().then_some(ip)
}

// ── Wire formats ───────────────────────────────────────────────────────────

fn be16(b: &[u8], o: usize) -> u16 {
    u16::from_be_bytes([b[o], b[o + 1]])
}

fn be32(b: &[u8], o: usize) -> u32 {
    u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// The Internet checksum (RFC 1071) over several pieces.
fn checksum(parts: &[&[u8]]) -> u16 {
    let mut sum: u32 = 0;
    let mut odd: Option<u8> = None;
    for part in parts {
        for &b in *part {
            match odd.take() {
                Some(hi) => sum += u16::from_be_bytes([hi, b]) as u32,
                None => odd = Some(b),
            }
        }
    }
    if let Some(hi) = odd {
        sum += u16::from_be_bytes([hi, 0]) as u32;
    }
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn ethernet(dst: Mac, src: Mac, kind: u16, payload: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(14 + payload.len());
    f.extend_from_slice(&dst);
    f.extend_from_slice(&src);
    f.extend_from_slice(&kind.to_be_bytes());
    f.extend_from_slice(payload);
    f
}

fn ipv4(id: u16, src: Ip, dst: Ip, proto: u8, payload: &[u8]) -> Vec<u8> {
    let total = (20 + payload.len()) as u16;
    let mut h = vec![0x45, 0, 0, 0, 0, 0, 0x40, 0, 64, proto, 0, 0];
    h[2..4].copy_from_slice(&total.to_be_bytes());
    h[4..6].copy_from_slice(&id.to_be_bytes());
    h.extend_from_slice(&src);
    h.extend_from_slice(&dst);
    let c = checksum(&[&h]);
    h[10..12].copy_from_slice(&c.to_be_bytes());
    h.extend_from_slice(payload);
    h
}

fn arp_packet(op: u16, smac: Mac, sip: Ip, tmac: Mac, tip: Ip) -> Vec<u8> {
    let mut p = vec![0, 1, 8, 0, 6, 4];
    p.extend_from_slice(&op.to_be_bytes());
    p.extend_from_slice(&smac);
    p.extend_from_slice(&sip);
    p.extend_from_slice(&tmac);
    p.extend_from_slice(&tip);
    p
}

fn udp_packet(src: Ip, dst: Ip, sport: u16, dport: u16, data: &[u8]) -> Vec<u8> {
    let len = (8 + data.len()) as u16;
    let mut u = Vec::with_capacity(len as usize);
    u.extend_from_slice(&sport.to_be_bytes());
    u.extend_from_slice(&dport.to_be_bytes());
    u.extend_from_slice(&len.to_be_bytes());
    u.extend_from_slice(&[0, 0]);
    u.extend_from_slice(data);
    let pseudo = [&src[..], &dst[..], &[0, PROTO_UDP], &len.to_be_bytes()].concat();
    let c = match checksum(&[&pseudo, &u]) {
        0 => 0xffff,
        c => c,
    };
    u[6..8].copy_from_slice(&c.to_be_bytes());
    u
}

fn tcp_segment(src: Ip, dst: Ip, t: &Tcb, seq: u32, flags: u8, data: &[u8]) -> Vec<u8> {
    let syn = flags & TCP_SYN != 0;
    let header = if syn { 24 } else { 20 };
    let mut s = Vec::with_capacity(header + data.len());
    s.extend_from_slice(&t.local_port.to_be_bytes());
    s.extend_from_slice(&t.remote_port.to_be_bytes());
    s.extend_from_slice(&seq.to_be_bytes());
    s.extend_from_slice(&(if flags & TCP_ACK != 0 { t.rcv_nxt } else { 0 }).to_be_bytes());
    s.push(((header / 4) as u8) << 4);
    s.push(flags);
    s.extend_from_slice(&TCP_WINDOW.to_be_bytes());
    s.extend_from_slice(&[0, 0, 0, 0]);
    if syn {
        s.extend_from_slice(&[2, 4, 0x05, 0xb4]); // MSS 1460
    }
    s.extend_from_slice(data);
    let len = (s.len() as u16).to_be_bytes();
    let pseudo = [&src[..], &dst[..], &[0, PROTO_TCP], &len].concat();
    let c = checksum(&[&pseudo, &s]);
    s[16..18].copy_from_slice(&c.to_be_bytes());
    s
}

// ── Sending ────────────────────────────────────────────────────────────────

fn send_frame(frame: &[u8]) -> Result<(), Error> {
    crate::nic::send(frame).map_err(Error::Device)
}

impl Iface {
    fn my_ip(&self) -> Ip {
        self.cfg.map_or(ANY_IP, |c| c.ip)
    }

    /// Where to send a packet for `dst` on the link: itself, or the gateway.
    fn next_hop(&self, dst: Ip) -> Ip {
        match self.cfg {
            Some(c) if dst != BROADCAST_IP && (0..4).any(|i| dst[i] & c.mask[i] != c.ip[i] & c.mask[i]) => c.gateway,
            _ => dst,
        }
    }

    fn send_ip(&mut self, dst_mac: Mac, dst: Ip, proto: u8, payload: &[u8]) -> Result<(), Error> {
        self.ip_id = self.ip_id.wrapping_add(1);
        let packet = ipv4(self.ip_id, self.my_ip(), dst, proto, payload);
        send_frame(&ethernet(dst_mac, self.mac, ETH_IPV4, &packet))
    }

    fn send_tcp(&mut self, port: u16, seq: u32, flags: u8, data: &[u8]) -> Result<(), Error> {
        let Some(t) = self.tcp.get(&port) else { return Ok(()) };
        let seg = tcp_segment(self.my_ip(), t.remote, t, seq, flags, data);
        let (mac, remote) = (t.remote_mac, t.remote);
        self.send_ip(mac, remote, PROTO_TCP, &seg)
    }
}

// ── Receiving ──────────────────────────────────────────────────────────────

/// Handle everything the card has received so far.
fn pump(i: &mut Iface) {
    while let Some(frame) = crate::nic::recv() {
        handle_frame(i, &frame);
    }
}

fn handle_frame(i: &mut Iface, f: &[u8]) {
    if f.len() < 14 {
        return;
    }
    let payload = &f[14..];
    match be16(f, 12) {
        ETH_ARP if payload.len() >= 28 && be16(payload, 0) == 1 && be16(payload, 2) == ETH_IPV4 => {
            let op = be16(payload, 6);
            let smac: Mac = payload[8..14].try_into().unwrap();
            let sip: Ip = payload[14..18].try_into().unwrap();
            let tip: Ip = payload[24..28].try_into().unwrap();
            if sip != ANY_IP {
                i.arp.insert(sip, smac);
            }
            if op == 1 && i.cfg.is_some_and(|c| c.ip == tip) {
                let reply = arp_packet(2, i.mac, tip, smac, sip);
                let _ = send_frame(&ethernet(smac, i.mac, ETH_ARP, &reply));
            }
        }
        ETH_IPV4 => handle_ipv4(i, f[6..12].try_into().unwrap(), payload),
        _ => {}
    }
}

fn handle_ipv4(i: &mut Iface, src_mac: Mac, p: &[u8]) {
    if p.len() < 20 || p[0] >> 4 != 4 {
        return;
    }
    let ihl = (p[0] & 0x0f) as usize * 4;
    let total = be16(p, 2) as usize;
    if ihl < 20 || total < ihl || total > p.len() || checksum(&[&p[..ihl]]) != 0 {
        return;
    }
    // Fragments aren't reassembled.
    if be16(p, 6) & 0x3fff != 0 {
        return;
    }
    let proto = p[9];
    let src: Ip = p[12..16].try_into().unwrap();
    let dst: Ip = p[16..20].try_into().unwrap();
    let for_us = match i.cfg {
        Some(c) => dst == c.ip || dst == BROADCAST_IP,
        None => true, // while configuring, take everything (DHCP)
    };
    if !for_us {
        return;
    }
    let body = &p[ihl..total];
    match proto {
        PROTO_ICMP if body.len() >= 8 && checksum(&[body]) == 0 => match body[0] {
            8 => {
                // Echo request: answer with the same identifier, sequence and data.
                let mut reply = body.to_vec();
                reply[0] = 0;
                reply[2..4].copy_from_slice(&[0, 0]);
                let c = checksum(&[&reply]);
                reply[2..4].copy_from_slice(&c.to_be_bytes());
                let _ = i.send_ip(src_mac, src, PROTO_ICMP, &reply);
            }
            0 if be16(body, 4) == PING_ID => i.pongs.push(be16(body, 6)),
            _ => {}
        },
        PROTO_UDP if body.len() >= 8 => {
            let (sport, dport, len) = (be16(body, 0), be16(body, 2), be16(body, 4) as usize);
            if len < 8 || len > body.len() {
                return;
            }
            if let Some(q) = i.udp.get_mut(&dport) {
                if q.len() < 64 {
                    q.push_back(Datagram { from: src, from_port: sport, data: body[8..len].to_vec() });
                }
            }
        }
        PROTO_TCP if body.len() >= 20 => {
            let pseudo = [&src[..], &dst[..], &[0, PROTO_TCP], &(body.len() as u16).to_be_bytes()].concat();
            if checksum(&[&pseudo, body]) == 0 {
                handle_tcp(i, src, body);
            }
        }
        _ => {}
    }
}

/// Is `a` after `b` in sequence space?
fn seq_gt(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) > 0
}

fn handle_tcp(i: &mut Iface, src: Ip, s: &[u8]) {
    let (sport, dport) = (be16(s, 0), be16(s, 2));
    let (seq, ack) = (be32(s, 4), be32(s, 8));
    let offset = (s[12] >> 4) as usize * 4;
    let flags = s[13];
    if offset < 20 || offset > s.len() {
        return;
    }
    let data = &s[offset..];
    let Some(t) = i.tcp.get_mut(&dport) else { return };
    if t.remote != src || t.remote_port != sport {
        return;
    }
    if flags & TCP_RST != 0 {
        t.reset = true;
        t.state = TcpState::Closed;
        return;
    }
    let mut send_ack = false;
    match t.state {
        TcpState::SynSent => {
            if flags & (TCP_SYN | TCP_ACK) == (TCP_SYN | TCP_ACK) && ack == t.snd_nxt {
                t.rcv_nxt = seq.wrapping_add(1);
                t.snd_una = ack;
                t.state = TcpState::Established;
                send_ack = true;
            }
        }
        TcpState::Established => {
            if flags & TCP_ACK != 0 && seq_gt(ack, t.snd_una) && !seq_gt(ack, t.snd_nxt) {
                t.snd_una = ack;
            }
            if !data.is_empty() {
                if seq == t.rcv_nxt && t.inbox.len() + data.len() <= MAX_RESPONSE {
                    t.inbox.extend_from_slice(data);
                    t.rcv_nxt = t.rcv_nxt.wrapping_add(data.len() as u32);
                }
                send_ack = true; // acknowledge (again) what we have
            }
            if flags & TCP_FIN != 0 && seq.wrapping_add(data.len() as u32) == t.rcv_nxt {
                t.rcv_nxt = t.rcv_nxt.wrapping_add(1);
                t.remote_fin = true;
                send_ack = true;
            }
        }
        TcpState::Closed => {}
    }
    if send_ack {
        let seq = t.snd_nxt;
        let _ = i.send_tcp(dport, seq, TCP_ACK, &[]);
    }
}

// ── Waiting ────────────────────────────────────────────────────────────────

fn with<T>(f: impl FnOnce(&mut Iface) -> T) -> Result<T, Error> {
    Ok(f(IFACE.lock().as_mut().ok_or(Error::NoCard)?))
}

/// Process incoming frames until `f` returns a value, or `ms` pass.
async fn wait<T>(ms: u64, mut f: impl FnMut(&mut Iface) -> Option<T>) -> Result<Option<T>, Error> {
    let deadline = arch::ticks() + (ms * arch::TIMER_HZ).div_ceil(1000);
    core::future::poll_fn(|_| {
        let r = match with(|i| {
            pump(i);
            f(i)
        }) {
            Ok(r) => r,
            Err(e) => return Poll::Ready(Err(e)),
        };
        if r.is_some() {
            return Poll::Ready(Ok(r));
        }
        if arch::ticks() >= deadline {
            return Poll::Ready(Ok(None));
        }
        Poll::Pending
    })
    .await
}

/// The link-layer address for `ip` (or the gateway, if it's elsewhere).
async fn resolve_mac(ip: Ip) -> Result<Mac, Error> {
    if ip == BROADCAST_IP {
        return Ok(BROADCAST_MAC);
    }
    let hop = with(|i| i.next_hop(ip))?;
    for _ in 0..3 {
        let request = with(|i| {
            if let Some(m) = i.arp.get(&hop) {
                return Err(*m);
            }
            Ok(ethernet(BROADCAST_MAC, i.mac, ETH_ARP, &arp_packet(1, i.mac, i.my_ip(), [0; 6], hop)))
        })?;
        match request {
            Err(mac) => return Ok(mac),
            Ok(frame) => send_frame(&frame)?,
        }
        if let Some(mac) = wait(500, |i| i.arp.get(&hop).copied()).await? {
            return Ok(mac);
        }
    }
    Err(Error::Unreachable)
}

// ── UDP, DHCP, DNS ─────────────────────────────────────────────────────────

async fn udp_send(sport: u16, dst: Ip, dport: u16, data: &[u8]) -> Result<(), Error> {
    let mac = resolve_mac(dst).await?;
    with(|i| {
        let pkt = udp_packet(i.my_ip(), dst, sport, dport, data);
        i.send_ip(mac, dst, PROTO_UDP, &pkt)
    })?
}

fn bind(port: u16) -> Result<(), Error> {
    with(|i| {
        i.udp.insert(port, VecDeque::new());
    })
}

fn unbind(port: u16) {
    let _ = with(|i| i.udp.remove(&port));
}

/// Wait for a datagram on `port` that `accept` likes.
async fn udp_recv<T>(port: u16, ms: u64, mut accept: impl FnMut(&Datagram) -> Option<T>) -> Result<Option<T>, Error> {
    wait(ms, |i| {
        let q = i.udp.get_mut(&port)?;
        while let Some(d) = q.pop_front() {
            if let Some(v) = accept(&d) {
                return Some(v);
            }
        }
        None
    })
    .await
}

const DHCP_MAGIC: [u8; 4] = [99, 130, 83, 99];

fn dhcp_message(mac: Mac, xid: u32, kind: u8, extra: &[u8]) -> Vec<u8> {
    let mut m = vec![0u8; 236];
    m[0] = 1; // request
    m[1] = 1; // Ethernet
    m[2] = 6;
    m[4..8].copy_from_slice(&xid.to_be_bytes());
    m[10] = 0x80; // please broadcast the answer
    m[28..34].copy_from_slice(&mac);
    m.extend_from_slice(&DHCP_MAGIC);
    m.extend_from_slice(&[53, 1, kind]);
    m.extend_from_slice(extra);
    m.extend_from_slice(&[55, 3, 1, 3, 6, 255]); // ask for mask, router, DNS
    m.resize(300.max(m.len()), 0);
    m
}

/// DHCP options of a reply as (code → value), if it answers `xid`.
fn dhcp_options(d: &[u8], xid: u32) -> Option<(Ip, BTreeMap<u8, Vec<u8>>)> {
    if d.len() < 240 || d[0] != 2 || be32(d, 4) != xid || d[236..240] != DHCP_MAGIC {
        return None;
    }
    let yiaddr: Ip = d[16..20].try_into().unwrap();
    let mut opts = BTreeMap::new();
    let mut p = 240;
    while p < d.len() {
        match d[p] {
            0 => p += 1,
            255 => break,
            code => {
                let len = *d.get(p + 1)? as usize;
                opts.insert(code, d.get(p + 2..p + 2 + len)?.to_vec());
                p += 2 + len;
            }
        }
    }
    Some((yiaddr, opts))
}

fn ip_opt(opts: &BTreeMap<u8, Vec<u8>>, code: u8) -> Option<Ip> {
    opts.get(&code).and_then(|v| v.get(0..4)).map(|v| v.try_into().unwrap())
}

/// Get an address from the network's DHCP server.
pub async fn dhcp() -> Result<Config, Error> {
    let mac = with(|i| i.mac)?;
    bind(68)?;
    let result = async {
        for _ in 0..3 {
            let xid = random_u32();
            udp_send(68, BROADCAST_IP, 67, &dhcp_message(mac, xid, 1, &[])).await?;
            let offer = udp_recv(68, 1500, |d| {
                let (yiaddr, opts) = dhcp_options(&d.data, xid)?;
                (opts.get(&53)? == &[2]).then(|| (yiaddr, ip_opt(&opts, 54)))
            })
            .await?;
            let Some((offered, server)) = offer else { continue };
            let mut extra = vec![50, 4];
            extra.extend_from_slice(&offered);
            if let Some(s) = server {
                extra.extend_from_slice(&[54, 4]);
                extra.extend_from_slice(&s);
            }
            udp_send(68, BROADCAST_IP, 67, &dhcp_message(mac, xid, 3, &extra)).await?;
            let ack = udp_recv(68, 1500, |d| {
                let (yiaddr, opts) = dhcp_options(&d.data, xid)?;
                (opts.get(&53)? == &[5]).then(|| Config {
                    ip: yiaddr,
                    mask: ip_opt(&opts, 1).unwrap_or([255, 255, 255, 0]),
                    gateway: ip_opt(&opts, 3).unwrap_or(ANY_IP),
                    dns: ip_opt(&opts, 6).unwrap_or(ANY_IP),
                })
            })
            .await?;
            if let Some(cfg) = ack {
                with(|i| i.cfg = Some(cfg))?;
                return Ok(cfg);
            }
        }
        Err(Error::NoAnswer)
    }
    .await;
    unbind(68);
    result
}

/// Skip a (possibly compressed) DNS name; returns the offset after it.
fn skip_name(m: &[u8], mut p: usize) -> Option<usize> {
    loop {
        let len = *m.get(p)? as usize;
        if len == 0 {
            return Some(p + 1);
        }
        if len & 0xc0 == 0xc0 {
            return Some(p + 2);
        }
        p += 1 + len;
    }
}

/// Read a DNS response to query `id`: the first A record, or why there is
/// none. `None` if it isn't a well-formed answer to that query.
pub fn parse_dns_answer(m: &[u8], id: u16) -> Option<Result<Ip, Error>> {
    if m.len() < 12 || be16(m, 0) != id || m[2] & 0x80 == 0 {
        return None;
    }
    match m[3] & 0x0f {
        0 => {}
        3 => return Some(Err(Error::NotFound)),
        _ => return Some(Err(Error::NoAnswer)), // the server couldn't answer
    }
    let (qd, an) = (be16(m, 4), be16(m, 6));
    let mut p = 12;
    for _ in 0..qd {
        p = skip_name(m, p)? + 4;
    }
    for _ in 0..an {
        p = skip_name(m, p)?;
        m.get(p + 10)?;
        let (kind, len) = (be16(m, p), be16(m, p + 8) as usize);
        let rdata = m.get(p + 10..p + 10 + len)?;
        if kind == 1 && len == 4 {
            return Some(Ok(rdata.try_into().unwrap()));
        }
        p += 10 + len; // e.g. a CNAME first
    }
    Some(Err(Error::NotFound))
}

/// Look up a host name's IPv4 address.
pub async fn resolve(name: &str) -> Result<Ip, Error> {
    if let Some(ip) = parse_ip(name) {
        return Ok(ip);
    }
    let cfg = config().ok_or(Error::NotConfigured)?;
    if name.is_empty() || name.len() > 253 || name.split('.').any(|l| l.is_empty() || l.len() > 63) {
        return Err(Error::BadAddress);
    }
    let id = random_u32() as u16;
    let mut q = Vec::new();
    q.extend_from_slice(&id.to_be_bytes());
    q.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]); // recursion desired, one question
    for label in name.split('.') {
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.extend_from_slice(&[0, 0, 1, 0, 1]); // type A, class IN
    let port = ephemeral_port();
    bind(port)?;
    let result = async {
        for _ in 0..2 {
            udp_send(port, cfg.dns, 53, &q).await?;
            let answer = udp_recv(port, 2000, |d| {
                if d.from != cfg.dns || d.from_port != 53 {
                    return None;
                }
                parse_dns_answer(&d.data, id)
            })
            .await?;
            match answer {
                Some(r) => return r,
                None => continue,
            }
        }
        Err(Error::NoAnswer)
    }
    .await;
    unbind(port);
    result
}

// ── Ping ───────────────────────────────────────────────────────────────────

const PING_ID: u16 = 0xae07;

/// Send one echo request; the round-trip time in milliseconds.
pub async fn ping(ip: Ip, seq: u16) -> Result<u64, Error> {
    config().ok_or(Error::NotConfigured)?;
    let mac = resolve_mac(ip).await?;
    let mut msg = vec![8, 0, 0, 0];
    msg.extend_from_slice(&PING_ID.to_be_bytes());
    msg.extend_from_slice(&seq.to_be_bytes());
    msg.extend_from_slice(b"aevora kernel ping, 32 bytes....");
    let c = checksum(&[&msg]);
    msg[2..4].copy_from_slice(&c.to_be_bytes());
    let start = arch::uptime_ms();
    with(|i| {
        i.pongs.retain(|&s| s != seq);
        i.send_ip(mac, ip, PROTO_ICMP, &msg)
    })??;
    match wait(2000, |i| i.pongs.iter().position(|&s| s == seq).map(|p| i.pongs.remove(p))).await? {
        Some(_) => Ok(arch::uptime_ms() - start),
        None => Err(Error::NoAnswer),
    }
}

// ── TCP client ─────────────────────────────────────────────────────────────

/// An open TCP connection (its local port).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tcp(u16);

pub(crate) async fn tcp_connect(ip: Ip, port: u16) -> Result<Tcp, Error> {
    config().ok_or(Error::NotConfigured)?;
    let mac = resolve_mac(ip).await?;
    let isn = random_u32();
    let local = with(|i| {
        let mut p = ephemeral_port();
        while i.tcp.contains_key(&p) {
            p = ephemeral_port();
        }
        i.tcp.insert(
            p,
            Tcb {
                local_port: p,
                remote: ip,
                remote_mac: mac,
                remote_port: port,
                state: TcpState::SynSent,
                snd_una: isn,
                snd_nxt: isn.wrapping_add(1),
                rcv_nxt: 0,
                inbox: Vec::new(),
                remote_fin: false,
                reset: false,
            },
        );
        p
    })?;
    let c = Tcp(local);
    for _ in 0..3 {
        with(|i| i.send_tcp(local, isn, TCP_SYN, &[]))??;
        let state = wait(1000, |i| {
            let t = i.tcp.get(&local)?;
            (t.state != TcpState::SynSent).then_some(t.state)
        })
        .await?;
        match state {
            Some(TcpState::Established) => return Ok(c),
            Some(_) => {
                let _ = with(|i| i.tcp.remove(&local));
                return Err(Error::Refused);
            }
            None => continue,
        }
    }
    let _ = with(|i| i.tcp.remove(&local));
    Err(Error::NoAnswer)
}

pub(crate) async fn tcp_send(c: Tcp, data: &[u8]) -> Result<(), Error> {
    for chunk in data.chunks(1024) {
        let seq = with(|i| {
            let t = i.tcp.get_mut(&c.0)?;
            if t.reset {
                return None;
            }
            let seq = t.snd_nxt;
            t.snd_nxt = seq.wrapping_add(chunk.len() as u32);
            Some(seq)
        })?
        .ok_or(Error::Reset)?;
        let mut acked = false;
        for _ in 0..4 {
            with(|i| i.send_tcp(c.0, seq, TCP_PSH | TCP_ACK, chunk))??;
            let r = wait(1000, |i| {
                let Some(t) = i.tcp.get(&c.0) else { return Some(Err(Error::Reset)) };
                if t.reset {
                    Some(Err(Error::Reset))
                } else {
                    (t.snd_una == t.snd_nxt).then_some(Ok(()))
                }
            })
            .await?;
            match r {
                Some(Ok(())) => {
                    acked = true;
                    break;
                }
                Some(Err(e)) => return Err(e),
                None => continue, // resend
            }
        }
        if !acked {
            return Err(Error::NoAnswer);
        }
    }
    Ok(())
}

/// The next bytes the other side sent; `None` once it has closed.
/// Times out with `Error::NoAnswer` after `ms`.
pub(crate) async fn tcp_recv_some(c: Tcp, ms: u64) -> Result<Option<Vec<u8>>, Error> {
    let r = wait(ms, |i| {
        let Some(t) = i.tcp.get_mut(&c.0) else { return Some(Err(Error::Reset)) };
        if !t.inbox.is_empty() {
            return Some(Ok(Some(core::mem::take(&mut t.inbox))));
        }
        if t.reset {
            return Some(Err(Error::Reset));
        }
        t.remote_fin.then_some(Ok(None))
    })
    .await?;
    r.unwrap_or(Err(Error::NoAnswer))
}

/// Everything the other side sends until it closes (or `ms` pass).
async fn tcp_read_to_end(c: Tcp, ms: u64) -> Result<Vec<u8>, Error> {
    wait(ms, |i| {
        let t = i.tcp.get(&c.0)?;
        (t.remote_fin || t.reset).then_some(())
    })
    .await?;
    with(|i| i.tcp.get_mut(&c.0).map(|t| core::mem::take(&mut t.inbox)).unwrap_or_default())
}

pub(crate) async fn tcp_close(c: Tcp) {
    let fin = with(|i| {
        let t = i.tcp.get_mut(&c.0)?;
        if t.reset {
            return None;
        }
        let seq = t.snd_nxt;
        t.snd_nxt = seq.wrapping_add(1);
        Some(seq)
    });
    if let Ok(Some(seq)) = fin {
        let _ = with(|i| i.send_tcp(c.0, seq, TCP_FIN | TCP_ACK, &[]));
        let _ = wait(500, |i| i.tcp.get(&c.0).is_some_and(|t| t.snd_una == t.snd_nxt).then_some(())).await;
    }
    let _ = with(|i| i.tcp.remove(&c.0));
}

/// How many TCP connections are open (for `net`).
pub fn tcp_connections() -> usize {
    IFACE.lock().as_ref().map_or(0, |i| i.tcp.len())
}

/// Fetch `http://` or `https://host[:port]/path`. Returns the whole raw response.
pub async fn http_get(url: &str) -> Result<Vec<u8>, Error> {
    http_raw("GET", url, &[], &[]).await
}

/// One HTTP/1.1 exchange (`Connection: close`). Returns the raw response bytes.
/// The parts of an http(s):// or ws(s):// URL.
pub struct Url<'a> {
    pub secure: bool,
    pub host: &'a str,
    /// "host" or "host:port", for the Host header.
    pub hostport: &'a str,
    pub port: u16,
    pub path: &'a str,
}

pub fn parse_url(url: &str) -> Result<Url<'_>, Error> {
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://").or_else(|| url.strip_prefix("wss://")) {
        (true, r)
    } else {
        (false, url.strip_prefix("http://").or_else(|| url.strip_prefix("ws://")).unwrap_or(url))
    };
    let (hostport, path) = match rest.find('/') {
        Some(p) => (&rest[..p], &rest[p..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().map_err(|_| Error::BadAddress)?),
        None => (hostport, if secure { 443 } else { 80 }),
    };
    if host.is_empty() || !host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') || path.contains(['\r', '\n', ' ']) {
        return Err(Error::BadAddress);
    }
    Ok(Url { secure, host, hostport, port, path })
}

async fn http_raw(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<Vec<u8>, Error> {
    let Url { secure, host, hostport, port, path } = parse_url(url)?;
    // Header values come from our own code, but never let one start a new header.
    if headers.iter().any(|(k, v)| k.contains(['\r', '\n', ':']) || v.contains(['\r', '\n'])) || path.contains(['\r', '\n', ' ']) {
        return Err(Error::BadAddress);
    }
    let ip = resolve(host).await?;
    let conn = tcp_connect(ip, port).await?;
    let mut request = alloc::format!(
        "{method} {path} HTTP/1.1\r\nHost: {hostport}\r\nUser-Agent: AevoraKernel/{}\r\nConnection: close\r\nAccept-Encoding: identity\r\n",
        env!("CARGO_PKG_VERSION")
    );
    for (k, v) in headers {
        request += &alloc::format!("{k}: {v}\r\n");
    }
    if !body.is_empty() || method == "POST" || method == "PUT" {
        request += &alloc::format!("Content-Length: {}\r\n", body.len());
    }
    request += "\r\n";
    let mut bytes = request.into_bytes();
    bytes.extend_from_slice(body);
    let result = async {
        if secure {
            crate::tls::exchange(conn, host, &bytes).await
        } else {
            tcp_send(conn, &bytes).await?;
            tcp_read_to_end(conn, 10_000).await
        }
    }
    .await;
    tcp_close(conn).await;
    result
}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Split a raw HTTP/1.x response into status, headers and body (chunked
/// bodies are put back together).
pub fn parse_response(raw: &[u8]) -> Option<Response> {
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = core::str::from_utf8(&raw[..split]).ok()?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next()?;
    if !status_line.starts_with("HTTP/1.") {
        return None;
    }
    let status = status_line.split(' ').nth(1)?.parse().ok()?;
    let headers: Vec<(String, String)> =
        lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().into(), v.trim().into())).collect();
    let mut body = raw[split + 4..].to_vec();
    let chunked = headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked"));
    if chunked {
        let mut out = Vec::new();
        let mut p = 0;
        loop {
            let line_end = p + body.get(p..)?.windows(2).position(|w| w == b"\r\n")?;
            let size_text = core::str::from_utf8(&body[p..line_end]).ok()?;
            let size = usize::from_str_radix(size_text.split(';').next()?.trim(), 16).ok()?;
            p = line_end + 2;
            if size == 0 {
                break;
            }
            out.extend_from_slice(body.get(p..p.checked_add(size)?)?);
            p += size + 2;
        }
        body = out;
    } else if let Some(len) = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.parse::<usize>().ok()) {
        body.truncate(len);
    }
    Some(Response { status, headers, body })
}

/// An HTTP request with headers and a body; the parsed response.
pub async fn http_request(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<Response, Error> {
    let raw = http_raw(method, url, headers, body).await?;
    parse_response(&raw).ok_or(Error::BadResponse)
}

/// Percent-encode a query value.
pub fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out += &alloc::format!("%{b:02X}");
        }
    }
    out
}
