//! Aevora Kernel: the bottom layer of Aevora OS.
//!
//! Boot order: serial → memory (heap + frames) → CPU tables and interrupts →
//! graphical console → either the self-tests (`aevora.selftest` on the
//! command line) or the system: the clock service and the shell, as tasks
//! connected by capabilities.
#![no_std]
#![no_main]

extern crate alloc;

mod ai;
mod ahci;
mod acpi;
mod arch;
mod block;
mod cap;
mod cloud;
mod console;
mod e1000;
mod elf;
mod gfx;
mod font;
mod fs;
mod input;
mod keyboard;
mod memory;
mod mouse;
mod net;
mod nic;
mod paging;
mod pci;
mod qemu;
mod rng;
mod rtc;
mod sched;
mod selftest;
mod serial;
mod services;
mod shell;
mod task;
mod tls;
mod virtio;
mod wm;
mod ws;

use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, Ordering};

use limine::request::{
    ExecutableFileRequest, FramebufferRequest, HhdmRequest, MemoryMapRequest, ModuleRequest, RequestsEndMarker,
    RequestsStartMarker, RsdpRequest, StackSizeRequest,
};
use limine::BaseRevision;
use spin::Mutex;

use cap::{Capability, CapSpace, Object, Rights};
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
/// User programs, loaded by the bootloader next to the kernel (`/bin/*`).
#[used]
#[link_section = ".limine_requests"]
static MODULES: ModuleRequest = ModuleRequest::new();
/// ACPI tables (to power off).
#[used]
#[link_section = ".limine_requests"]
static RSDP: RsdpRequest = RsdpRequest::new();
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
    paging::init();
    arch::init();
    pci::init();
    if let Some(r) = RSDP.get_response() {
        // Physical with base revision 3; older loaders gave an HHDM address.
        let a = r.address() as u64;
        acpi::init(if a >= hhdm { a - hhdm } else { a });
    }
    let mut drivers = virtio::init();
    // Hardware other hypervisors and real PCs have.
    let ahci_desc = if virtio::disk_info().is_none() { ahci::init() } else { None };
    if let Some(d) = ahci_desc.as_deref() {
        drivers.push(alloc::boxed::Box::leak(alloc::string::String::from(d).into_boxed_str()));
    }
    if crate::nic::mac().is_none() {
        if let Some(d) = e1000::init() {
            drivers.push(d);
        }
    }

    if let Some(fb) = FRAMEBUFFER.get_response().and_then(|r| r.framebuffers().next()) {
        if fb.bpp() == 32 {
            font::init();
            wm::init(wm::Framebuffer {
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

    if let Some(modules) = MODULES.get_response() {
        for file in modules.modules() {
            let path = file.path().to_str().unwrap_or("?");
            // The bootloader keeps module memory mapped; the kernel never reclaims it.
            let image = unsafe { core::slice::from_raw_parts(file.addr() as *const u8, file.size() as usize) };
            if path.contains("/test/") && path.ends_with(".der") {
                // Only the self-test boot entry carries a test certificate authority.
                tls::add_trust_anchor(image);
                kcolor!(color::DIM, "tls: trusting a test certificate authority (self-test boot)\n");
            } else {
                sched::register_program(&sched::short_name(path), image);
            }
        }
    }
    kcolor!(color::DIM, "pci: {} devices · drivers: {}\n", pci::devices().len(), if drivers.is_empty() { "none".into() } else { drivers.join(", ") });
    kcolor!(
        color::DIM,
        "cpu: interrupts via {} · random numbers from {} · {}{}\n",
        if arch::apic_ready() { "APIC (virtual wire)" } else { "PIC" },
        rng::source(),
        if acpi::can_power_off() { "ACPI power off" } else { "no ACPI power off" },
        if e1000::mac().is_some() && !e1000::link_up() { " · network cable unplugged?" } else { "" }
    );
    if block::init() == block::Kind::Ram {
        kcolor!(color::WARN, "disk: no disk this kernel can drive (add a SATA disk to keep files); using 8 MiB of RAM until power-off\n");
    }
    match fs::mount() {
        Ok(m) => {
            let what = match (m.formatted, m.upgraded) {
                (true, _) => "formatted a blank disk · ".into(),
                (_, Some(n)) => alloc::format!("upgraded the disk to folders ({n} files kept) · "),
                _ => alloc::string::String::new(),
            };
            kcolor!(color::DIM, "fs: {what}{} files, {} KiB free\n", m.files, m.free_kib)
        }
        Err(e) => kcolor!(color::DIM, "fs: {e}\n"),
    }
    if let Some(mac) = net::init() {
        match task::block_on(net::dhcp(), 5 * arch::TIMER_HZ) {
            Some(Ok(c)) => kcolor!(color::DIM, "net: {} via DHCP · gateway {} · mac {}\n", net::format_ip(c.ip), net::format_ip(c.gateway), net::format_mac(mac)),
            Some(Err(e)) => kcolor!(color::DIM, "net: {e}\n"),
            None => kcolor!(color::DIM, "net: DHCP timed out\n"),
        }
    }
    if arch::has_mouse() {
        kcolor!(color::DIM, "input: PS/2 keyboard and mouse · Ctrl+K asks Aevora AI · programs in the top bar\n");
    }
    let programs = sched::programs();
    if !programs.is_empty() {
        let names: alloc::vec::Vec<_> = programs.iter().map(|(n, _)| n.as_str()).collect();
        kcolor!(color::DIM, "programs: {}\n", names.join(", "));
    }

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
    // The shell may write to the clock service and pass that right on, but not read its requests.
    let shell_caps = Arc::new(Mutex::new(CapSpace::new()));
    let client = Rights::WRITE | Rights::DUPLICATE | Rights::TRANSFER;
    let handles = {
        let mut s = shell_caps.lock();
        shell::Services {
            clock: s.insert(Capability { object: Object::Channel(services::CLOCK.clone()), rights: client }),
            random: s.insert(Capability { object: Object::Channel(services::RANDOM.clone()), rights: client }),
            disk: s.insert(Capability { object: Object::Channel(services::DISK.clone()), rights: client }),
            files: s.insert(Capability { object: Object::Channel(services::FILES.clone()), rights: client }),
            net: s.insert(Capability { object: Object::Channel(services::NET.clone()), rights: client }),
            cloud: s.insert(Capability { object: Object::Channel(services::CLOUD.clone()), rights: client }),
            ai: s.insert(Capability { object: Object::Channel(services::AI.clone()), rights: client }),
        }
    };

    let mut executor = Executor::new();
    executor.add(services::clock_task());
    executor.add(services::random_task());
    executor.add(services::disk_task());
    executor.add(services::files_task());
    executor.add(services::files_ro_task());
    executor.add(services::net_task());
    executor.add(services::cloud_task());
    executor.add(services::ai_task());
    executor.add(Task::new("cloud-live", Arc::new(Mutex::new(CapSpace::new())), cloud::live_task()));
    executor.add(Task::new("windows", Arc::new(Mutex::new(CapSpace::new())), wm::run()));
    executor.add(Task::new("statusbar", Arc::new(Mutex::new(CapSpace::new())), status_bar()));
    executor.add(Task::new("shell", shell_caps.clone(), shell::run(shell_caps, handles)));
    executor.run()
}

/// Keeps the clock and memory use in the top bar up to date.
async fn status_bar() {
    loop {
        let secs = arch::uptime_ms() / 1000;
        let m = memory::stats();
        let text = alloc::format!("{} KiB heap · up {:02}:{:02}:{:02}", m.heap_used / 1024, secs / 3600, secs / 60 % 60, secs % 60);
        wm::set_status(&text);
        task::sleep_ms(1000).await;
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    x86_64::instructions::interrupts::disable();
    // Never block here: the panic may have happened while a lock was held.
    unsafe {
        serial::SERIAL.force_unlock();
        wm::force_unlock();
    }
    serial_println!("\nKERNEL PANIC: {info}");
    console::with(|c| {
        use core::fmt::Write;
        c.set_color(color::BAD);
        let _ = write!(c, "\n\nKERNEL PANIC: {info}\n");
    });
    if SELFTEST_MODE.load(Ordering::Relaxed) {
        qemu::exit(qemu::ExitCode::Failed)
    }
    arch::halt_forever()
}
