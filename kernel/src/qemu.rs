//! Talking to the emulator: QEMU's isa-debug-exit device lets the kernel end
//! the virtual machine with a status code, which is how self-tests report.
use x86_64::instructions::port::Port;

#[repr(u32)]
pub enum ExitCode {
    Success = 0x10,
    Failed = 0x11,
}

pub fn exit(code: ExitCode) -> ! {
    unsafe { Port::<u32>::new(0xf4).write(code as u32) };
    // Not running under QEMU (or the device is missing): just stop.
    crate::arch::halt_forever()
}

/// Turn the machine off: QEMU's exit device if there is one, then ACPI.
pub fn power_off() -> ! {
    unsafe { Port::<u32>::new(0xf4).write(ExitCode::Success as u32) };
    crate::acpi::power_off();
    crate::kcolor!(crate::console::color::WARN, "  this machine didn't switch off; it's safe to turn it off now\n");
    crate::arch::halt_forever()
}
