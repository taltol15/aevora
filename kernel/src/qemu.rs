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
