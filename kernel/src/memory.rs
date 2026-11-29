//! Physical memory and the kernel heap.
//!
//! Limine maps all physical memory at a fixed offset (the HHDM), so the kernel
//! can reach any physical frame without building page tables of its own yet.
//!
//! - The heap (for Vec, Box, BTreeMap…) is carved from the largest usable
//!   region of RAM.
//! - The remaining usable RAM is handed out as 4 KiB frames by a free-list
//!   allocator: freed frames are reused first.
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use limine::memory_map::{Entry, EntryType};
use linked_list_allocator::LockedHeap;
use spin::Mutex;

pub const PAGE_SIZE: u64 = 4096;
/// Room for the compositor's buffers (a few MiB each) and TLS.
pub const HEAP_SIZE: u64 = 64 * 1024 * 1024;

#[global_allocator]
static HEAP: LockedHeap = LockedHeap::empty();

static HHDM_OFFSET: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug)]
struct Region {
    next: u64,
    end: u64,
}

pub struct FrameAllocator {
    regions: Vec<Region>,
    free: Vec<u64>,
    total: u64,
    allocated: u64,
}

pub static FRAMES: Mutex<Option<FrameAllocator>> = Mutex::new(None);

/// A physical frame, and where it is visible in the kernel's address space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub phys: u64,
}

impl Frame {
    pub fn as_mut_ptr(&self) -> *mut u8 {
        (self.phys + HHDM_OFFSET.load(Ordering::Relaxed)) as *mut u8
    }
}

impl FrameAllocator {
    pub fn allocate(&mut self) -> Option<Frame> {
        let phys = match self.free.pop() {
            Some(p) => p,
            None => {
                let region = self.regions.iter_mut().find(|r| r.next + PAGE_SIZE <= r.end)?;
                let p = region.next;
                region.next += PAGE_SIZE;
                p
            }
        };
        self.allocated += 1;
        // Hand out clean frames.
        let frame = Frame { phys };
        unsafe { core::ptr::write_bytes(frame.as_mut_ptr(), 0, PAGE_SIZE as usize) };
        Some(frame)
    }

    /// `n` physically contiguous, zeroed frames (for device queues). Never freed.
    pub fn allocate_contiguous(&mut self, n: u64) -> Option<Frame> {
        let region = self.regions.iter_mut().find(|r| r.next + n * PAGE_SIZE <= r.end)?;
        let phys = region.next;
        region.next += n * PAGE_SIZE;
        self.allocated += n;
        let frame = Frame { phys };
        unsafe { core::ptr::write_bytes(frame.as_mut_ptr(), 0, (n * PAGE_SIZE) as usize) };
        Some(frame)
    }

    pub fn free(&mut self, frame: Frame) {
        debug_assert_eq!(frame.phys % PAGE_SIZE, 0);
        self.allocated -= 1;
        self.free.push(frame.phys);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct MemoryStats {
    pub usable_bytes: u64,
    pub frames_total: u64,
    pub frames_allocated: u64,
    pub heap_size: u64,
    pub heap_used: u64,
}

pub fn stats() -> MemoryStats {
    let (frames_total, frames_allocated) = FRAMES.lock().as_ref().map_or((0, 0), |f| (f.total, f.allocated));
    let heap = HEAP.lock();
    MemoryStats {
        usable_bytes: frames_total * PAGE_SIZE + heap.size() as u64,
        frames_total,
        frames_allocated,
        heap_size: heap.size() as u64,
        heap_used: heap.used() as u64,
    }
}

/// Set up the heap and the frame allocator from the bootloader's memory map.
pub fn init(hhdm_offset: u64, entries: &[&Entry]) {
    HHDM_OFFSET.store(hhdm_offset, Ordering::Relaxed);
    let align_up = |x: u64| (x + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
    let align_down = |x: u64| x & !(PAGE_SIZE - 1);

    let usable = || {
        entries
            .iter()
            .filter(|e| e.entry_type == EntryType::USABLE)
            .map(|e| (align_up(e.base), align_down(e.base + e.length)))
            .filter(|(s, e)| e > s)
    };

    // 1. Heap from the largest region (no allocation possible before this).
    let (heap_start, heap_region_end) = usable().max_by_key(|(s, e)| e - s).expect("no usable memory");
    assert!(heap_region_end - heap_start >= HEAP_SIZE, "not enough RAM for the kernel heap");
    unsafe { HEAP.lock().init((heap_start + hhdm_offset) as *mut u8, HEAP_SIZE as usize) };

    // 2. Every other usable byte becomes frames.
    let mut regions = Vec::new();
    let mut total = 0;
    for (start, end) in usable() {
        let start = if start == heap_start { heap_start + HEAP_SIZE } else { start };
        if end > start {
            total += (end - start) / PAGE_SIZE;
            regions.push(Region { next: start, end });
        }
    }
    *FRAMES.lock() = Some(FrameAllocator { regions, free: Vec::new(), total, allocated: 0 });
}

pub fn allocate_frame() -> Option<Frame> {
    FRAMES.lock().as_mut()?.allocate()
}

pub fn hhdm_offset() -> u64 {
    HHDM_OFFSET.load(Ordering::Relaxed)
}

pub fn allocate_contiguous(n: u64) -> Option<Frame> {
    FRAMES.lock().as_mut()?.allocate_contiguous(n)
}

pub fn free_frame(frame: Frame) {
    if let Some(f) = FRAMES.lock().as_mut() {
        f.free(frame);
    }
}
