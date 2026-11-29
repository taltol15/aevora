//! Virtio devices over PCI (legacy port-I/O interface), and two drivers:
//! the entropy source (virtio-rng) and block storage (virtio-blk).
//!
//! A virtio device and its driver share *virtqueues* in RAM: the driver puts
//! buffer descriptors in the "available" ring and rings a doorbell; the
//! device fills the buffers and reports them in the "used" ring. The drivers
//! here submit one request at a time and poll for the answer, which keeps
//! them small and is fast under an emulator.
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{fence, Ordering};

use spin::Mutex;
use x86_64::instructions::port::Port;

use crate::memory::{self, Frame, PAGE_SIZE};
use crate::pci;

const VENDOR: u16 = 0x1af4;

// Legacy register offsets from BAR0.
const DEVICE_FEATURES: u16 = 0x00;
const GUEST_FEATURES: u16 = 0x04;
const QUEUE_PFN: u16 = 0x08;
const QUEUE_SIZE: u16 = 0x0C;
const QUEUE_SELECT: u16 = 0x0E;
const QUEUE_NOTIFY: u16 = 0x10;
const STATUS: u16 = 0x12;
const ISR: u16 = 0x13;
const CONFIG: u16 = 0x14;

const STATUS_ACK: u8 = 1;
const STATUS_DRIVER: u8 = 2;
const STATUS_DRIVER_OK: u8 = 4;
const STATUS_FAILED: u8 = 128;

const DESC_NEXT: u16 = 1;
const DESC_WRITE: u16 = 2; // device writes this buffer

/// How long to wait for a device before giving up (spin iterations).
const TIMEOUT_SPINS: u64 = 200_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    NoDevice,
    Timeout,
    TooBig,
    OutOfRange,
    ReadOnly,
    Device(u8),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Error::NoDevice => write!(f, "no such device"),
            Error::Timeout => write!(f, "the device didn't answer"),
            Error::TooBig => write!(f, "request too big"),
            Error::OutOfRange => write!(f, "past the end of the disk"),
            Error::ReadOnly => write!(f, "the disk is read-only"),
            Error::Device(s) => write!(f, "device error {s}"),
        }
    }
}

struct Transport {
    io: u16,
}

impl Transport {
    fn r8(&self, off: u16) -> u8 {
        unsafe { Port::<u8>::new(self.io + off).read() }
    }
    fn w8(&self, off: u16, v: u8) {
        unsafe { Port::<u8>::new(self.io + off).write(v) }
    }
    fn r16(&self, off: u16) -> u16 {
        unsafe { Port::<u16>::new(self.io + off).read() }
    }
    fn w16(&self, off: u16, v: u16) {
        unsafe { Port::<u16>::new(self.io + off).write(v) }
    }
    fn r32(&self, off: u16) -> u32 {
        unsafe { Port::<u32>::new(self.io + off).read() }
    }
    fn w32(&self, off: u16, v: u32) {
        unsafe { Port::<u32>::new(self.io + off).write(v) }
    }

    /// Reset the device and negotiate features (`accept` = the bits we support).
    fn start(dev: &pci::Device, accept: u32) -> Option<(Transport, u32)> {
        let io = dev.io_bar(0)?;
        dev.enable();
        let t = Transport { io };
        t.w8(STATUS, 0);
        t.w8(STATUS, STATUS_ACK);
        t.w8(STATUS, STATUS_ACK | STATUS_DRIVER);
        let features = t.r32(DEVICE_FEATURES) & accept;
        t.w32(GUEST_FEATURES, features);
        Some((t, features))
    }

    fn queue(&self, index: u16) -> Option<Queue> {
        self.w16(QUEUE_SELECT, index);
        let size = self.r16(QUEUE_SIZE);
        if size == 0 || !size.is_power_of_two() {
            self.w8(STATUS, STATUS_FAILED);
            return None;
        }
        let n = size as u64;
        let align = |x: u64| x.div_ceil(PAGE_SIZE) * PAGE_SIZE;
        let used_offset = align(16 * n + 6 + 2 * n);
        let pages = (used_offset + align(6 + 8 * n)) / PAGE_SIZE;
        let base = memory::allocate_contiguous(pages)?;
        let pfn = u32::try_from(base.phys / PAGE_SIZE).ok()?;
        self.w32(QUEUE_PFN, pfn);
        Some(Queue { size, base, used_offset, avail_idx: 0, last_used: 0, index })
    }

    fn ready(&self) {
        self.w8(STATUS, STATUS_ACK | STATUS_DRIVER | STATUS_DRIVER_OK);
    }
}

#[repr(C)]
struct Desc {
    addr: u64,
    len: u32,
    flags: u16,
    next: u16,
}

struct Queue {
    size: u16,
    base: Frame,
    used_offset: u64,
    avail_idx: u16,
    last_used: u16,
    index: u16,
}

impl Queue {
    fn ptr(&self, offset: u64) -> *mut u8 {
        unsafe { self.base.as_mut_ptr().add(offset as usize) }
    }

    /// Put a chain of (physical address, length, device-writes) buffers in
    /// the available ring, using descriptors from `head` on, and ring the doorbell.
    fn submit(&mut self, t: &Transport, head: u16, bufs: &[(u64, u32, bool)]) {
        assert!(!bufs.is_empty() && head as usize + bufs.len() <= self.size as usize);
        let desc = self.ptr(0) as *mut Desc;
        for (i, &(addr, len, device_writes)) in bufs.iter().enumerate() {
            let idx = head as usize + i;
            let mut flags = if device_writes { DESC_WRITE } else { 0 };
            if i + 1 < bufs.len() {
                flags |= DESC_NEXT;
            }
            unsafe { write_volatile(desc.add(idx), Desc { addr, len, flags, next: idx as u16 + 1 }) };
        }
        // Available ring: flags(u16) idx(u16) ring[size](u16).
        let avail = self.ptr(16 * self.size as u64) as *mut u16;
        unsafe {
            write_volatile(avail.add(2 + (self.avail_idx % self.size) as usize), head);
            fence(Ordering::SeqCst);
            self.avail_idx = self.avail_idx.wrapping_add(1);
            write_volatile(avail.add(1), self.avail_idx);
        }
        fence(Ordering::SeqCst);
        t.w16(QUEUE_NOTIFY, self.index);
    }

    /// The next finished chain, if any: (head descriptor, bytes written by the device).
    fn take_used(&mut self) -> Option<(u16, u32)> {
        // Used ring: flags(u16) idx(u16) ring[size]{id: u32, len: u32}.
        let used = self.ptr(self.used_offset);
        if unsafe { read_volatile(used.add(2) as *const u16) } == self.last_used {
            return None;
        }
        fence(Ordering::SeqCst);
        let elem = unsafe { used.add(4 + 8 * (self.last_used % self.size) as usize) };
        let (id, len) = unsafe { (read_volatile(elem as *const u32), read_volatile(elem.add(4) as *const u32)) };
        self.last_used = self.last_used.wrapping_add(1);
        Some((id as u16, len))
    }

    /// Submit one request and wait until the device is done with it.
    fn run(&mut self, t: &Transport, bufs: &[(u64, u32, bool)]) -> Result<u32, Error> {
        self.submit(t, 0, bufs);
        let mut spins = 0u64;
        loop {
            if let Some((_, len)) = self.take_used() {
                let _ = t.r8(ISR); // acknowledge
                return Ok(len);
            }
            spins += 1;
            if spins > TIMEOUT_SPINS {
                return Err(Error::Timeout);
            }
            core::hint::spin_loop();
        }
    }
}

// ── Entropy source ─────────────────────────────────────────────────────────

struct Rng {
    t: Transport,
    q: Queue,
    buf: Frame,
}

// The raw device memory is only touched under the mutex.
unsafe impl Send for Rng {}

static RNG: Mutex<Option<Rng>> = Mutex::new(None);

/// Fill `out` (up to 4096 bytes) with random bytes from the device.
pub fn has_rng() -> bool {
    RNG.lock().is_some()
}

pub fn random(out: &mut [u8]) -> Result<(), Error> {
    if out.len() > PAGE_SIZE as usize {
        return Err(Error::TooBig);
    }
    let mut guard = RNG.lock();
    let rng = guard.as_mut().ok_or(Error::NoDevice)?;
    let mut filled = 0;
    while filled < out.len() {
        let want = (out.len() - filled) as u32;
        let got = rng.q.run(&rng.t, &[(rng.buf.phys, want, true)])? as usize;
        let got = got.min(want as usize);
        unsafe { core::ptr::copy_nonoverlapping(rng.buf.as_mut_ptr(), out[filled..].as_mut_ptr(), got) };
        filled += got;
    }
    Ok(())
}

// ── Block storage ──────────────────────────────────────────────────────────

pub const SECTOR: usize = 512;

const BLK_F_RO: u32 = 1 << 5;
const BLK_IN: u32 = 0;
const BLK_OUT: u32 = 1;

struct Blk {
    t: Transport,
    q: Queue,
    /// Request header at 0, status byte at 16.
    header: Frame,
    data: Frame,
    sectors: u64,
    read_only: bool,
}

unsafe impl Send for Blk {}

static BLK: Mutex<Option<Blk>> = Mutex::new(None);

#[derive(Clone, Copy)]
pub struct DiskInfo {
    pub sectors: u64,
    pub read_only: bool,
}

pub fn disk_info() -> Option<DiskInfo> {
    BLK.lock().as_ref().map(|b| DiskInfo { sectors: b.sectors, read_only: b.read_only })
}

fn blk_request(b: &mut Blk, kind: u32, sector: u64, len: usize) -> Result<(), Error> {
    if len == 0 || len > PAGE_SIZE as usize || len % SECTOR != 0 {
        return Err(Error::TooBig);
    }
    if sector.checked_add((len / SECTOR) as u64).is_none_or(|end| end > b.sectors) {
        return Err(Error::OutOfRange);
    }
    let h = b.header.as_mut_ptr();
    unsafe {
        write_volatile(h as *mut u32, kind);
        write_volatile(h.add(4) as *mut u32, 0);
        write_volatile(h.add(8) as *mut u64, sector);
        write_volatile(h.add(16), 0xff);
    }
    let reading = kind == BLK_IN;
    b.q.run(&b.t, &[(b.header.phys, 16, false), (b.data.phys, len as u32, reading), (b.header.phys + 16, 1, true)])?;
    match unsafe { read_volatile(h.add(16)) } {
        0 => Ok(()),
        s => Err(Error::Device(s)),
    }
}

/// Read whole sectors starting at `sector` into `out` (a multiple of 512 bytes, ≤ 4096).
pub fn read_sectors(sector: u64, out: &mut [u8]) -> Result<(), Error> {
    let mut guard = BLK.lock();
    let b = guard.as_mut().ok_or(Error::NoDevice)?;
    blk_request(b, BLK_IN, sector, out.len())?;
    unsafe { core::ptr::copy_nonoverlapping(b.data.as_mut_ptr(), out.as_mut_ptr(), out.len()) };
    Ok(())
}

/// Write whole sectors starting at `sector`.
pub fn write_sectors(sector: u64, data: &[u8]) -> Result<(), Error> {
    let mut guard = BLK.lock();
    let b = guard.as_mut().ok_or(Error::NoDevice)?;
    if b.read_only {
        return Err(Error::ReadOnly);
    }
    if data.len() > PAGE_SIZE as usize {
        return Err(Error::TooBig);
    }
    unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), b.data.as_mut_ptr(), data.len()) };
    blk_request(b, BLK_OUT, sector, data.len())
}

// ── Network card ───────────────────────────────────────────────────────────

const NET_F_MAC: u32 = 1 << 5;
/// The legacy virtio-net header in front of every frame (no offloads used).
const NET_HDR: usize = 10;
const RX_BUFFERS: u16 = 16;

struct Net {
    t: Transport,
    rx: Queue,
    tx: Queue,
    rx_bufs: alloc::vec::Vec<Frame>,
    tx_buf: Frame,
    mac: [u8; 6],
    sent: u64,
    received: u64,
}

unsafe impl Send for Net {}

static NET: Mutex<Option<Net>> = Mutex::new(None);

pub fn net_mac() -> Option<[u8; 6]> {
    NET.lock().as_ref().map(|n| n.mac)
}

/// (frames sent, frames received)
pub fn net_counters() -> (u64, u64) {
    NET.lock().as_ref().map_or((0, 0), |n| (n.sent, n.received))
}

/// Send one Ethernet frame (without the CRC).
pub fn net_send(frame: &[u8]) -> Result<(), Error> {
    let mut guard = NET.lock();
    let n = guard.as_mut().ok_or(Error::NoDevice)?;
    if frame.len() + NET_HDR > PAGE_SIZE as usize {
        return Err(Error::TooBig);
    }
    let buf = n.tx_buf.as_mut_ptr();
    unsafe {
        core::ptr::write_bytes(buf, 0, NET_HDR);
        core::ptr::copy_nonoverlapping(frame.as_ptr(), buf.add(NET_HDR), frame.len());
    }
    let phys = n.tx_buf.phys;
    n.tx.run(&n.t, &[(phys, (NET_HDR + frame.len()) as u32, false)])?;
    n.sent += 1;
    Ok(())
}

/// The next received Ethernet frame, if one is waiting.
pub fn net_recv() -> Option<alloc::vec::Vec<u8>> {
    let mut guard = NET.lock();
    let n = guard.as_mut()?;
    let (id, len) = n.rx.take_used()?;
    let buf = *n.rx_bufs.get(id as usize)?;
    let len = (len as usize).min(PAGE_SIZE as usize);
    let frame = if len > NET_HDR {
        unsafe { core::slice::from_raw_parts(buf.as_mut_ptr().add(NET_HDR), len - NET_HDR) }.to_vec()
    } else {
        alloc::vec::Vec::new()
    };
    // Give the buffer back to the device.
    n.rx.submit(&n.t, id, &[(buf.phys, PAGE_SIZE as u32, true)]);
    n.received += 1;
    Some(frame)
}

// ── Setup ──────────────────────────────────────────────────────────────────

/// Find and start the virtio devices. Returns the names of the drivers that started.
pub fn init() -> alloc::vec::Vec<&'static str> {
    let mut started = alloc::vec::Vec::new();
    if let Some(dev) = pci::find(VENDOR, &[0x1005]) {
        if let Some((t, _)) = Transport::start(&dev, 0) {
            if let (Some(q), Some(buf)) = (t.queue(0), memory::allocate_frame()) {
                t.ready();
                *RNG.lock() = Some(Rng { t, q, buf });
                started.push("virtio-rng");
            }
        }
    }
    if let Some(dev) = pci::find(VENDOR, &[0x1001]) {
        if let Some((t, features)) = Transport::start(&dev, BLK_F_RO) {
            let sectors = t.r32(CONFIG) as u64 | (t.r32(CONFIG + 4) as u64) << 32;
            if let (Some(q), Some(header), Some(data)) = (t.queue(0), memory::allocate_frame(), memory::allocate_frame()) {
                t.ready();
                *BLK.lock() = Some(Blk { t, q, header, data, sectors, read_only: features & BLK_F_RO != 0 });
                started.push("virtio-blk");
            }
        }
    }
    if let Some(dev) = pci::find(VENDOR, &[0x1000]) {
        if let Some((t, features)) = Transport::start(&dev, NET_F_MAC) {
            let mut mac = [0u8; 6];
            if features & NET_F_MAC != 0 {
                for (i, b) in mac.iter_mut().enumerate() {
                    *b = t.r8(CONFIG + i as u16);
                }
            } else {
                mac = [0x02, 0xae, 0x00, 0x00, 0x00, 0x01]; // locally administered
            }
            let rx = t.queue(0);
            let tx = t.queue(1);
            let bufs: alloc::vec::Vec<Frame> = (0..RX_BUFFERS).filter_map(|_| memory::allocate_frame()).collect();
            if let (Some(mut rx), Some(tx), Some(tx_buf), true) = (rx, tx, memory::allocate_frame(), bufs.len() == RX_BUFFERS as usize) {
                for (i, b) in bufs.iter().enumerate() {
                    rx.submit(&t, i as u16, &[(b.phys, PAGE_SIZE as u32, true)]);
                }
                t.ready();
                *NET.lock() = Some(Net { t, rx, tx, rx_bufs: bufs, tx_buf, mac, sent: 0, received: 0 });
                started.push("virtio-net");
            }
        }
    }
    started
}
