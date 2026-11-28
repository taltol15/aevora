//! Loading user programs (static ELF64 executables) into an address space.
//! Every field is validated: a program file is untrusted input.
use crate::memory::PAGE_SIZE;
use crate::paging::{AddressSpace, MapError, USER_END};

/// Where every process's stack lives (top, exclusive) and how big it is.
pub const STACK_TOP: u64 = 0x0000_7fff_ffff_0000;
pub const STACK_PAGES: u64 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadError {
    NotElf,
    Unsupported(&'static str),
    BadSegment,
    Memory(MapError),
}

impl From<MapError> for LoadError {
    fn from(e: MapError) -> Self {
        LoadError::Memory(e)
    }
}

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(o..o + 8)?.try_into().ok()?))
}

/// Build a new address space with the program and a stack. Returns it and the entry point.
pub fn load(image: &[u8]) -> Result<(AddressSpace, u64), LoadError> {
    if image.get(0..4) != Some(b"\x7fELF") {
        return Err(LoadError::NotElf);
    }
    if image.get(4) != Some(&2) || image.get(5) != Some(&1) {
        return Err(LoadError::Unsupported("not 64-bit little-endian"));
    }
    if u16_at(image, 16) != Some(2) {
        return Err(LoadError::Unsupported("not a static executable"));
    }
    if u16_at(image, 18) != Some(0x3E) {
        return Err(LoadError::Unsupported("not x86_64"));
    }
    let entry = u64_at(image, 24).ok_or(LoadError::NotElf)?;
    let phoff = u64_at(image, 32).ok_or(LoadError::NotElf)? as usize;
    let phentsize = u16_at(image, 54).ok_or(LoadError::NotElf)? as usize;
    let phnum = u16_at(image, 56).ok_or(LoadError::NotElf)? as usize;
    if phentsize < 56 || phnum > 64 {
        return Err(LoadError::Unsupported("odd program headers"));
    }

    let mut space = AddressSpace::new()?;
    let mut entry_ok = false;
    for i in 0..phnum {
        let ph = phoff + i * phentsize;
        if u32_at(image, ph) != Some(1) {
            continue; // not PT_LOAD
        }
        let offset = u64_at(image, ph + 8).ok_or(LoadError::BadSegment)? as usize;
        let vaddr = u64_at(image, ph + 16).ok_or(LoadError::BadSegment)?;
        let filesz = u64_at(image, ph + 32).ok_or(LoadError::BadSegment)? as usize;
        let memsz = u64_at(image, ph + 40).ok_or(LoadError::BadSegment)?;
        let end = vaddr.checked_add(memsz).ok_or(LoadError::BadSegment)?;
        if filesz as u64 > memsz || end > STACK_TOP - STACK_PAGES * PAGE_SIZE || vaddr < PAGE_SIZE || end > USER_END {
            return Err(LoadError::BadSegment);
        }
        let data = image.get(offset..offset.checked_add(filesz).ok_or(LoadError::BadSegment)?).ok_or(LoadError::BadSegment)?;
        // Map every page the segment touches (segments may share a page).
        let mut page = vaddr & !(PAGE_SIZE - 1);
        while page < end {
            if !space.is_mapped(page) {
                space.map_new_page(page)?;
            }
            page += PAGE_SIZE;
        }
        if !space.write(vaddr, data) {
            return Err(LoadError::BadSegment);
        }
        if (vaddr..end).contains(&entry) {
            entry_ok = true;
        }
    }
    if !entry_ok {
        return Err(LoadError::Unsupported("entry point outside the program"));
    }
    for p in 0..STACK_PAGES {
        space.map_new_page(STACK_TOP - (p + 1) * PAGE_SIZE)?;
    }
    Ok((space, entry))
}
