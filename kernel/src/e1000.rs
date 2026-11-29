//! Intel 8254x/82574 network cards: VMware's "E1000" (82545EM) and "E1000E"
//! (82574L), QEMU's e1000 (82540EM), and many real machines. Legacy
//! descriptors, polled; 32 receive and 32 transmit descriptors.
use core::ptr::{read_volatile, write_volatile};

use spin::Mutex;

use crate::memory::{self, Frame};
use crate::virtio::Error;
use crate::{paging, pci};

const IDS: &[u16] = &[0x100E, 0x100F, 0x1004, 0x10D3, 0x10F5, 0x153A, 0x15B8];
const N: usize = 32;
const BUF: usize = 2048;

const CTRL: usize = 0x0000;
const STATUS: usize = 0x0008;
const EERD: usize = 0x0014;
const IMC: usize = 0x00D8;
const RCTL: usize = 0x0100;
const TCTL: usize = 0x0400;
const TIPG: usize = 0x0410;
const RDBAL: usize = 0x2800;
const RDBAH: usize = 0x2804;
const RDLEN: usize = 0x2808;
const RDH: usize = 0x2810;
const RDT: usize = 0x2818;
const TDBAL: usize = 0x3800;
const TDBAH: usize = 0x3804;
const TDLEN: usize = 0x3808;
const TDH: usize = 0x3810;
const TDT: usize = 0x3818;
const MTA: usize = 0x5200;
const RAL: usize = 0x5400;
const RAH: usize = 0x5404;

struct Card {
    regs: *mut u8,
    rx_ring: Frame,
    tx_ring: Frame,
    /// Buffers, two per page.
    rx_bufs: alloc::vec::Vec<Frame>,
    tx_bufs: alloc::vec::Vec<Frame>,
    rx_next: usize,
    tx_next: usize,
    mac: [u8; 6],
    sent: u64,
    received: u64,
    model: u16,
}

unsafe impl Send for Card {}

static CARD: Mutex<Option<Card>> = Mutex::new(None);

impl Card {
    fn r(&self, off: usize) -> u32 {
        unsafe { read_volatile(self.regs.add(off) as *const u32) }
    }
    fn w(&self, off: usize, v: u32) {
        unsafe { write_volatile(self.regs.add(off) as *mut u32, v) }
    }
    fn buf(bufs: &[Frame], i: usize) -> (u64, *mut u8) {
        let f = bufs[i / 2];
        let off = (i % 2) * BUF;
        (f.phys + off as u64, unsafe { f.as_mut_ptr().add(off) })
    }
    fn desc(ring: Frame, i: usize) -> *mut u8 {
        unsafe { ring.as_mut_ptr().add(i * 16) }
    }

    /// The MAC from the EEPROM (when the receive address isn't set up yet).
    fn eeprom_mac(&self) -> Option<[u8; 6]> {
        let mut mac = [0u8; 6];
        for word in 0..3u32 {
            // 8254x: address at bit 8, done at bit 4; 82574: address at bit 2, done at bit 1.
            let (shift, done) = if self.model == 0x10D3 { (2, 1 << 1) } else { (8, 1 << 4) };
            self.w(EERD, 1 | (word << shift));
            let v = (0..100_000).map(|_| self.r(EERD)).find(|v| v & done != 0)?;
            let data = (v >> 16) as u16;
            mac[word as usize * 2] = data as u8;
            mac[word as usize * 2 + 1] = (data >> 8) as u8;
        }
        Some(mac)
    }
}

pub fn init() -> Option<&'static str> {
    let dev = pci::devices().into_iter().find(|d| d.vendor == 0x8086 && IDS.contains(&d.device))?;
    dev.enable();
    let bar0 = dev.bars[0];
    if bar0 & 1 != 0 {
        return None; // we want the memory-mapped registers
    }
    let mut phys = (bar0 & !0xF) as u64;
    if (bar0 >> 1) & 3 == 2 {
        phys |= (dev.bars[1] as u64) << 32;
    }
    let regs = paging::map_mmio(phys, 0x20000)?;
    let mut card = Card {
        regs,
        rx_ring: memory::allocate_frame()?,
        tx_ring: memory::allocate_frame()?,
        rx_bufs: (0..N / 2).filter_map(|_| memory::allocate_frame()).collect(),
        tx_bufs: (0..N / 2).filter_map(|_| memory::allocate_frame()).collect(),
        rx_next: 0,
        tx_next: 0,
        mac: [0; 6],
        sent: 0,
        received: 0,
        model: dev.device,
    };
    if card.rx_bufs.len() < N / 2 || card.tx_bufs.len() < N / 2 {
        return None;
    }
    // Reset, then bring the link up.
    card.w(IMC, u32::MAX);
    card.w(CTRL, card.r(CTRL) | (1 << 26));
    for _ in 0..1_000_000 {
        core::hint::spin_loop();
    }
    card.w(IMC, u32::MAX);
    card.w(CTRL, (card.r(CTRL) | (1 << 6) | (1 << 5)) & !(1 << 3) & !(1 << 31));
    // The address: from the receive-address register, or the EEPROM.
    let (ral, rah) = (card.r(RAL), card.r(RAH));
    card.mac = if rah & (1 << 31) != 0 {
        [ral as u8, (ral >> 8) as u8, (ral >> 16) as u8, (ral >> 24) as u8, rah as u8, (rah >> 8) as u8]
    } else {
        let mac = card.eeprom_mac()?;
        card.w(RAL, u32::from_le_bytes([mac[0], mac[1], mac[2], mac[3]]));
        card.w(RAH, u16::from_le_bytes([mac[4], mac[5]]) as u32 | (1 << 31));
        mac
    };
    for i in 0..128 {
        card.w(MTA + i * 4, 0);
    }
    // Receive ring: every descriptor owns a 2 KiB buffer.
    for i in 0..N {
        let (addr, _) = Card::buf(&card.rx_bufs, i);
        let d = Card::desc(card.rx_ring, i);
        unsafe {
            write_volatile(d as *mut u64, addr);
            write_volatile(d.add(8) as *mut u64, 0);
        }
    }
    card.w(RDBAL, card.rx_ring.phys as u32);
    card.w(RDBAH, (card.rx_ring.phys >> 32) as u32);
    card.w(RDLEN, (N * 16) as u32);
    card.w(RDH, 0);
    card.w(RDT, N as u32 - 1);
    // Enable, accept broadcast, strip the CRC, 2 KiB buffers.
    card.w(RCTL, (1 << 1) | (1 << 15) | (1 << 26));
    // Transmit ring.
    card.w(TDBAL, card.tx_ring.phys as u32);
    card.w(TDBAH, (card.tx_ring.phys >> 32) as u32);
    card.w(TDLEN, (N * 16) as u32);
    card.w(TDH, 0);
    card.w(TDT, 0);
    card.w(TCTL, (1 << 1) | (1 << 3) | (0x0F << 4) | (0x40 << 12));
    card.w(TIPG, 0x0060_200A);
    let model = match card.model {
        0x10D3 => "e1000e (82574L)",
        0x100F => "e1000 (82545EM)",
        0x100E => "e1000 (82540EM)",
        _ => "e1000",
    };
    *CARD.lock() = Some(card);
    Some(model)
}

pub fn mac() -> Option<[u8; 6]> {
    CARD.lock().as_ref().map(|c| c.mac)
}

pub fn counters() -> (u64, u64) {
    CARD.lock().as_ref().map_or((0, 0), |c| (c.sent, c.received))
}

pub fn link_up() -> bool {
    CARD.lock().as_ref().is_some_and(|c| c.r(STATUS) & 2 != 0)
}

pub fn send(frame: &[u8]) -> Result<(), Error> {
    let mut guard = CARD.lock();
    let c = guard.as_mut().ok_or(Error::NoDevice)?;
    if frame.len() > BUF {
        return Err(Error::TooBig);
    }
    let i = c.tx_next;
    let (addr, buf) = Card::buf(&c.tx_bufs, i);
    let d = Card::desc(c.tx_ring, i);
    unsafe {
        // Wait for this slot to be free (its last use done).
        let status = d.add(12);
        if read_volatile(d as *const u64) != 0 && !(0..1_000_000).any(|_| read_volatile(status) & 1 != 0) {
            return Err(Error::Timeout);
        }
        core::ptr::copy_nonoverlapping(frame.as_ptr(), buf, frame.len());
        write_volatile(d as *mut u64, addr);
        write_volatile(d.add(8) as *mut u16, frame.len() as u16);
        write_volatile(d.add(10), 0u8);
        write_volatile(d.add(11), 0b1011u8); // end of packet, insert CRC, report status
        write_volatile(d.add(12), 0u8);
    }
    c.tx_next = (i + 1) % N;
    c.w(TDT, c.tx_next as u32);
    c.sent += 1;
    Ok(())
}

pub fn recv() -> Option<alloc::vec::Vec<u8>> {
    let mut guard = CARD.lock();
    let c = guard.as_mut()?;
    let i = c.rx_next;
    let d = Card::desc(c.rx_ring, i);
    let status = unsafe { read_volatile(d.add(12)) };
    if status & 1 == 0 {
        return None;
    }
    let len = unsafe { read_volatile(d.add(8) as *const u16) } as usize;
    let (_, buf) = Card::buf(&c.rx_bufs, i);
    let frame = unsafe { core::slice::from_raw_parts(buf, len.min(BUF)) }.to_vec();
    unsafe { write_volatile(d.add(12), 0u8) };
    c.w(RDT, i as u32);
    c.rx_next = (i + 1) % N;
    c.received += 1;
    Some(frame)
}
