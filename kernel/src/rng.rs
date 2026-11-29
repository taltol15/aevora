//! Random bytes: the virtio entropy device if there is one, otherwise the
//! CPU's RDRAND (VMware, Hyper-V and real machines have no virtio-rng), and
//! as a last resort a generator seeded from CPU timing jitter (for CPUs, or
//! hypervisor settings, without RDRAND). The last one is weaker, and the
//! boot log says when it's in use.
use core::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};
use spin::Mutex;

use crate::virtio;

static POOL: Mutex<[u8; 32]> = Mutex::new([0; 32]);
static COUNTER: AtomicU64 = AtomicU64::new(0);
static SEEDED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn rdtsc() -> u64 {
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// Seed the fallback from the jitter in thousands of tiny timed loops.
fn seed_from_jitter() {
    let mut h = Sha256::new();
    let mut x: u64 = 0;
    for i in 0..4096u64 {
        let t0 = rdtsc();
        for _ in 0..((t0 ^ i) & 63) {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(t0);
        }
        h.update((rdtsc() - t0).to_le_bytes());
        h.update(x.to_le_bytes());
    }
    h.update(crate::arch::ticks().to_le_bytes());
    *POOL.lock() = h.finalize().into();
    SEEDED.store(true, Ordering::Relaxed);
}

fn jitter_fill(buf: &mut [u8]) {
    if !SEEDED.load(Ordering::Relaxed) {
        seed_from_jitter();
    }
    for chunk in buf.chunks_mut(32) {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut pool = POOL.lock();
        let mut h = Sha256::new();
        h.update(*pool);
        h.update(n.to_le_bytes());
        h.update(rdtsc().to_le_bytes());
        let out: [u8; 32] = h.finalize().into();
        // Move the pool forward so earlier output can't be recomputed.
        *pool = Sha256::digest(out).into();
        chunk.copy_from_slice(&out[..chunk.len()]);
    }
}

pub fn rdrand() -> Option<u64> {
    // CPUID.1:ECX bit 30 says RDRAND exists.
    if core::arch::x86_64::__cpuid(1).ecx & (1 << 30) == 0 {
        return None;
    }
    for _ in 0..10 {
        let (v, ok): (u64, u8);
        unsafe { core::arch::asm!("rdrand {}", "setc {}", out(reg) v, out(reg_byte) ok, options(nomem, nostack)) };
        if ok == 1 {
            return Some(v);
        }
    }
    None
}

/// Where random bytes come from, for `about`/`net` and the docs.
pub fn source() -> &'static str {
    if virtio::has_rng() {
        "virtio-rng"
    } else if rdrand().is_some() {
        "RDRAND"
    } else {
        "CPU timing jitter (weaker: no RDRAND on this CPU)"
    }
}

/// Fill `buf` with random bytes.
pub fn fill(buf: &mut [u8]) -> Result<(), virtio::Error> {
    if buf.chunks_mut(4096).all(|c| virtio::random(c).is_ok()) {
        return Ok(());
    }
    if rdrand().is_some() {
        for chunk in buf.chunks_mut(8) {
            let v = rdrand().ok_or(virtio::Error::NoDevice)?.to_le_bytes();
            chunk.copy_from_slice(&v[..chunk.len()]);
        }
        return Ok(());
    }
    jitter_fill(buf);
    Ok(())
}
