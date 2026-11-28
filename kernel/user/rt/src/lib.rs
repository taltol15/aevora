//! The Aevora user runtime: everything a program needs to talk to the kernel.
//!
//! System calls go through `int 0x80`: number in rax, arguments in rdi, rsi,
//! rdx, r10; the result comes back in rax (negative = error).
#![no_std]

use core::arch::asm;
use core::fmt::{self, Write};

/// Handles every program starts with (by convention).
pub mod handles {
    /// The console, if this program was given one (write right).
    pub const CONSOLE: u32 = 1;
    /// The clock service's request channel, if given (write + transfer).
    pub const CLOCK: u32 = 2;
    /// The entropy service (random bytes from a hardware driver), if given.
    pub const RANDOM: u32 = 3;
    /// The file service, read-only, if given.
    pub const FILES: u32 = 4;
}

pub mod rights {
    pub const READ: u64 = 1;
    pub const WRITE: u64 = 2;
    pub const DUPLICATE: u64 = 4;
    pub const TRANSFER: u64 = 8;
}

#[repr(u64)]
enum Sys {
    Exit = 0,
    Write = 1,
    Yield = 2,
    Sleep = 3,
    Pid = 4,
    Send = 5,
    Recv = 6,
    Channel = 7,
    Dup = 8,
    Close = 9,
    Uptime = 10,
}

#[inline(always)]
unsafe fn syscall(nr: Sys, a: u64, b: u64, c: u64, d: u64) -> i64 {
    let ret: i64;
    asm!("int 0x80", inlateout("rax") nr as u64 => ret, in("rdi") a, in("rsi") b, in("rdx") c, in("r10") d, options(nostack));
    ret
}

/// Kernel error codes (negative results).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidHandle,
    MissingRights,
    BadAddress,
    Full,
    Unknown(i64),
}

fn check(r: i64) -> Result<u64, Error> {
    match r {
        r if r >= 0 => Ok(r as u64),
        -1 => Err(Error::InvalidHandle),
        -2 => Err(Error::MissingRights),
        -3 => Err(Error::BadAddress),
        -4 => Err(Error::Full),
        other => Err(Error::Unknown(other)),
    }
}

pub fn exit(code: i32) -> ! {
    unsafe { syscall(Sys::Exit, code as u64, 0, 0, 0) };
    loop {}
}

pub fn write(handle: u32, bytes: &[u8]) -> Result<u64, Error> {
    check(unsafe { syscall(Sys::Write, handle as u64, bytes.as_ptr() as u64, bytes.len() as u64, 0) })
}

pub fn yield_now() {
    unsafe { syscall(Sys::Yield, 0, 0, 0, 0) };
}

pub fn sleep_ms(ms: u64) {
    unsafe { syscall(Sys::Sleep, ms, 0, 0, 0) };
}

pub fn pid() -> u64 {
    unsafe { syscall(Sys::Pid, 0, 0, 0, 0) as u64 }
}

pub fn uptime_ms() -> u64 {
    unsafe { syscall(Sys::Uptime, 0, 0, 0, 0) as u64 }
}

/// Send bytes on a channel, optionally moving one handle along (0 = none).
pub fn send(handle: u32, bytes: &[u8], transfer: u32) -> Result<(), Error> {
    check(unsafe { syscall(Sys::Send, handle as u64, bytes.as_ptr() as u64, bytes.len() as u64, transfer as u64) }).map(|_| ())
}

/// Wait for a message. Returns its length (it is cut to fit `buf`).
pub fn recv(handle: u32, buf: &mut [u8]) -> Result<usize, Error> {
    check(unsafe { syscall(Sys::Recv, handle as u64, buf.as_mut_ptr() as u64, buf.len() as u64, 0) }).map(|n| n as usize)
}

pub fn channel() -> Result<u32, Error> {
    check(unsafe { syscall(Sys::Channel, 0, 0, 0, 0) }).map(|h| h as u32)
}

pub fn dup(handle: u32, rights: u64) -> Result<u32, Error> {
    check(unsafe { syscall(Sys::Dup, handle as u64, rights, 0, 0) }).map(|h| h as u32)
}

pub fn close(handle: u32) -> Result<(), Error> {
    check(unsafe { syscall(Sys::Close, handle as u64, 0, 0, 0) }).map(|_| ())
}

/// Ask a service a question: private reply channel, write-only copy sent along.
pub fn request(service: u32, question: &[u8], answer: &mut [u8]) -> Result<usize, Error> {
    let reply = channel()?;
    let for_service = dup(reply, rights::WRITE | rights::TRANSFER)?;
    send(service, question, for_service)?;
    let n = recv(reply, answer)?;
    close(reply)?;
    Ok(n)
}

pub struct Console;

impl Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        write(handles::CONSOLE, s.as_bytes()).map(|_| ()).map_err(|_| fmt::Error)
    }
}

#[doc(hidden)]
pub fn _print(args: fmt::Arguments) {
    let _ = Console.write_fmt(args);
}

#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => ($crate::_print(format_args!($($arg)*)));
}
#[macro_export]
macro_rules! println {
    () => ($crate::print!("\n"));
    ($($arg:tt)*) => ($crate::_print(format_args!("{}\n", format_args!($($arg)*))));
}

/// Define the program's entry point: `aevora_rt::entry!(main);` with `fn main() -> i32`.
#[macro_export]
macro_rules! entry {
    ($main:path) => {
        #[no_mangle]
        pub extern "C" fn _start() -> ! {
            let code: i32 = $main();
            $crate::exit(code)
        }
    };
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    let _ = writeln!(Console, "panic: {info}");
    exit(101)
}
