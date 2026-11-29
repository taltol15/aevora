//! SATA disks on an AHCI controller (what VMware, Hyper-V, QEMU's q35 and
//! most real PCs use). One request at a time, polled, through command slot 0.
use core::ptr::{read_volatile, write_volatile};

use spin::Mutex;

use crate::memory::{self, Frame, PAGE_SIZE};
use crate::virtio::{DiskInfo, Error, SECTOR};
use crate::{paging, pci};

const SATA_SIG_DISK: u32 = 0x0000_0101;
const TIMEOUT: u64 = 100_000_000;

struct Port {
    regs: *mut u8,
    /// Command list (1 KiB) at 0, received FIS (256 B) at 1024, command table at 2048.
    mem: Frame,
    data: Frame,
    sectors: u64,
}

unsafe impl Send for Port {}

static DISK: Mutex<Option<Port>> = Mutex::new(None);

impl Port {
    fn r(&self, off: usize) -> u32 {
        unsafe { read_volatile(self.regs.add(off) as *const u32) }
    }
    fn w(&self, off: usize, v: u32) {
        unsafe { write_volatile(self.regs.add(off) as *mut u32, v) }
    }

    fn wait(&self, off: usize, mask: u32, value: u32) -> bool {
        (0..TIMEOUT).any(|_| {
            let ok = self.r(off) & mask == value;
            core::hint::spin_loop();
            ok
        })
    }

    /// Run one ATA command with one data buffer (≤ 4 KiB). `write`: data goes to the disk.
    fn command(&mut self, cmd: u8, lba: u64, count: u16, bytes: usize, write: bool) -> Result<(), Error> {
        let base = self.mem.as_mut_ptr();
        unsafe {
            // Command header, slot 0: FIS length 5 dwords, W bit, one PRD.
            let hdr = base as *mut u32;
            write_volatile(hdr, 5 | if write { 1 << 6 } else { 0 } | (1 << 16));
            write_volatile(hdr.add(1), 0);
            let table = self.mem.phys + 2048;
            write_volatile(hdr.add(2), table as u32);
            write_volatile(hdr.add(3), (table >> 32) as u32);
            // Command table: the FIS, then one PRD entry at 0x80.
            let t = base.add(2048);
            core::ptr::write_bytes(t, 0, 0x90);
            let fis = [
                0x27, 0x80, cmd, 0,
                lba as u8, (lba >> 8) as u8, (lba >> 16) as u8, 0x40,
                (lba >> 24) as u8, (lba >> 32) as u8, (lba >> 40) as u8, 0,
                count as u8, (count >> 8) as u8, 0, 0,
            ];
            core::ptr::copy_nonoverlapping(fis.as_ptr(), t, fis.len());
            let prd = t.add(0x80) as *mut u32;
            write_volatile(prd, self.data.phys as u32);
            write_volatile(prd.add(1), (self.data.phys >> 32) as u32);
            write_volatile(prd.add(3), (bytes as u32 - 1) & 0x3F_FFFF);
        }
        // Wait until the device isn't busy, then issue and poll.
        if !self.wait(0x20, 0x88, 0) {
            return Err(Error::Timeout);
        }
        self.w(0x10, u32::MAX); // clear interrupt status
        self.w(0x38, 1);
        let done = (0..TIMEOUT).any(|_| {
            core::hint::spin_loop();
            self.r(0x38) & 1 == 0 || self.r(0x10) & (1 << 30) != 0
        });
        if !done {
            return Err(Error::Timeout);
        }
        if self.r(0x10) & (1 << 30) != 0 || self.r(0x20) & 1 != 0 {
            return Err(Error::Device((self.r(0x20) >> 8) as u8));
        }
        Ok(())
    }
}

/// Find an AHCI controller and its first SATA disk. Returns a description.
pub fn init() -> Option<alloc::string::String> {
    let dev = pci::devices().into_iter().find(|d| d.class == 0x01 && d.subclass == 0x06)?;
    dev.enable();
    let abar = (dev.bars[5] & !0xF) as u64;
    if abar == 0 {
        return None;
    }
    let hba = paging::map_mmio(abar, 0x1100)?;
    let hr = |off: usize| unsafe { read_volatile(hba.add(off) as *const u32) };
    let hw = |off: usize, v: u32| unsafe { write_volatile(hba.add(off) as *mut u32, v) };
    hw(0x04, hr(0x04) | (1 << 31)); // AHCI mode
    let implemented = hr(0x0C);
    for i in 0..32 {
        if implemented & (1 << i) == 0 {
            continue;
        }
        let regs = unsafe { hba.add(0x100 + i * 0x80) };
        let pr = |off: usize| unsafe { read_volatile(regs.add(off) as *const u32) };
        // A device is there (DET = 3) and it's a disk, not a CD drive.
        if pr(0x28) & 0xF != 3 || pr(0x24) != SATA_SIG_DISK {
            continue;
        }
        let (mem, data) = (memory::allocate_frame()?, memory::allocate_frame()?);
        let mut port = Port { regs, mem, data, sectors: 0 };
        // Stop the port, give it our memory, start it again.
        port.w(0x18, port.r(0x18) & !1);
        port.wait(0x18, 1 << 15, 0);
        port.w(0x18, port.r(0x18) & !(1 << 4));
        port.wait(0x18, 1 << 14, 0);
        port.w(0x00, mem.phys as u32);
        port.w(0x04, (mem.phys >> 32) as u32);
        port.w(0x08, (mem.phys + 1024) as u32);
        port.w(0x0C, ((mem.phys + 1024) >> 32) as u32);
        port.w(0x30, u32::MAX); // clear errors
        port.w(0x10, u32::MAX);
        port.w(0x18, port.r(0x18) | (1 << 4)); // FIS receive on
        port.w(0x18, port.r(0x18) | 1); // start
        // IDENTIFY: how big is it?
        if port.command(0xEC, 0, 0, 512, false).is_err() {
            continue;
        }
        let id = unsafe { core::slice::from_raw_parts(port.data.as_mut_ptr() as *const u16, 256) };
        let lba48 = id[100] as u64 | (id[101] as u64) << 16 | (id[102] as u64) << 32 | (id[103] as u64) << 48;
        port.sectors = if lba48 != 0 { lba48 } else { id[60] as u64 | (id[61] as u64) << 16 };
        let mib = port.sectors / 2048;
        *DISK.lock() = Some(port);
        return Some(alloc::format!("ahci ({mib} MiB SATA disk)"));
    }
    None
}

pub fn disk_info() -> Option<DiskInfo> {
    DISK.lock().as_ref().map(|p| DiskInfo { sectors: p.sectors, read_only: false })
}

fn check(p: &Port, sector: u64, len: usize) -> Result<(), Error> {
    if len == 0 || len > PAGE_SIZE as usize || len % SECTOR != 0 {
        return Err(Error::TooBig);
    }
    if sector.checked_add((len / SECTOR) as u64).is_none_or(|end| end > p.sectors) {
        return Err(Error::OutOfRange);
    }
    Ok(())
}

pub fn read_sectors(sector: u64, out: &mut [u8]) -> Result<(), Error> {
    let mut guard = DISK.lock();
    let p = guard.as_mut().ok_or(Error::NoDevice)?;
    check(p, sector, out.len())?;
    p.command(0x25, sector, (out.len() / SECTOR) as u16, out.len(), false)?; // READ DMA EXT
    unsafe { core::ptr::copy_nonoverlapping(p.data.as_mut_ptr(), out.as_mut_ptr(), out.len()) };
    Ok(())
}

pub fn write_sectors(sector: u64, data: &[u8]) -> Result<(), Error> {
    let mut guard = DISK.lock();
    let p = guard.as_mut().ok_or(Error::NoDevice)?;
    check(p, sector, data.len())?;
    unsafe { core::ptr::copy_nonoverlapping(data.as_ptr(), p.data.as_mut_ptr(), data.len()) };
    p.command(0x35, sector, (data.len() / SECTOR) as u16, data.len(), true) // WRITE DMA EXT
}
