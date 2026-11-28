//! A misbehaving program, started with no capabilities at all. It tries to
//! print (needs a console handle), to borrow one by guessing, to make the
//! kernel copy from kernel memory, and finally to read kernel memory itself.
#![no_std]
#![no_main]
use aevora_rt::{write, Error};

fn main() -> i32 {
    // 1. Print without a console capability.
    let printed = write(1, b"snoop: can you see me?\n");
    // 2. Guess other handle numbers.
    let guessed = (1..16).any(|h| write(h, b"snoop: guessed a handle\n").is_ok());
    // 3. Ask the kernel to read from a kernel address on our behalf.
    let kernel_ptr = 0xffff_ffff_8000_0000u64 as *const u8;
    let smuggled = unsafe { core::slice::from_raw_parts(kernel_ptr, 16) };
    let copied = write(1, smuggled);
    let mut code = 0;
    if printed != Err(Error::InvalidHandle) { code |= 1; }
    if guessed { code |= 2; }
    if copied == Ok(16) { code |= 4; }
    // 4. Read kernel memory directly: the CPU stops us (page fault).
    let secret = unsafe { core::ptr::read_volatile(kernel_ptr) };
    // Only reached if isolation is broken.
    (code | 8) + secret as i32
}
aevora_rt::entry!(main);
