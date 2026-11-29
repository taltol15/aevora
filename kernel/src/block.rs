//! The disk, whichever driver found one: virtio-blk (QEMU) or AHCI (SATA).
//! With neither (e.g. a VM with only a SCSI controller), an 8 MiB disk in
//! RAM, so files, the cloud link and Aevora AI still work until power-off.
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU8, Ordering};

use spin::Mutex;

use crate::ahci;
use crate::virtio::{self, DiskInfo, Error, SECTOR};

const RAM_SECTORS: u64 = 8 * 1024 * 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    None = 0,
    Virtio = 1,
    Ahci = 2,
    Ram = 3,
}

static KIND: AtomicU8 = AtomicU8::new(0);
static RAM: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// Pick the disk after the drivers have looked (call once, at boot).
pub fn init() -> Kind {
    let kind = if virtio::disk_info().is_some() {
        Kind::Virtio
    } else if ahci::disk_info().is_some() {
        Kind::Ahci
    } else {
        *RAM.lock() = vec![0; (RAM_SECTORS as usize) * SECTOR];
        Kind::Ram
    };
    KIND.store(kind as u8, Ordering::Relaxed);
    kind
}

pub fn kind() -> Kind {
    match KIND.load(Ordering::Relaxed) {
        1 => Kind::Virtio,
        2 => Kind::Ahci,
        3 => Kind::Ram,
        _ => Kind::None,
    }
}

pub fn info() -> Option<DiskInfo> {
    match kind() {
        Kind::Virtio => virtio::disk_info(),
        Kind::Ahci => ahci::disk_info(),
        Kind::Ram => Some(DiskInfo { sectors: RAM_SECTORS, read_only: false }),
        Kind::None => None,
    }
}

fn ram_range(sector: u64, len: usize) -> Result<core::ops::Range<usize>, Error> {
    if len == 0 || len % SECTOR != 0 || len > 4096 {
        return Err(Error::TooBig);
    }
    if sector.checked_add((len / SECTOR) as u64).is_none_or(|end| end > RAM_SECTORS) {
        return Err(Error::OutOfRange);
    }
    let start = sector as usize * SECTOR;
    Ok(start..start + len)
}

pub fn read_sectors(sector: u64, out: &mut [u8]) -> Result<(), Error> {
    match kind() {
        Kind::Virtio => virtio::read_sectors(sector, out),
        Kind::Ahci => ahci::read_sectors(sector, out),
        Kind::Ram => {
            let r = ram_range(sector, out.len())?;
            out.copy_from_slice(&RAM.lock()[r]);
            Ok(())
        }
        Kind::None => Err(Error::NoDevice),
    }
}

pub fn write_sectors(sector: u64, data: &[u8]) -> Result<(), Error> {
    match kind() {
        Kind::Virtio => virtio::write_sectors(sector, data),
        Kind::Ahci => ahci::write_sectors(sector, data),
        Kind::Ram => {
            let r = ram_range(sector, data.len())?;
            RAM.lock()[r].copy_from_slice(data);
            Ok(())
        }
        Kind::None => Err(Error::NoDevice),
    }
}
