//! Address spaces for user processes.
//!
//! Each process gets its own 4-level page table. The upper half (kernel code,
//! heap, the HHDM) is shared with every process but mapped *without* the
//! user bit, so ring 3 can't touch it. The lower half belongs to the process.
use alloc::vec::Vec;
use core::arch::asm;
use core::sync::atomic::{AtomicU64, Ordering};

use crate::memory::{self, Frame, PAGE_SIZE};

const PRESENT: u64 = 1;
const WRITABLE: u64 = 1 << 1;
const USER: u64 = 1 << 2;
const HUGE: u64 = 1 << 7;
const ADDR_MASK: u64 = 0x000f_ffff_ffff_f000;

/// Top of user space (exclusive): the lower canonical half.
pub const USER_END: u64 = 0x0000_8000_0000_0000;
/// Most memory one process may own, in pages (programs + stack + tables).
pub const MAX_PAGES: usize = 4096;

static KERNEL_PML4: AtomicU64 = AtomicU64::new(0);

pub fn init() {
    KERNEL_PML4.store(read_cr3(), Ordering::Relaxed);
}

pub fn read_cr3() -> u64 {
    let v: u64;
    unsafe { asm!("mov {}, cr3", out(reg) v, options(nomem, nostack, preserves_flags)) };
    v & ADDR_MASK
}

/// Switch page tables. Safe as long as `pml4` maps the kernel's upper half.
pub unsafe fn write_cr3(pml4: u64) {
    asm!("mov cr3, {}", in(reg) pml4, options(nostack, preserves_flags));
}

pub fn kernel_pml4() -> u64 {
    KERNEL_PML4.load(Ordering::Relaxed)
}

const NO_CACHE: u64 = (1 << 3) | (1 << 4); // PWT | PCD

/// Make a device's registers (`size` bytes at physical `phys`) reachable,
/// uncached, at HHDM + phys in the kernel's half of every address space.
/// The bootloader maps RAM there but not device memory. Call at boot,
/// before any process exists (their tables copy the kernel half).
pub fn map_mmio(phys: u64, size: u64) -> Option<*mut u8> {
    let hhdm = memory::hhdm_offset();
    let start = phys & !(PAGE_SIZE - 1);
    let end = (phys + size).div_ceil(PAGE_SIZE) * PAGE_SIZE;
    let mut page = start;
    'pages: while page < end {
        let virt = hhdm + page;
        let idx = AddressSpace::indices(virt);
        let mut t = kernel_pml4();
        for (level, &i) in idx[..3].iter().enumerate() {
            let entry = table(t)[i];
            if entry & PRESENT != 0 && entry & HUGE != 0 {
                // Already covered by a large page (1 GiB or 2 MiB).
                let span = if level == 1 { 1u64 << 30 } else { 1u64 << 21 };
                page = (page & !(span - 1)) + span;
                continue 'pages;
            }
            t = if entry & PRESENT != 0 {
                entry & ADDR_MASK
            } else {
                let f = memory::allocate_frame()?;
                table(t)[i] = f.phys | PRESENT | WRITABLE;
                f.phys
            };
        }
        let leaf = &mut table(t)[idx[3]];
        if *leaf & PRESENT == 0 {
            *leaf = page | PRESENT | WRITABLE | NO_CACHE;
            unsafe { asm!("invlpg [{}]", in(reg) virt, options(nostack, preserves_flags)) };
        }
        page += PAGE_SIZE;
    }
    Some((hhdm + phys) as *mut u8)
}

fn table(phys: u64) -> &'static mut [u64; 512] {
    unsafe { &mut *(Frame { phys }.as_mut_ptr() as *mut [u64; 512]) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapError {
    OutOfMemory,
    NotUserAddress,
    TooBig,
    AlreadyMapped,
}

pub struct AddressSpace {
    pub pml4: u64,
    /// Every frame this space owns (tables and pages), freed on drop.
    owned: Vec<Frame>,
}

impl AddressSpace {
    pub fn new() -> Result<Self, MapError> {
        let pml4 = memory::allocate_frame().ok_or(MapError::OutOfMemory)?;
        let kernel = table(kernel_pml4());
        let new = table(pml4.phys);
        new[256..].copy_from_slice(&kernel[256..]);
        Ok(AddressSpace { pml4: pml4.phys, owned: alloc::vec![pml4] })
    }

    pub fn pages(&self) -> usize {
        self.owned.len()
    }

    fn take_frame(&mut self) -> Result<Frame, MapError> {
        if self.owned.len() >= MAX_PAGES {
            return Err(MapError::TooBig);
        }
        let f = memory::allocate_frame().ok_or(MapError::OutOfMemory)?;
        self.owned.push(f);
        Ok(f)
    }

    pub(crate) fn indices(vaddr: u64) -> [usize; 4] {
        [(vaddr >> 39) as usize & 511, (vaddr >> 30) as usize & 511, (vaddr >> 21) as usize & 511, (vaddr >> 12) as usize & 511]
    }

    /// Map a fresh, zeroed, user-accessible page at `vaddr` (page-aligned).
    pub fn map_new_page(&mut self, vaddr: u64) -> Result<Frame, MapError> {
        if vaddr >= USER_END || vaddr % PAGE_SIZE != 0 {
            return Err(MapError::NotUserAddress);
        }
        let idx = Self::indices(vaddr);
        let mut t = self.pml4;
        for &i in &idx[..3] {
            let entry = table(t)[i];
            t = if entry & PRESENT != 0 {
                entry & ADDR_MASK
            } else {
                let f = self.take_frame()?;
                table(t)[i] = f.phys | PRESENT | WRITABLE | USER;
                f.phys
            };
        }
        if table(t)[idx[3]] & PRESENT != 0 {
            return Err(MapError::AlreadyMapped);
        }
        let page = self.take_frame()?;
        table(t)[idx[3]] = page.phys | PRESENT | WRITABLE | USER;
        Ok(page)
    }

    /// The physical address behind a user virtual address, if mapped for user access.
    pub fn translate(&self, vaddr: u64) -> Option<u64> {
        if vaddr >= USER_END {
            return None;
        }
        let idx = Self::indices(vaddr);
        let mut t = self.pml4;
        for (level, &i) in idx.iter().enumerate() {
            let entry = table(t)[i];
            if entry & PRESENT == 0 || entry & USER == 0 || (level < 3 && entry & HUGE != 0) {
                return None;
            }
            t = entry & ADDR_MASK;
        }
        Some(t + (vaddr & (PAGE_SIZE - 1)))
    }

    pub fn is_mapped(&self, vaddr: u64) -> bool {
        self.translate(vaddr & !(PAGE_SIZE - 1)).is_some()
    }

    /// Copy bytes out of the process. Fails if any byte isn't user memory.
    pub fn read(&self, vaddr: u64, len: usize) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(len);
        let mut addr = vaddr;
        let end = vaddr.checked_add(len as u64)?;
        while addr < end {
            let phys = self.translate(addr)?;
            let chunk = ((PAGE_SIZE - (addr & (PAGE_SIZE - 1))).min(end - addr)) as usize;
            let src = Frame { phys: phys & !(PAGE_SIZE - 1) }.as_mut_ptr();
            let off = (phys & (PAGE_SIZE - 1)) as usize;
            out.extend_from_slice(unsafe { core::slice::from_raw_parts(src.add(off), chunk) });
            addr += chunk as u64;
        }
        Some(out)
    }

    /// Copy bytes into the process. Fails (writing nothing) if any byte isn't user memory.
    pub fn write(&self, vaddr: u64, data: &[u8]) -> bool {
        let end = match vaddr.checked_add(data.len() as u64) {
            Some(e) => e,
            None => return false,
        };
        let mut a = vaddr & !(PAGE_SIZE - 1);
        while a < end {
            if self.translate(a).is_none() {
                return false;
            }
            a += PAGE_SIZE;
        }
        let mut addr = vaddr;
        let mut rest = data;
        while !rest.is_empty() {
            let phys = self.translate(addr).expect("checked");
            let chunk = ((PAGE_SIZE - (addr & (PAGE_SIZE - 1))) as usize).min(rest.len());
            let dst = Frame { phys: phys & !(PAGE_SIZE - 1) }.as_mut_ptr();
            unsafe { core::ptr::copy_nonoverlapping(rest.as_ptr(), dst.add((phys & (PAGE_SIZE - 1)) as usize), chunk) };
            addr += chunk as u64;
            rest = &rest[chunk..];
        }
        true
    }
}

impl Drop for AddressSpace {
    fn drop(&mut self) {
        // Never free the tables we're running on.
        debug_assert_ne!(read_cr3(), self.pml4);
        for f in self.owned.drain(..) {
            memory::free_frame(f);
        }
    }
}
