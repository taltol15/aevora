//! The PS/2 mouse (the i8042 controller's second port, IRQ 12).
//!
//! The interrupt handler only queues raw bytes; the window manager decodes
//! them into movement and button packets.
use x86_64::instructions::port::Port;

const DATA: u16 = 0x60;
const STATUS: u16 = 0x64;

fn wait_write() -> bool {
    (0..100_000).any(|_| unsafe { Port::<u8>::new(STATUS).read() } & 2 == 0)
}

fn wait_read() -> bool {
    (0..100_000).any(|_| unsafe { Port::<u8>::new(STATUS).read() } & 1 != 0)
}

fn command(c: u8) -> bool {
    wait_write() && {
        unsafe { Port::<u8>::new(STATUS).write(c) };
        true
    }
}

/// Send a byte to the mouse and expect its acknowledgement (0xFA).
fn mouse_write(b: u8) -> bool {
    if !(command(0xD4) && wait_write()) {
        return false;
    }
    unsafe { Port::<u8>::new(DATA).write(b) };
    wait_read() && unsafe { Port::<u8>::new(DATA).read() } == 0xFA
}

/// Turn on the mouse port and streaming. Call with interrupts off.
pub fn init() -> bool {
    if !command(0xA8) || !command(0x20) || !wait_read() {
        return false;
    }
    // Controller configuration: enable IRQ 12, enable the mouse clock.
    let config = (unsafe { Port::<u8>::new(DATA).read() } | 0b10) & !0b10_0000;
    if !command(0x60) || !wait_write() {
        return false;
    }
    unsafe { Port::<u8>::new(DATA).write(config) };
    mouse_write(0xF6) && mouse_write(0xF4)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet {
    pub dx: i32,
    /// Positive is down (screen coordinates).
    pub dy: i32,
    pub left: bool,
    pub right: bool,
}

/// Assembles the 3-byte packets.
#[derive(Default)]
pub struct Decoder {
    buf: [u8; 3],
    n: usize,
}

impl Decoder {
    pub fn feed(&mut self, b: u8) -> Option<Packet> {
        // The first byte always has bit 3 set: use it to stay in step.
        if self.n == 0 && b & 0x08 == 0 {
            return None;
        }
        self.buf[self.n] = b;
        self.n += 1;
        if self.n < 3 {
            return None;
        }
        self.n = 0;
        let [flags, x, y] = self.buf;
        if flags & 0xC0 != 0 {
            return None; // overflow: drop the packet
        }
        let dx = x as i32 - if flags & 0x10 != 0 { 256 } else { 0 };
        let dy = y as i32 - if flags & 0x20 != 0 { 256 } else { 0 };
        Some(Packet { dx, dy: -dy, left: flags & 1 != 0, right: flags & 2 != 0 })
    }
}
