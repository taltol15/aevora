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
    /// The window service, if given.
    pub const WINDOWS: u32 = 5;
    /// The file service with write access (only programs with files.write).
    pub const FILES_RW: u32 = 6;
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
    TryRecv = 11,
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
    /// Nothing waiting (from `try_recv`).
    Empty,
    Unknown(i64),
}

fn check(r: i64) -> Result<u64, Error> {
    match r {
        r if r >= 0 => Ok(r as u64),
        -1 => Err(Error::InvalidHandle),
        -2 => Err(Error::MissingRights),
        -3 => Err(Error::BadAddress),
        -4 => Err(Error::Full),
        -7 => Err(Error::Empty),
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

/// Like `recv`, and also returns the handle that came with the message (0 = none).
pub fn recv_handle(handle: u32, buf: &mut [u8]) -> Result<(usize, u32), Error> {
    let (ret, extra): (i64, u64);
    unsafe {
        asm!("int 0x80", inlateout("rax") Sys::Recv as u64 => ret, in("rdi") handle as u64, in("rsi") buf.as_mut_ptr() as u64,
             inlateout("rdx") buf.len() as u64 => extra, in("r10") 0u64, options(nostack));
    }
    check(ret).map(|n| (n as usize, extra as u32))
}

/// Receive if a message is waiting; `Err(Error::Empty)` otherwise.
pub fn try_recv(handle: u32, buf: &mut [u8]) -> Result<usize, Error> {
    check(unsafe { syscall(Sys::TryRecv, handle as u64, buf.as_mut_ptr() as u64, buf.len() as u64, 0) }).map(|n| n as usize)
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

/// Text formatted into a fixed buffer (no heap needed).
pub struct Buf<const N: usize> {
    data: [u8; N],
    len: usize,
}

impl<const N: usize> Buf<N> {
    pub const fn new() -> Self {
        Buf { data: [0; N], len: 0 }
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.data[..self.len]
    }
    pub fn clear(&mut self) {
        self.len = 0;
    }
}

impl<const N: usize> Default for Buf<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> Write for Buf<N> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        let b = s.as_bytes();
        if self.len + b.len() > N {
            return Err(fmt::Error);
        }
        self.data[self.len..self.len + b.len()].copy_from_slice(b);
        self.len += b.len();
        Ok(())
    }
}

/// Windows, through the window service (handle 5).
pub mod gui {
    use super::*;

    pub struct Window {
        /// Write handle to this window's private draw channel.
        draw: u32,
        /// Our channel: the service's answers and our events arrive here.
        events: u32,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Event {
        Key(char),
        /// enter, backspace, escape, arrows, home, end, delete, tab (see the consts)
        Special(u8),
        /// A letter typed with Ctrl held.
        Ctrl(char),
        Click(i32, i32),
        Drag(i32, i32),
        /// The window's content area changed size.
        Resize(i32, i32),
        Close,
    }

    pub const ENTER: u8 = 1;
    pub const BACKSPACE: u8 = 2;
    pub const ESCAPE: u8 = 3;
    pub const LEFT: u8 = 4;
    pub const RIGHT: u8 = 5;
    pub const UP: u8 = 6;
    pub const DOWN: u8 = 7;
    pub const HOME: u8 = 8;
    pub const END: u8 = 9;
    pub const DELETE: u8 = 10;
    pub const TAB: u8 = 11;

    fn parse(msg: &[u8]) -> Option<Event> {
        let s = core::str::from_utf8(msg).ok()?;
        let (kind, rest) = s.split_once(' ').unwrap_or((s, ""));
        let xy = |r: &str| {
            let (x, y) = r.split_once(' ')?;
            Some((x.parse().ok()?, y.parse().ok()?))
        };
        match kind {
            "close" => Some(Event::Close),
            "click" => xy(rest).map(|(x, y)| Event::Click(x, y)),
            "drag" => xy(rest).map(|(x, y)| Event::Drag(x, y)),
            "resize" => xy(rest).map(|(w, h)| Event::Resize(w, h)),
            "key" => match rest {
                "enter" => Some(Event::Special(ENTER)),
                "backspace" => Some(Event::Special(BACKSPACE)),
                "escape" => Some(Event::Special(ESCAPE)),
                "left" => Some(Event::Special(LEFT)),
                "right" => Some(Event::Special(RIGHT)),
                "up" => Some(Event::Special(UP)),
                "down" => Some(Event::Special(DOWN)),
                "home" => Some(Event::Special(HOME)),
                "end" => Some(Event::Special(END)),
                "delete" => Some(Event::Special(DELETE)),
                "tab" => Some(Event::Special(TAB)),
                r if r.starts_with("ctrl+") => r[5..].chars().next().map(Event::Ctrl),
                r if r.chars().count() == 1 => r.chars().next().map(Event::Key),
                _ => None,
            },
            _ => None,
        }
    }

    impl Window {
        /// Ask for a window with a `w` × `h` content area.
        pub fn create(w: u32, h: u32, title: &str) -> Result<Window, Error> {
            let events = channel()?;
            let for_service = dup(events, rights::WRITE | rights::TRANSFER)?;
            let mut req = Buf::<128>::new();
            let _ = write!(req, "create {w} {h} {title}");
            send(handles::WINDOWS, req.as_bytes(), for_service)?;
            let mut buf = [0u8; 64];
            let (_, draw) = recv_handle(events, &mut buf)?;
            if draw == 0 {
                return Err(Error::InvalidHandle);
            }
            Ok(Window { draw, events })
        }

        /// Send draw commands (one per line; see the kernel docs).
        pub fn draw(&self, commands: &[u8]) -> Result<(), Error> {
            send(self.draw, commands, 0)
        }

        /// Wait for the next event.
        pub fn wait_event(&self) -> Option<Event> {
            let mut buf = [0u8; 64];
            loop {
                let n = recv(self.events, &mut buf).ok()?;
                if let Some(e) = parse(&buf[..n]) {
                    return Some(e);
                }
            }
        }

        /// The next event, if one is waiting.
        pub fn poll_event(&self) -> Option<Event> {
            let mut buf = [0u8; 64];
            loop {
                let n = try_recv(self.events, &mut buf).ok()?;
                if let Some(e) = parse(&buf[..n]) {
                    return Some(e);
                }
            }
        }
    }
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
