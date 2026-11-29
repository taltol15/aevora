//! AevFS: a small, flat file system on the virtio disk.
//!
//! Layout, in 4 KiB blocks (8 sectors each):
//!
//! ```text
//! 0      superblock  "AEVORAFS", version, block count
//! 1      allocation bitmap (one bit per block)
//! 2..5   directory: 128 entries of 128 bytes
//! 6..    file data
//! ```
//!
//! A directory entry holds the name (≤ 47 bytes), size, modification time
//! and up to 16 direct block numbers, so files are up to 64 KiB. Writes put
//! the new data in fresh blocks first and only then switch the directory
//! entry, so an interrupted write leaves the old file intact.
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use spin::Mutex;

use crate::virtio;

pub const BLOCK: usize = 4096;
const SECTORS_PER_BLOCK: u64 = (BLOCK / virtio::SECTOR) as u64;
const MAGIC: &[u8; 8] = b"AEVORAFS";
const VERSION: u32 = 1;
const BITMAP_BLOCK: u32 = 1;
const DIR_START: u32 = 2;
const DIR_BLOCKS: u32 = 4;
const DATA_START: u32 = DIR_START + DIR_BLOCKS;
const ENTRY: usize = 128;
pub const MAX_FILES: usize = DIR_BLOCKS as usize * BLOCK / ENTRY;
const DIRECT: usize = 16;
pub const MAX_FILE: usize = DIRECT * BLOCK;
pub const MAX_NAME: usize = 47;
/// Sectors at the end of the disk the file system never touches (raw driver tests use them).
pub const RESERVED_TAIL_SECTORS: u64 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    NotMounted,
    BadName,
    NotFound,
    TooBig,
    DiskFull,
    DirectoryFull,
    DiskTooSmall,
    Disk(virtio::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::NotMounted => write!(f, "no file system (no disk?)"),
            Error::BadName => write!(f, "names are 1–{MAX_NAME} letters, digits, '.', '-' or '_'"),
            Error::NotFound => write!(f, "no such file"),
            Error::TooBig => write!(f, "files are at most {} KiB", MAX_FILE / 1024),
            Error::DiskFull => write!(f, "the disk is full"),
            Error::DirectoryFull => write!(f, "at most {MAX_FILES} files"),
            Error::DiskTooSmall => write!(f, "the disk is too small for a file system"),
            Error::Disk(e) => write!(f, "disk: {e}"),
        }
    }
}

#[derive(Clone, Default)]
struct Entry {
    name: String,
    size: u32,
    modified: u64,
    blocks: [u32; DIRECT],
}

impl Entry {
    fn encode(&self, out: &mut [u8]) {
        out.fill(0);
        out[0] = self.name.len() as u8;
        out[1..1 + self.name.len()].copy_from_slice(self.name.as_bytes());
        out[48..52].copy_from_slice(&self.size.to_le_bytes());
        out[52..60].copy_from_slice(&self.modified.to_le_bytes());
        for (i, b) in self.blocks.iter().enumerate() {
            out[60 + 4 * i..64 + 4 * i].copy_from_slice(&b.to_le_bytes());
        }
    }

    fn decode(raw: &[u8], total_blocks: u32) -> Option<Entry> {
        let len = raw[0] as usize;
        if len == 0 || len > MAX_NAME {
            return None;
        }
        let name = core::str::from_utf8(&raw[1..1 + len]).ok()?;
        if !valid_name(name) {
            return None;
        }
        let u32_at = |o: usize| u32::from_le_bytes(raw[o..o + 4].try_into().unwrap());
        let size = u32_at(48);
        let mut blocks = [0; DIRECT];
        for (i, b) in blocks.iter_mut().enumerate() {
            *b = u32_at(60 + 4 * i);
        }
        let used = (size as usize).div_ceil(BLOCK);
        // A damaged entry must never point outside the data area.
        if size as usize > MAX_FILE || blocks[..used].iter().any(|&b| b < DATA_START || b >= total_blocks) {
            return None;
        }
        Some(Entry { name: name.into(), size, modified: u64::from_le_bytes(raw[52..60].try_into().unwrap()), blocks })
    }

    fn used_blocks(&self) -> &[u32] {
        &self.blocks[..(self.size as usize).div_ceil(BLOCK)]
    }
}

/// Names starting with '.' are the kernel's own (e.g. the cloud session):
/// the file service never lists, reads or changes them.
pub fn is_private(name: &str) -> bool {
    name.starts_with('.')
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name != "."
        && name != ".."
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_')
}

struct Fs {
    blocks: u32,
    bitmap: Vec<u8>,
    dir: Vec<Option<Entry>>,
}

static FS: Mutex<Option<Fs>> = Mutex::new(None);

fn read_block(n: u32) -> Result<Vec<u8>, Error> {
    let mut b = vec![0; BLOCK];
    virtio::read_sectors(n as u64 * SECTORS_PER_BLOCK, &mut b).map_err(Error::Disk)?;
    Ok(b)
}

fn write_block(n: u32, data: &[u8]) -> Result<(), Error> {
    debug_assert_eq!(data.len(), BLOCK);
    virtio::write_sectors(n as u64 * SECTORS_PER_BLOCK, data).map_err(Error::Disk)
}

impl Fs {
    fn load() -> Result<Option<Fs>, Error> {
        let sb = read_block(0)?;
        if &sb[0..8] != MAGIC || u32::from_le_bytes(sb[8..12].try_into().unwrap()) != VERSION {
            return Ok(None);
        }
        let blocks = u32::from_le_bytes(sb[12..16].try_into().unwrap());
        let max = disk_blocks()?;
        if blocks <= DATA_START || blocks > max {
            return Ok(None);
        }
        let bitmap = read_block(BITMAP_BLOCK)?;
        let mut dir = Vec::with_capacity(MAX_FILES);
        for b in 0..DIR_BLOCKS {
            let raw = read_block(DIR_START + b)?;
            dir.extend(raw.chunks(ENTRY).map(|e| Entry::decode(e, blocks)));
        }
        Ok(Some(Fs { blocks, bitmap, dir }))
    }

    fn format() -> Result<Fs, Error> {
        let blocks = disk_blocks()?;
        if blocks <= DATA_START + 1 {
            return Err(Error::DiskTooSmall);
        }
        let mut fs = Fs { blocks, bitmap: vec![0; BLOCK], dir: vec![None; MAX_FILES] };
        for b in 0..DATA_START {
            fs.set(b, true);
        }
        let mut sb = vec![0; BLOCK];
        sb[0..8].copy_from_slice(MAGIC);
        sb[8..12].copy_from_slice(&VERSION.to_le_bytes());
        sb[12..16].copy_from_slice(&blocks.to_le_bytes());
        fs.save()?;
        write_block(0, &sb)?; // last: the disk only counts as formatted once everything else is there
        Ok(fs)
    }

    fn set(&mut self, b: u32, used: bool) {
        let (byte, bit) = (b as usize / 8, b % 8);
        if used {
            self.bitmap[byte] |= 1 << bit;
        } else {
            self.bitmap[byte] &= !(1 << bit);
        }
    }

    fn is_used(&self, b: u32) -> bool {
        self.bitmap[b as usize / 8] & (1 << (b % 8)) != 0
    }

    fn free_blocks(&self) -> u32 {
        (DATA_START..self.blocks).filter(|&b| !self.is_used(b)).count() as u32
    }

    /// Write the bitmap and directory.
    fn save(&self) -> Result<(), Error> {
        write_block(BITMAP_BLOCK, &self.bitmap)?;
        let mut raw = vec![0; BLOCK];
        for b in 0..DIR_BLOCKS as usize {
            let per = BLOCK / ENTRY;
            for (i, slot) in self.dir[b * per..(b + 1) * per].iter().enumerate() {
                let out = &mut raw[i * ENTRY..(i + 1) * ENTRY];
                match slot {
                    Some(e) => e.encode(out),
                    None => out.fill(0),
                }
            }
            write_block(DIR_START + b as u32, &raw)?;
        }
        Ok(())
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.dir.iter().position(|e| e.as_ref().is_some_and(|e| e.name == name))
    }

    fn write(&mut self, name: &str, data: &[u8], now: u64) -> Result<(), Error> {
        if !valid_name(name) {
            return Err(Error::BadName);
        }
        if data.len() > MAX_FILE {
            return Err(Error::TooBig);
        }
        let slot = match self.find(name) {
            Some(i) => i,
            None => self.dir.iter().position(Option::is_none).ok_or(Error::DirectoryFull)?,
        };
        let need = data.len().div_ceil(BLOCK);
        let fresh: Vec<u32> = (DATA_START..self.blocks).filter(|&b| !self.is_used(b)).take(need).collect();
        if fresh.len() < need {
            return Err(Error::DiskFull);
        }
        let mut entry = Entry { name: name.into(), size: data.len() as u32, modified: now, blocks: [0; DIRECT] };
        for (i, (&b, chunk)) in fresh.iter().zip(data.chunks(BLOCK)).enumerate() {
            let mut block = vec![0; BLOCK];
            block[..chunk.len()].copy_from_slice(chunk);
            write_block(b, &block)?;
            entry.blocks[i] = b;
        }
        for &b in &fresh {
            self.set(b, true);
        }
        if let Some(old) = self.dir[slot].take() {
            for &b in old.used_blocks() {
                self.set(b, false);
            }
        }
        self.dir[slot] = Some(entry);
        self.save()
    }

    fn read(&self, name: &str) -> Result<Vec<u8>, Error> {
        let e = self.dir[self.find(name).ok_or(Error::NotFound)?].as_ref().expect("found");
        let mut out = Vec::with_capacity(e.size as usize);
        for &b in e.used_blocks() {
            out.extend_from_slice(&read_block(b)?);
        }
        out.truncate(e.size as usize);
        Ok(out)
    }

    fn delete(&mut self, name: &str) -> Result<(), Error> {
        let slot = self.find(name).ok_or(Error::NotFound)?;
        let old = self.dir[slot].take().expect("found");
        for &b in old.used_blocks() {
            self.set(b, false);
        }
        self.save()
    }
}

/// How many blocks fit on the disk (and in one bitmap block).
fn disk_blocks() -> Result<u32, Error> {
    let info = virtio::disk_info().ok_or(Error::Disk(virtio::Error::NoDevice))?;
    let usable = info.sectors.saturating_sub(RESERVED_TAIL_SECTORS) / SECTORS_PER_BLOCK;
    Ok(usable.min(BLOCK as u64 * 8) as u32)
}

fn now() -> u64 {
    crate::rtc::now().unix()
}

pub struct MountInfo {
    pub formatted: bool,
    pub files: usize,
    pub free_kib: u64,
}

/// Mount the file system on the virtio disk, formatting a blank disk.
pub fn mount() -> Result<MountInfo, Error> {
    let (fs, formatted) = match Fs::load()? {
        Some(fs) => (fs, false),
        None => {
            let mut fs = Fs::format()?;
            fs.write("welcome.txt", WELCOME.as_bytes(), now())?;
            (fs, true)
        }
    };
    let info = MountInfo { formatted, files: fs.dir.iter().flatten().count(), free_kib: fs.free_blocks() as u64 * 4 };
    *FS.lock() = Some(fs);
    Ok(info)
}

const WELCOME: &str = "Welcome to AevFS, the Aevora Kernel's file system.\n\
This file lives on the virtio disk and survives reboots.\n\
Try: ls, cat welcome.txt, write note.txt hello, rm note.txt\n";

fn with<T>(f: impl FnOnce(&mut Fs) -> Result<T, Error>) -> Result<T, Error> {
    f(FS.lock().as_mut().ok_or(Error::NotMounted)?)
}

#[derive(Clone)]
pub struct FileInfo {
    pub name: String,
    pub size: u32,
    pub modified: u64,
}

pub fn list() -> Result<Vec<FileInfo>, Error> {
    with(|fs| {
        let mut v: Vec<FileInfo> = fs
            .dir
            .iter()
            .flatten()
            .filter(|e| !is_private(&e.name))
            .map(|e| FileInfo { name: e.name.clone(), size: e.size, modified: e.modified })
            .collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(v)
    })
}

pub fn read(name: &str) -> Result<Vec<u8>, Error> {
    with(|fs| fs.read(name))
}

pub fn write(name: &str, data: &[u8]) -> Result<(), Error> {
    write_from_sync(name, data)?;
    note_change(name, false);
    Ok(())
}

pub fn delete(name: &str) -> Result<(), Error> {
    delete_from_sync(name)?;
    note_change(name, true);
    Ok(())
}

/// A write that came from the cloud: not logged, so it isn't sent back.
pub fn write_from_sync(name: &str, data: &[u8]) -> Result<(), Error> {
    let t = now();
    with(|fs| fs.write(name, data, t))
}

pub fn delete_from_sync(name: &str) -> Result<(), Error> {
    with(|fs| fs.delete(name))
}

/// A local change, for live sync.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub name: String,
    pub deleted: bool,
}

/// Recent local changes, newest last, one per file.
static CHANGES: Mutex<Vec<Change>> = Mutex::new(Vec::new());

fn note_change(name: &str, deleted: bool) {
    if is_private(name) {
        return;
    }
    let mut c = CHANGES.lock();
    c.retain(|x| x.name != name);
    if c.len() >= 256 {
        c.remove(0);
    }
    c.push(Change { name: name.into(), deleted });
}

/// Take the changes made since the last call.
pub fn take_changes() -> Vec<Change> {
    core::mem::take(&mut *CHANGES.lock())
}

/// (free KiB, total KiB of file data)
pub fn usage() -> Result<(u64, u64), Error> {
    with(|fs| Ok((fs.free_blocks() as u64 * 4, (fs.blocks - DATA_START) as u64 * 4)))
}

/// Forget the in-memory state and read everything back from the disk.
pub fn remount() -> Result<(), Error> {
    let fs = Fs::load()?.ok_or(Error::NotMounted)?;
    *FS.lock() = Some(fs);
    Ok(())
}
