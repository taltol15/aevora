//! Just enough ACPI to power the machine off (S5): find the FADT for the
//! power-management control registers, and the \_S5 package in the DSDT
//! for the sleep-type values. Works on VMware, Hyper-V, QEMU and real PCs.
use core::sync::atomic::{AtomicU64, Ordering};

use x86_64::instructions::port::Port;

use crate::paging;

static PM1A: AtomicU64 = AtomicU64::new(0);
static PM1B: AtomicU64 = AtomicU64::new(0);
/// SLP_TYPa | SLP_TYPb << 8 | found << 16
static S5: AtomicU64 = AtomicU64::new(0);
static SMI: AtomicU64 = AtomicU64::new(0);

/// A table's bytes (its length comes from its header).
fn table(phys: u64) -> Option<&'static [u8]> {
    let head = paging::map_mmio(phys, 36)?;
    let len = u32::from_le_bytes(unsafe { core::slice::from_raw_parts(head.add(4), 4) }.try_into().ok()?) as u64;
    if !(36..=1 << 20).contains(&len) {
        return None;
    }
    let p = paging::map_mmio(phys, len)?;
    Some(unsafe { core::slice::from_raw_parts(p, len as usize) })
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(o..o + 8)?.try_into().ok()?))
}

/// The value of an AML integer at `p` (BytePrefix/WordPrefix/Zero/One).
fn aml_int(b: &[u8], p: usize) -> Option<(u8, usize)> {
    match *b.get(p)? {
        0x0A => Some((*b.get(p + 1)?, p + 2)),
        0x0B => Some((*b.get(p + 1)?, p + 3)),
        0x00 => Some((0, p + 1)),
        0x01 => Some((1, p + 1)),
        v if v < 0x0A => Some((v, p + 1)),
        _ => None,
    }
}

/// Find \_S5 in the DSDT: Name(_S5_, Package(){ SLP_TYPa, SLP_TYPb, … }).
fn find_s5(dsdt: &[u8]) -> Option<(u8, u8)> {
    let at = dsdt.windows(4).position(|w| w == b"_S5_")?;
    let mut p = at + 4;
    if *dsdt.get(p)? != 0x12 {
        return None; // not a package
    }
    p += 1;
    let extra = (*dsdt.get(p)? >> 6) as usize; // PkgLength: 1 + extra bytes
    p += 1 + extra + 1; // skip PkgLength and NumElements
    let (a, p) = aml_int(dsdt, p)?;
    let (b, _) = aml_int(dsdt, p)?;
    Some((a, b))
}

/// Read the tables. `rsdp` is the physical address the bootloader gave.
pub fn init(rsdp: u64) -> bool {
    let Some(r) = paging::map_mmio(rsdp, 36).map(|p| unsafe { core::slice::from_raw_parts(p, 36) }) else { return false };
    if &r[..8] != b"RSD PTR " {
        return false;
    }
    let (root, wide) = match (r[15], u64_at(r, 24)) {
        (rev, Some(x)) if rev >= 2 && x != 0 => (x, true),
        _ => (u32_at(r, 16).unwrap_or(0) as u64, false),
    };
    let Some(root) = table(root) else { return false };
    let step = if wide { 8 } else { 4 };
    let fadt = (36..root.len()).step_by(step).filter_map(|o| if wide { u64_at(root, o) } else { u32_at(root, o).map(u64::from) }).filter_map(table).find(|t| &t[..4] == b"FACP");
    let Some(fadt) = fadt else { return false };
    PM1A.store(u32_at(fadt, 64).unwrap_or(0) as u64, Ordering::Relaxed);
    PM1B.store(u32_at(fadt, 68).unwrap_or(0) as u64, Ordering::Relaxed);
    SMI.store(u32_at(fadt, 48).unwrap_or(0) as u64 | (*fadt.get(52).unwrap_or(&0) as u64) << 32, Ordering::Relaxed);
    let dsdt_addr = match u64_at(fadt, 140) {
        Some(x) if x != 0 && fadt.len() >= 148 => x,
        _ => u32_at(fadt, 40).unwrap_or(0) as u64,
    };
    if let Some((a, b)) = table(dsdt_addr).and_then(find_s5) {
        S5.store(a as u64 | (b as u64) << 8 | 1 << 16, Ordering::Relaxed);
    }
    can_power_off()
}

pub fn can_power_off() -> bool {
    S5.load(Ordering::Relaxed) & (1 << 16) != 0 && PM1A.load(Ordering::Relaxed) != 0
}

/// Turn the machine off. Returns only if that didn't work.
pub fn power_off() {
    if !can_power_off() {
        return;
    }
    let s5 = S5.load(Ordering::Relaxed);
    let (pm1a, pm1b) = (PM1A.load(Ordering::Relaxed) as u16, PM1B.load(Ordering::Relaxed) as u16);
    unsafe {
        // ACPI mode on (SCI_EN), if the firmware left it off.
        let smi = SMI.load(Ordering::Relaxed);
        if Port::<u16>::new(pm1a).read() & 1 == 0 && smi as u32 != 0 && smi >> 32 != 0 {
            Port::<u8>::new(smi as u16).write((smi >> 32) as u8);
            for _ in 0..1_000_000 {
                if Port::<u16>::new(pm1a).read() & 1 != 0 {
                    break;
                }
                core::hint::spin_loop();
            }
        }
        x86_64::instructions::interrupts::disable();
        Port::<u16>::new(pm1a).write(((s5 & 0xFF) as u16) << 10 | 1 << 13);
        if pm1b != 0 {
            Port::<u16>::new(pm1b).write((((s5 >> 8) & 0xFF) as u16) << 10 | 1 << 13);
        }
    }
    for _ in 0..10_000_000 {
        core::hint::spin_loop();
    }
}
