//! AevFS: a small file system on the virtio disk, with folders.
//!
//! Layout, in 4 KiB blocks (8 sectors each), version 2:
//!
//! ```text
//! 0       superblock  "AEVORAFS", version, block count
//! 1       allocation bitmap (one bit per block)
//! 2..17   directory: 256 entries of 256 bytes
//! 18..    file data
//! ```
//!
//! An entry holds a whole path ("notes/todo.txt", ≤ 160 bytes), like the
//! flat map of paths in Aevora Sync: folders exist because files are in them,
//! or because `mkdir` made an entry for an empty one. Files have up to 16
//! direct blocks (64 KiB). Writes put the new data in fresh blocks first and
//! only then switch the directory entry, so an interrupted write leaves the
//! old file intact. Version 1 disks (no folders) are upgraded when mounted.
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use spin::Mutex;

use crate::virtio;

pub const BLOCK: usize = 4096;
const SECTORS_PER_BLOCK: u64 = (BLOCK / virtio::SECTOR) as u64;
const MAGIC: &[u8; 8] = b"AEVORAFS";
const VERSION: u32 = 2;
const BITMAP_BLOCK: u32 = 1;
const DIR_START: u32 = 2;
const DIR_BLOCKS: u32 = 16;
const DATA_START: u32 = DIR_START + DIR_BLOCKS;
const ENTRY: usize = 256;
pub const MAX_FILES: usize = DIR_BLOCKS as usize * BLOCK / ENTRY;
const DIRECT: usize = 16;
pub const MAX_FILE: usize = DIRECT * BLOCK;
pub const MAX_PATH: usize = 160;
pub const MAX_SEGMENT: usize = 64;
/// Sectors at the end of the disk the file system never touches (raw driver tests use them).
pub const RESERVED_TAIL_SECTORS: u64 = 8;

const FLAG_USED: u8 = 1;
const FLAG_DIR: u8 = 2;

// Version 1 (0.7–1.0): flat names, 128 entries of 128 bytes in blocks 2..5.
const V1_DIR_BLOCKS: u32 = 4;
const V1_ENTRY: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    NotMounted,
    BadName,
    NotFound,
    TooBig,
    DiskFull,
    DirectoryFull,
    DiskTooSmall,
    NotADirectory,
    IsADirectory,
    NotEmpty,
    Disk(virtio::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::NotMounted => write!(f, "no file system (no disk?)"),
            Error::BadName => write!(f, "not a valid path (folders/name, at most {MAX_PATH} bytes; no '..')"),
            Error::NotFound => write!(f, "no such file or folder"),
            Error::TooBig => write!(f, "files are at most {} KiB", MAX_FILE / 1024),
            Error::DiskFull => write!(f, "the disk is full"),
            Error::DirectoryFull => write!(f, "at most {MAX_FILES} files and folders"),
            Error::DiskTooSmall => write!(f, "the disk is too small for a file system"),
            Error::NotADirectory => write!(f, "part of that path is a file, not a folder"),
            Error::IsADirectory => write!(f, "that's a folder"),
            Error::NotEmpty => write!(f, "the folder isn't empty"),
            Error::Disk(e) => write!(f, "disk: {e}"),
        }
    }
}

#[derive(Clone, Default)]
struct Entry {
    /// The whole path, e.g. "notes/todo.txt" (no leading '/').
    name: String,
    dir: bool,
    size: u32,
    modified: u64,
    blocks: [u32; DIRECT],
}

impl Entry {
    fn encode(&self, out: &mut [u8]) {
        out.fill(0);
        out[0] = FLAG_USED | if self.dir { FLAG_DIR } else { 0 };
        out[1] = self.name.len() as u8;
        out[2..2 + self.name.len()].copy_from_slice(self.name.as_bytes());
        out[164..168].copy_from_slice(&self.size.to_le_bytes());
        out[168..176].copy_from_slice(&self.modified.to_le_bytes());
        for (i, b) in self.blocks.iter().enumerate() {
            out[176 + 4 * i..180 + 4 * i].copy_from_slice(&b.to_le_bytes());
        }
    }

    fn decode(raw: &[u8], total_blocks: u32) -> Option<Entry> {
        if raw[0] & FLAG_USED == 0 {
            return None;
        }
        let len = raw[1] as usize;
        let name = core::str::from_utf8(raw.get(2..2 + len)?).ok()?;
        if clean_path(name).as_deref() != Some(name) {
            return None;
        }
        let u32_at = |o: usize| u32::from_le_bytes(raw[o..o + 4].try_into().unwrap());
        let dir = raw[0] & FLAG_DIR != 0;
        let size = if dir { 0 } else { u32_at(164) };
        let mut blocks = [0; DIRECT];
        for (i, b) in blocks.iter_mut().enumerate() {
            *b = u32_at(176 + 4 * i);
        }
        let used = (size as usize).div_ceil(BLOCK);
        // A damaged entry must never point outside the data area.
        if size as usize > MAX_FILE || blocks[..used].iter().any(|&b| b < DATA_START || b >= total_blocks) {
            return None;
        }
        Some(Entry { name: name.into(), dir, size, modified: u64::from_le_bytes(raw[168..176].try_into().unwrap()), blocks })
    }

    fn used_blocks(&self) -> &[u32] {
        &self.blocks[..(self.size as usize).div_ceil(BLOCK)]
    }
}

/// A clean path ("a/b.txt"), or None if it can't be one: no empty, "." or
/// ".." parts, no control characters, no leading/trailing spaces in a part.
/// Leading and trailing slashes are dropped.
pub fn clean_path(path: &str) -> Option<String> {
    let p = path.trim_matches('/');
    if p.is_empty() || p.len() > MAX_PATH {
        return None;
    }
    for seg in p.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." || seg.len() > MAX_SEGMENT || seg.trim() != seg {
            return None;
        }
        if seg.chars().any(|c| c.is_control() || c == '\\') {
            return None;
        }
    }
    Some(p.into())
}

/// Paths with a part starting with '.' (like ".cloud") are the kernel's own:
/// the file service never lists, reads or changes them.
pub fn is_private(path: &str) -> bool {
    path.split('/').any(|s| s.starts_with('.'))
}

/// A path the file system accepts.
pub fn valid_name(path: &str) -> bool {
    clean_path(path).as_deref() == Some(path)
}

struct Fs {
    blocks: u32,
    bitmap: Vec<u8>,
    dir: Vec<Option<Entry>>,
}

static FS: Mutex<Option<Fs>> = Mutex::new(None);

fn read_block(n: u32) -> Result<Vec<u8>, Error> {
    let mut b = vec![0; BLOCK];
    crate::block::read_sectors(n as u64 * SECTORS_PER_BLOCK, &mut b).map_err(Error::Disk)?;
    Ok(b)
}

fn write_block(n: u32, data: &[u8]) -> Result<(), Error> {
    debug_assert_eq!(data.len(), BLOCK);
    crate::block::write_sectors(n as u64 * SECTORS_PER_BLOCK, data).map_err(Error::Disk)
}

/// What's on the disk.
enum Found {
    Current(Fs),
    /// A version 1 disk, with its files read into memory.
    Version1(Vec<(String, u64, Vec<u8>)>),
    Blank,
}

/// Read the files of a version 1 disk.
fn read_v1(blocks: u32) -> Result<Vec<(String, u64, Vec<u8>)>, Error> {
    let mut files = Vec::new();
    for b in 0..V1_DIR_BLOCKS {
        let raw = read_block(DIR_START + b)?;
        for e in raw.chunks(V1_ENTRY) {
            let len = e[0] as usize;
            let Some(name) = (1..=47).contains(&len).then(|| core::str::from_utf8(&e[1..1 + len]).ok()).flatten() else { continue };
            let size = u32::from_le_bytes(e[48..52].try_into().unwrap()) as usize;
            let modified = u64::from_le_bytes(e[52..60].try_into().unwrap());
            if size > MAX_FILE || !valid_name(name) {
                continue;
            }
            let mut data = Vec::with_capacity(size);
            for i in 0..size.div_ceil(BLOCK) {
                let block = u32::from_le_bytes(e[60 + 4 * i..64 + 4 * i].try_into().unwrap());
                if block < 2 + V1_DIR_BLOCKS || block >= blocks {
                    break;
                }
                data.extend_from_slice(&read_block(block)?);
            }
            data.truncate(size);
            files.push((name.into(), modified, data));
        }
    }
    Ok(files)
}

impl Fs {
    fn load() -> Result<Found, Error> {
        let sb = read_block(0)?;
        if &sb[0..8] != MAGIC {
            return Ok(Found::Blank);
        }
        let version = u32::from_le_bytes(sb[8..12].try_into().unwrap());
        let blocks = u32::from_le_bytes(sb[12..16].try_into().unwrap());
        let max = disk_blocks()?;
        if blocks > max {
            return Ok(Found::Blank);
        }
        if version == 1 {
            return Ok(Found::Version1(read_v1(blocks)?));
        }
        if version != VERSION || blocks <= DATA_START {
            return Ok(Found::Blank);
        }
        let bitmap = read_block(BITMAP_BLOCK)?;
        let mut dir = Vec::with_capacity(MAX_FILES);
        for b in 0..DIR_BLOCKS {
            let raw = read_block(DIR_START + b)?;
            dir.extend(raw.chunks(ENTRY).map(|e| Entry::decode(e, blocks)));
        }
        Ok(Found::Current(Fs { blocks, bitmap, dir }))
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

    fn entry(&self, name: &str) -> Option<&Entry> {
        self.find(name).and_then(|i| self.dir[i].as_ref())
    }

    /// Is `path` a folder (made with mkdir, or holding something)?
    fn is_dir(&self, path: &str) -> bool {
        let prefix = alloc::format!("{path}/");
        self.dir.iter().flatten().any(|e| (e.dir && e.name == path) || e.name.starts_with(&prefix))
    }

    /// No part of `path`'s parents may be a file.
    fn check_parents(&self, path: &str) -> Result<(), Error> {
        let mut at = 0;
        while let Some(i) = path[at..].find('/') {
            let parent = &path[..at + i];
            if self.entry(parent).is_some_and(|e| !e.dir) {
                return Err(Error::NotADirectory);
            }
            at += i + 1;
        }
        Ok(())
    }

    fn write(&mut self, name: &str, data: &[u8], now: u64) -> Result<(), Error> {
        if !valid_name(name) {
            return Err(Error::BadName);
        }
        if data.len() > MAX_FILE {
            return Err(Error::TooBig);
        }
        if self.is_dir(name) {
            return Err(Error::IsADirectory);
        }
        self.check_parents(name)?;
        let slot = match self.find(name) {
            Some(i) => i,
            None => self.dir.iter().position(Option::is_none).ok_or(Error::DirectoryFull)?,
        };
        let need = data.len().div_ceil(BLOCK);
        let fresh: Vec<u32> = (DATA_START..self.blocks).filter(|&b| !self.is_used(b)).take(need).collect();
        if fresh.len() < need {
            return Err(Error::DiskFull);
        }
        let mut entry = Entry { name: name.into(), dir: false, size: data.len() as u32, modified: now, blocks: [0; DIRECT] };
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

    fn mkdir(&mut self, path: &str, now: u64) -> Result<(), Error> {
        if !valid_name(path) {
            return Err(Error::BadName);
        }
        if self.entry(path).is_some_and(|e| !e.dir) {
            return Err(Error::NotADirectory);
        }
        self.check_parents(path)?;
        if self.find(path).is_some() {
            return Ok(());
        }
        let slot = self.dir.iter().position(Option::is_none).ok_or(Error::DirectoryFull)?;
        self.dir[slot] = Some(Entry { name: path.into(), dir: true, modified: now, ..Entry::default() });
        self.save()
    }

    fn read(&self, name: &str) -> Result<Vec<u8>, Error> {
        let Some(e) = self.entry(name).filter(|e| !e.dir) else {
            return Err(if self.is_dir(name) { Error::IsADirectory } else { Error::NotFound });
        };
        let mut out = Vec::with_capacity(e.size as usize);
        for &b in e.used_blocks() {
            out.extend_from_slice(&read_block(b)?);
        }
        out.truncate(e.size as usize);
        Ok(out)
    }

    fn delete(&mut self, name: &str) -> Result<(), Error> {
        let prefix = alloc::format!("{name}/");
        if self.dir.iter().flatten().any(|e| e.name.starts_with(&prefix)) {
            return Err(Error::NotEmpty);
        }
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
    let info = crate::block::info().ok_or(Error::Disk(virtio::Error::NoDevice))?;
    let usable = info.sectors.saturating_sub(RESERVED_TAIL_SECTORS) / SECTORS_PER_BLOCK;
    Ok(usable.min(BLOCK as u64 * 8) as u32)
}

fn now() -> u64 {
    crate::rtc::now().unix()
}

pub struct MountInfo {
    pub formatted: bool,
    /// Files carried over from a version 1 disk, if it was one.
    pub upgraded: Option<usize>,
    pub files: usize,
    pub free_kib: u64,
}

/// Mount the file system on the virtio disk: format a blank disk, upgrade a
/// version 1 disk (its files are kept).
pub fn mount() -> Result<MountInfo, Error> {
    let (fs, formatted, upgraded) = match Fs::load()? {
        Found::Current(fs) => (fs, false, None),
        Found::Version1(files) => {
            let mut fs = Fs::format()?;
            let n = files.len();
            for (name, modified, data) in files {
                fs.write(&name, &data, modified)?;
            }
            (fs, false, Some(n))
        }
        Found::Blank => {
            let mut fs = Fs::format()?;
            fs.write("welcome.txt", WELCOME.as_bytes(), now())?;
            (fs, true, None)
        }
    };
    let info = MountInfo { formatted, upgraded, files: fs.dir.iter().flatten().filter(|e| !e.dir).count(), free_kib: fs.free_blocks() as u64 * 4 };
    *FS.lock() = Some(fs);
    Ok(info)
}

/// For the self-tests: write a version 1 disk with these files (as 0.7–1.0 did).
pub fn write_v1_for_test(files: &[(&str, &[u8])]) -> Result<(), Error> {
    *FS.lock() = None;
    let blocks = disk_blocks()?;
    let mut bitmap = vec![0u8; BLOCK];
    let mut dir = vec![0u8; V1_DIR_BLOCKS as usize * BLOCK];
    let mut next = 2 + V1_DIR_BLOCKS;
    for (i, (name, data)) in files.iter().enumerate() {
        let e = &mut dir[i * V1_ENTRY..(i + 1) * V1_ENTRY];
        e[0] = name.len() as u8;
        e[1..1 + name.len()].copy_from_slice(name.as_bytes());
        e[48..52].copy_from_slice(&(data.len() as u32).to_le_bytes());
        e[52..60].copy_from_slice(&1_700_000_000u64.to_le_bytes());
        for (k, chunk) in data.chunks(BLOCK).enumerate() {
            let mut block = vec![0u8; BLOCK];
            block[..chunk.len()].copy_from_slice(chunk);
            write_block(next, &block)?;
            e[60 + 4 * k..64 + 4 * k].copy_from_slice(&next.to_le_bytes());
            bitmap[next as usize / 8] |= 1 << (next % 8);
            next += 1;
        }
    }
    write_block(BITMAP_BLOCK, &bitmap)?;
    for b in 0..V1_DIR_BLOCKS as usize {
        write_block(DIR_START + b as u32, &dir[b * BLOCK..(b + 1) * BLOCK])?;
    }
    let mut sb = vec![0; BLOCK];
    sb[0..8].copy_from_slice(MAGIC);
    sb[8..12].copy_from_slice(&1u32.to_le_bytes());
    sb[12..16].copy_from_slice(&blocks.to_le_bytes());
    write_block(0, &sb)
}

const WELCOME: &str = "Welcome to AevFS, the Aevora Kernel's file system.\n\
This file lives on the virtio disk and survives reboots.\n\
Try: ls, cat welcome.txt, mkdir notes, write notes/todo.txt hello, cd notes\n";

fn with<T>(f: impl FnOnce(&mut Fs) -> Result<T, Error>) -> Result<T, Error> {
    f(FS.lock().as_mut().ok_or(Error::NotMounted)?)
}

#[derive(Clone)]
pub struct FileInfo {
    pub name: String,
    pub size: u32,
    pub modified: u64,
}

/// Every file (not folders), with its whole path.
pub fn list() -> Result<Vec<FileInfo>, Error> {
    with(|fs| {
        let mut v: Vec<FileInfo> = fs
            .dir
            .iter()
            .flatten()
            .filter(|e| !e.dir && !is_private(&e.name))
            .map(|e| FileInfo { name: e.name.clone(), size: e.size, modified: e.modified })
            .collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(v)
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u32,
    pub modified: u64,
}

/// What's directly inside a folder ("" is the top). Folders first.
pub fn list_dir(dir: &str) -> Result<Vec<DirEntry>, Error> {
    with(|fs| {
        let prefix = if dir.is_empty() { String::new() } else { alloc::format!("{dir}/") };
        if !dir.is_empty() && !fs.is_dir(dir) {
            return Err(if fs.entry(dir).is_some() { Error::NotADirectory } else { Error::NotFound });
        }
        let mut out: Vec<DirEntry> = Vec::new();
        for e in fs.dir.iter().flatten() {
            let Some(rest) = e.name.strip_prefix(prefix.as_str()) else { continue };
            if rest.is_empty() || is_private(rest) {
                continue;
            }
            let (first, deeper) = match rest.split_once('/') {
                Some((f, _)) => (f, true),
                None => (rest, false),
            };
            let is_dir = deeper || e.dir;
            if let Some(existing) = out.iter_mut().find(|d| d.name == first) {
                existing.is_dir |= is_dir;
                continue;
            }
            out.push(DirEntry { name: first.into(), is_dir, size: if is_dir { 0 } else { e.size }, modified: e.modified });
        }
        out.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
        Ok(out)
    })
}

pub fn mkdir(path: &str) -> Result<(), Error> {
    let t = now();
    with(|fs| fs.mkdir(path, t))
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
    let Found::Current(fs) = Fs::load()? else { return Err(Error::NotMounted) };
    *FS.lock() = Some(fs);
    Ok(())
}
