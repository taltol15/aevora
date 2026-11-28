//! Aevora Kernel: the bottom layer of Aevora OS.
//!
//! Boot order: serial → memory (heap + frames) → CPU tables and interrupts →
//! graphical console → either the self-tests (`aevora.selftest` on the
//! command line) or the system: the clock service and the shell, as tasks
//! connected by capabilities.
#![no_std]
#![no_main]

extern crate alloc;

mod arch;
mod cap;
mod console;
mod input;
mod keyboard;
mod memory;
mod qemu;
mod selftest;
mod serial;
mod services;
mod shell;
mod task;

use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, Ordering};

use limine::request::{
    ExecutableFileRequest, FramebufferRequest, HhdmRequest, MemoryMapRequest, RequestsEndMarker, RequestsStartMarker,
    StackSizeRequest,
};
use limine::BaseRevision;
use spin::Mutex;

use cap::{Capability, CapSpace, Channel, Object, Rights};
use console::color;
use task::{Executor, Task};

#[used]
#[link_section = ".limine_requests_start"]
static REQUESTS_START: RequestsStartMarker = RequestsStartMarker::new();
#[used]
#[link_section = ".limine_requests"]
static BASE_REVISION: BaseRevision = BaseRevision::new();
#[used]
#[link_section = ".limine_requests"]
static STACK_SIZE: StackSizeRequest = StackSizeRequest::new().with_size(256 * 1024);
#[used]
#[link_section = ".limine_requests"]
static HHDM: HhdmRequest = HhdmRequest::new();
#[used]
#[link_section = ".limine_requests"]
static MEMORY_MAP: MemoryMapRequest = MemoryMapRequest::new();
#[used]
#[link_section = ".limine_requests"]
static FRAMEBUFFER: FramebufferRequest = FramebufferRequest::new();
#[used]
#[link_section = ".limine_requests"]
static EXECUTABLE: ExecutableFileRequest = ExecutableFileRequest::new();
#[used]
#[link_section = ".limine_requests_end"]
static REQUESTS_END: RequestsEndMarker = RequestsEndMarker::new();

static SELFTEST_MODE: AtomicBool = AtomicBool::new(false);

#[no_mangle]
extern "C" fn kmain() -> ! {
    serial::init();
    serial_println!("\n◆ Aevora Kernel {} booting", env!("CARGO_PKG_VERSION"));
    assert!(BASE_REVISION.is_supported(), "bootloader too old for Limine protocol revision 3");

    let hhdm = HHDM.get_response().expect("no HHDM from bootloader").offset();
    let map = MEMORY_MAP.get_response().expect("no memory map from bootloader");
    memory::init(hhdm, map.entries());
    arch::init();

    if let Some(fb) = FRAMEBUFFER.get_response().and_then(|r| r.framebuffers().next()) {
        if fb.bpp() == 32 {
            console::init(console::Framebuffer {
                ptr: fb.addr(),
                width: fb.width() as usize,
                height: fb.height() as usize,
                pitch: fb.pitch() as usize,
                red_shift: fb.red_mask_shift(),
                green_shift: fb.green_mask_shift(),
                blue_shift: fb.blue_mask_shift(),
            });
        }
    }

    let m = memory::stats();
    kcolor!(color::DIM, "memory: {} MiB usable, {} MiB heap\n", m.usable_bytes / (1024 * 1024), m.heap_size / (1024 * 1024));

    let cmdline = EXECUTABLE.get_response().map(|r| r.file().string().to_bytes()).unwrap_or(b"");
    if cmdline.windows(15).any(|w| w == b"aevora.selftest") {
        SELFTEST_MODE.store(true, Ordering::Relaxed);
        kcolor!(color::ACCENT, "◆ Aevora Kernel self-test\n");
        let (passed, failed) = selftest::run_all();
        serial_println!("SELFTEST RESULT: {passed} passed, {failed} failed");
        qemu::exit(if failed == 0 { qemu::ExitCode::Success } else { qemu::ExitCode::Failed });
    }

    start_system()
}

/// Start the system tasks. They share nothing but the capabilities wired here.
fn start_system() -> ! {
    let clock_requests = Channel::new("clock", 16);

    let clock_caps = Arc::new(Mutex::new(CapSpace::new()));
    let clock_in = clock_caps.lock().insert(Capability { object: Object::Channel(clock_requests.clone()), rights: Rights::READ });

    // The shell may write to the clock service and pass that right on, but not read its requests.
    let shell_caps = Arc::new(Mutex::new(CapSpace::new()));
    let clock_out = shell_caps
        .lock()
        .insert(Capability { object: Object::Channel(clock_requests), rights: Rights::WRITE | Rights::DUPLICATE | Rights::TRANSFER });

    let mut executor = Executor::new();
    executor.add(Task::new("clock", clock_caps.clone(), services::clock_service(clock_caps, clock_in)));
    executor.add(Task::new("statusbar", Arc::new(Mutex::new(CapSpace::new())), status_bar()));
    executor.add(Task::new("shell", shell_caps.clone(), shell::run(shell_caps, clock_out)));
    executor.run()
}

/// Keeps the clock and memory use in the top bar up to date.
async fn status_bar() {
    loop {
        let secs = arch::uptime_ms() / 1000;
        let m = memory::stats();
        let text = alloc::format!("{} KiB heap · up {:02}:{:02}:{:02}", m.heap_used / 1024, secs / 3600, secs / 60 % 60, secs % 60);
        console::with(|c| c.status(&text));
        task::sleep_ms(1000).await;
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    x86_64::instructions::interrupts::disable();
    // Never block here: the panic may have happened while a lock was held.
    unsafe {
        serial::SERIAL.force_unlock();
        console::CONSOLE.force_unlock();
    }
    serial_println!("\nKERNEL PANIC: {info}");
    if let Some(c) = console::CONSOLE.lock().as_mut() {
        use core::fmt::Write;
        c.set_color(color::BAD);
        let _ = write!(c, "\n\nKERNEL PANIC: {info}\n");
    }
    if SELFTEST_MODE.load(Ordering::Relaxed) {
        qemu::exit(qemu::ExitCode::Failed)
    }
    arch::halt_forever()
}
