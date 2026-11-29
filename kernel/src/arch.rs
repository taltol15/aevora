//! CPU setup and interrupts for x86_64.
//!
//! - GDT with a TSS, so a double fault runs on its own known-good stack.
//! - A hand-built IDT whose entries point at small assembly stubs. Every stub
//!   saves the registers into a [`TrapFrame`] and calls [`isr_dispatch`].
//!   (This avoids the nightly-only `x86-interrupt` ABI: the kernel builds on
//!   stable Rust.)
//! - The legacy PICs remapped to vectors 32–47, and the PIT at 100 Hz.
//! - Ring 3: user code and data segments, a TSS stack for traps from user
//!   mode, `int 0x80` for system calls and `int 0x81` for the kernel to hand
//!   the CPU to a user process (see [`crate::sched`]).
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use pic8259::ChainedPics;
use spin::{Lazy, Mutex};
use x86_64::instructions::port::Port;
use x86_64::instructions::segmentation::{Segment, CS, DS, ES, SS};
use x86_64::instructions::tables::load_tss;
use x86_64::structures::gdt::{Descriptor, GlobalDescriptorTable, SegmentSelector};
use x86_64::structures::tss::TaskStateSegment;
use x86_64::VirtAddr;

pub const TIMER_HZ: u64 = 100;
pub const VECTOR_TIMER: u64 = 32;
pub const VECTOR_KEYBOARD: u64 = 33;
pub const VECTOR_MOUSE: u64 = 44;
/// The local APIC's spurious interrupt: ignored, no EOI.
pub const VECTOR_SPURIOUS: u64 = 0xFF;

// ── GDT + TSS ────────────────────────────────────────────────────────────

const DOUBLE_FAULT_IST: u16 = 0;
pub const VECTOR_SYSCALL: u64 = 0x80;
pub const VECTOR_KERNEL_YIELD: u64 = 0x81;

static TSS: Lazy<TaskStateSegment> = Lazy::new(|| {
    static mut DOUBLE_FAULT_STACK: [u8; 32 * 1024] = [0; 32 * 1024];
    // Every trap from ring 3 lands here. One stack is enough: interrupts stay
    // off while on it, and the scheduler copies the saved registers out.
    static mut USER_TRAP_STACK: [u8; 32 * 1024] = [0; 32 * 1024];
    let mut tss = TaskStateSegment::new();
    let df = VirtAddr::from_ptr(core::ptr::addr_of!(DOUBLE_FAULT_STACK));
    tss.interrupt_stack_table[DOUBLE_FAULT_IST as usize] = df + 32 * 1024u64;
    let user = VirtAddr::from_ptr(core::ptr::addr_of!(USER_TRAP_STACK));
    tss.privilege_stack_table[0] = user + 32 * 1024u64;
    tss
});

struct Gdt {
    table: GlobalDescriptorTable,
    code: SegmentSelector,
    data: SegmentSelector,
    user_code: SegmentSelector,
    user_data: SegmentSelector,
    tss: SegmentSelector,
}

static GDT: Lazy<Gdt> = Lazy::new(|| {
    let mut table = GlobalDescriptorTable::new();
    let code = table.append(Descriptor::kernel_code_segment());
    let data = table.append(Descriptor::kernel_data_segment());
    let tss = table.append(Descriptor::tss_segment(&TSS));
    let user_data = table.append(Descriptor::user_data_segment());
    let user_code = table.append(Descriptor::user_code_segment());
    Gdt { table, code, data, user_code, user_data, tss }
});

/// Selectors (with RPL 3) for entering ring 3: (code, stack).
pub fn user_selectors() -> (u64, u64) {
    (GDT.user_code.0 as u64 | 3, GDT.user_data.0 as u64 | 3)
}

// ── Interrupt stubs (assembly) ───────────────────────────────────────────

/// Registers saved by the stubs, in memory order (lowest address first).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct TrapFrame {
    pub r15: u64, pub r14: u64, pub r13: u64, pub r12: u64,
    pub r11: u64, pub r10: u64, pub r9: u64, pub r8: u64,
    pub rbp: u64, pub rdi: u64, pub rsi: u64, pub rdx: u64,
    pub rcx: u64, pub rbx: u64, pub rax: u64,
    pub vector: u64,
    pub error_code: u64,
    // Pushed by the CPU:
    pub rip: u64, pub cs: u64, pub rflags: u64, pub rsp: u64, pub ss: u64,
}

macro_rules! stub_noerr {
    ($n:literal) => {
        concat!("isr_", $n, ":\n  push 0\n  push ", $n, "\n  jmp isr_common\n")
    };
}
macro_rules! stub_err {
    ($n:literal) => {
        concat!("isr_", $n, ":\n  push ", $n, "\n  jmp isr_common\n")
    };
}

global_asm!(
    ".section .text",
    "isr_common:",
    "  push rax", "  push rbx", "  push rcx", "  push rdx", "  push rsi", "  push rdi", "  push rbp",
    "  push r8", "  push r9", "  push r10", "  push r11", "  push r12", "  push r13", "  push r14", "  push r15",
    "  mov rdi, rsp",
    "  cld",
    "  call {dispatch}",
    "  pop r15", "  pop r14", "  pop r13", "  pop r12", "  pop r11", "  pop r10", "  pop r9", "  pop r8",
    "  pop rbp", "  pop rdi", "  pop rsi", "  pop rdx", "  pop rcx", "  pop rbx", "  pop rax",
    "  add rsp, 16",
    "  iretq",
    stub_noerr!(0), stub_noerr!(1), stub_noerr!(2), stub_noerr!(3), stub_noerr!(4), stub_noerr!(5),
    stub_noerr!(6), stub_noerr!(7), stub_err!(8), stub_noerr!(9), stub_err!(10), stub_err!(11),
    stub_err!(12), stub_err!(13), stub_err!(14), stub_noerr!(15), stub_noerr!(16), stub_err!(17),
    stub_noerr!(18), stub_noerr!(19), stub_noerr!(20), stub_err!(21), stub_noerr!(22), stub_noerr!(23),
    stub_noerr!(24), stub_noerr!(25), stub_noerr!(26), stub_noerr!(27), stub_noerr!(28), stub_err!(29),
    stub_err!(30), stub_noerr!(31), stub_noerr!(32), stub_noerr!(33), stub_noerr!(34), stub_noerr!(35),
    stub_noerr!(36), stub_noerr!(37), stub_noerr!(38), stub_noerr!(39), stub_noerr!(40), stub_noerr!(41),
    stub_noerr!(42), stub_noerr!(43), stub_noerr!(44), stub_noerr!(45), stub_noerr!(46), stub_noerr!(47),
    stub_noerr!(128), stub_noerr!(129), stub_noerr!(255),
    ".section .rodata",
    ".balign 8",
    ".global AEVORA_ISR_TABLE",
    "AEVORA_ISR_TABLE:",
    "  .quad isr_0, isr_1, isr_2, isr_3, isr_4, isr_5, isr_6, isr_7, isr_8, isr_9, isr_10, isr_11",
    "  .quad isr_12, isr_13, isr_14, isr_15, isr_16, isr_17, isr_18, isr_19, isr_20, isr_21, isr_22, isr_23",
    "  .quad isr_24, isr_25, isr_26, isr_27, isr_28, isr_29, isr_30, isr_31, isr_32, isr_33, isr_34, isr_35",
    "  .quad isr_36, isr_37, isr_38, isr_39, isr_40, isr_41, isr_42, isr_43, isr_44, isr_45, isr_46, isr_47",
    "  .quad isr_128, isr_129, isr_255",
    ".section .text",
    dispatch = sym isr_dispatch,
);

extern "C" {
    static AEVORA_ISR_TABLE: [u64; 51];
}

// ── IDT ──────────────────────────────────────────────────────────────────

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct Gate {
    offset_low: u16,
    selector: u16,
    ist: u8,
    type_attr: u8,
    offset_mid: u16,
    offset_high: u32,
    reserved: u32,
}

impl Gate {
    const MISSING: Gate = Gate { offset_low: 0, selector: 0, ist: 0, type_attr: 0, offset_mid: 0, offset_high: 0, reserved: 0 };

    /// A 64-bit interrupt gate (interrupts off on entry). `dpl` 3 lets ring 3 use `int`.
    fn interrupt(handler: u64, selector: u16, ist: u8, dpl: u8) -> Gate {
        Gate {
            offset_low: handler as u16,
            selector,
            ist,
            type_attr: 0x8E | (dpl << 5),
            offset_mid: (handler >> 16) as u16,
            offset_high: (handler >> 32) as u32,
            reserved: 0,
        }
    }
}

#[repr(C, align(16))]
struct Idt([Gate; 256]);

static IDT: Mutex<Idt> = Mutex::new(Idt([Gate::MISSING; 256]));

#[repr(C, packed)]
struct DescriptorTablePointer {
    limit: u16,
    base: u64,
}

// ── PIC, PIT, counters ───────────────────────────────────────────────────

static PICS: Mutex<ChainedPics> = Mutex::new(unsafe { ChainedPics::new(32, 40) });

static TICKS: AtomicU64 = AtomicU64::new(0);
static BREAKPOINTS: AtomicU64 = AtomicU64::new(0);
/// Bumped by every hardware interrupt; the executor uses it to know when to re-poll.
pub static EVENTS: AtomicU64 = AtomicU64::new(0);

/// Raw PS/2 scancodes from the keyboard interrupt, drained by the keyboard task.
pub struct ScancodeQueue {
    buf: [core::sync::atomic::AtomicU8; 128],
    head: AtomicUsize,
    tail: AtomicUsize,
}

impl ScancodeQueue {
    pub const fn new() -> Self {
        #[allow(clippy::declare_interior_mutable_const)]
        const Z: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
        Self { buf: [Z; 128], head: AtomicUsize::new(0), tail: AtomicUsize::new(0) }
    }
    /// Called only from the keyboard interrupt (single producer).
    fn push(&self, b: u8) {
        let t = self.tail.load(Ordering::Relaxed);
        let next = (t + 1) % self.buf.len();
        if next != self.head.load(Ordering::Acquire) {
            self.buf[t].store(b, Ordering::Relaxed);
            self.tail.store(next, Ordering::Release);
        }
    }
    /// Called only from the keyboard task (single consumer).
    pub fn pop(&self) -> Option<u8> {
        let h = self.head.load(Ordering::Relaxed);
        if h == self.tail.load(Ordering::Acquire) {
            return None;
        }
        let b = self.buf[h].load(Ordering::Relaxed);
        self.head.store((h + 1) % self.buf.len(), Ordering::Release);
        Some(b)
    }
}

pub static SCANCODES: ScancodeQueue = ScancodeQueue::new();
/// Raw PS/2 mouse bytes, drained by the window manager.
pub static MOUSE_BYTES: ScancodeQueue = ScancodeQueue::new();

static MOUSE_PRESENT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn has_mouse() -> bool {
    MOUSE_PRESENT.load(Ordering::Relaxed)
}

pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

pub fn uptime_ms() -> u64 {
    ticks() * 1000 / TIMER_HZ
}

pub fn breakpoints() -> u64 {
    BREAKPOINTS.load(Ordering::Relaxed)
}

// ── Setup ────────────────────────────────────────────────────────────────

pub fn init() {
    let gdt = &*GDT;
    gdt.table.load();
    unsafe {
        CS::set_reg(gdt.code);
        DS::set_reg(gdt.data);
        ES::set_reg(gdt.data);
        SS::set_reg(gdt.data);
        load_tss(gdt.tss);
    }

    {
        let mut idt = IDT.lock();
        let table = unsafe { &*core::ptr::addr_of!(AEVORA_ISR_TABLE) };
        for (vector, &handler) in table[..48].iter().enumerate() {
            let ist = if vector == 8 { DOUBLE_FAULT_IST as u8 + 1 } else { 0 };
            idt.0[vector] = Gate::interrupt(handler, gdt.code.0, ist, 0);
        }
        idt.0[VECTOR_SYSCALL as usize] = Gate::interrupt(table[48], gdt.code.0, 0, 3);
        idt.0[VECTOR_KERNEL_YIELD as usize] = Gate::interrupt(table[49], gdt.code.0, 0, 0);
        idt.0[VECTOR_SPURIOUS as usize] = Gate::interrupt(table[50], gdt.code.0, 0, 0);
        let ptr = DescriptorTablePointer { limit: (core::mem::size_of::<Idt>() - 1) as u16, base: idt.0.as_ptr() as u64 };
        unsafe { asm!("lidt [{}]", in(reg) &ptr, options(readonly, nostack, preserves_flags)) };
    }

    let mouse = crate::mouse::init();
    MOUSE_PRESENT.store(mouse, Ordering::Relaxed);
    unsafe {
        let mut pics = PICS.lock();
        pics.initialize();
        // Unmask timer (IRQ0), keyboard (IRQ1), the cascade (IRQ2) and the mouse (IRQ12).
        pics.write_masks(0b1111_1000, 0b1110_1111);

        // PIT channel 0, rate generator, at TIMER_HZ.
        let divisor = (1_193_182 / TIMER_HZ) as u16;
        Port::<u8>::new(0x43).write(0x36);
        Port::<u8>::new(0x40).write(divisor as u8);
        Port::<u8>::new(0x40).write((divisor >> 8) as u8);
    }
    virtual_wire();
    x86_64::instructions::interrupts::enable();
}

/// Put the local APIC in "virtual wire" mode: the legacy PIC's interrupts
/// arrive through LINT0. Firmware usually leaves it like this, but not all
/// UEFI firmware does (e.g. some VMware and real machines), and without it
/// the timer and keyboard would be silent.
fn virtual_wire() {
    use x86_64::registers::model_specific::Msr;
    let mut base_msr = Msr::new(0x1B);
    let base = unsafe { base_msr.read() };
    // Make sure the APIC is globally enabled.
    if base & (1 << 11) == 0 {
        unsafe { base_msr.write(base | (1 << 11)) };
    }
    let Some(apic) = crate::paging::map_mmio(base & 0xFFFF_F000, 0x1000) else { return };
    let reg = |off: usize, v: u32| unsafe { (apic.add(off) as *mut u32).write_volatile(v) };
    reg(0x80, 0); // task priority: accept everything
    reg(0xF0, 0x100 | VECTOR_SPURIOUS as u32); // enable, spurious vector
    reg(0x350, 0x700); // LINT0: ExtINT (the PIC)
    reg(0x360, 0x400); // LINT1: NMI
    APIC_READY.store(true, Ordering::Relaxed);
}

static APIC_READY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn apic_ready() -> bool {
    APIC_READY.load(Ordering::Relaxed)
}

const EXCEPTIONS: [&str; 32] = [
    "divide error", "debug", "non-maskable interrupt", "breakpoint", "overflow", "bound range exceeded",
    "invalid opcode", "device not available", "double fault", "coprocessor segment overrun", "invalid TSS",
    "segment not present", "stack-segment fault", "general protection fault", "page fault", "reserved",
    "x87 floating point", "alignment check", "machine check", "SIMD floating point", "virtualization",
    "control protection", "reserved", "reserved", "reserved", "reserved", "reserved", "reserved",
    "hypervisor injection", "VMM communication", "security", "reserved",
];

fn from_user(frame: &TrapFrame) -> bool {
    frame.cs & 3 == 3
}

extern "C" fn isr_dispatch(frame: &mut TrapFrame) {
    match frame.vector {
        v if v < 32 && from_user(frame) => {
            // A user process broke a rule: stop it, keep the system running.
            let cr2: u64;
            unsafe { asm!("mov {}, cr2", out(reg) cr2, options(nomem, nostack, preserves_flags)) };
            let what = if v == 14 {
                alloc::format!("{} on {cr2:#x} (ip {:#x})", EXCEPTIONS[v as usize], frame.rip)
            } else {
                alloc::format!("{} (ip {:#x})", EXCEPTIONS[v as usize], frame.rip)
            };
            crate::sched::fault(frame, what);
        }
        VECTOR_SYSCALL if from_user(frame) => crate::sched::syscall(frame),
        VECTOR_KERNEL_YIELD if !from_user(frame) => crate::sched::kernel_yield(frame),
        VECTOR_SPURIOUS => {}
        3 => {
            // int3: recoverable. Used by the self-test to prove exceptions return.
            BREAKPOINTS.fetch_add(1, Ordering::Relaxed);
        }
        v if v < 32 => {
            let cr2: u64;
            unsafe { asm!("mov {}, cr2", out(reg) cr2, options(nomem, nostack, preserves_flags)) };
            panic!(
                "CPU exception: {} (vector {}, error {:#x}) at {:#x}{}",
                EXCEPTIONS[v as usize], v, frame.error_code, frame.rip,
                if v == 14 { alloc::format!(", address {cr2:#x}") } else { alloc::string::String::new() }
            );
        }
        VECTOR_TIMER => {
            TICKS.fetch_add(1, Ordering::Relaxed);
            EVENTS.fetch_add(1, Ordering::Release);
            unsafe { PICS.lock().notify_end_of_interrupt(VECTOR_TIMER as u8) };
            if from_user(frame) {
                crate::sched::preempt(frame);
            }
        }
        VECTOR_KEYBOARD => {
            let scancode = unsafe { Port::<u8>::new(0x60).read() };
            SCANCODES.push(scancode);
            EVENTS.fetch_add(1, Ordering::Release);
            unsafe { PICS.lock().notify_end_of_interrupt(VECTOR_KEYBOARD as u8) };
            if from_user(frame) {
                crate::sched::preempt(frame);
            }
        }
        VECTOR_MOUSE => {
            let byte = unsafe { Port::<u8>::new(0x60).read() };
            MOUSE_BYTES.push(byte);
            EVENTS.fetch_add(1, Ordering::Release);
            unsafe { PICS.lock().notify_end_of_interrupt(VECTOR_MOUSE as u8) };
            if from_user(frame) {
                crate::sched::preempt(frame);
            }
        }
        v @ 32..48 => unsafe { PICS.lock().notify_end_of_interrupt(v as u8) },
        v => {
            if from_user(frame) {
                crate::sched::fault(frame, alloc::format!("used interrupt {v:#x}"));
            }
        }
    }
}

/// Sleep the CPU until the next interrupt.
pub fn wait_for_interrupt() {
    x86_64::instructions::interrupts::enable_and_hlt();
}

pub fn halt_forever() -> ! {
    loop {
        x86_64::instructions::interrupts::disable();
        x86_64::instructions::hlt();
    }
}

/// Reset the machine through the keyboard controller.
pub fn reboot() -> ! {
    unsafe { Port::<u8>::new(0x64).write(0xFE) };
    halt_forever()
}
