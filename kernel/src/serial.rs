//! COM1 serial port (16550 UART). Used for logs, the self-test report and a
//! second shell, so Aevora is usable headless and testable in CI.
use core::fmt::{self, Write};
use spin::Mutex;
use x86_64::instructions::port::Port;

const COM1: u16 = 0x3F8;

pub struct Serial {
    data: Port<u8>,
    line_status: Port<u8>,
}

impl Serial {
    const fn new() -> Self {
        Self { data: Port::new(COM1), line_status: Port::new(COM1 + 5) }
    }

    fn init(&mut self) {
        unsafe {
            Port::<u8>::new(COM1 + 1).write(0x00); // no UART interrupts: we poll
            Port::<u8>::new(COM1 + 3).write(0x80); // DLAB on
            Port::<u8>::new(COM1).write(0x01); // divisor 1 = 115200 baud
            Port::<u8>::new(COM1 + 1).write(0x00);
            Port::<u8>::new(COM1 + 3).write(0x03); // 8N1, DLAB off
            Port::<u8>::new(COM1 + 2).write(0xC7); // FIFO on, cleared
            Port::<u8>::new(COM1 + 4).write(0x0B); // DTR, RTS, OUT2
        }
    }

    fn write_byte(&mut self, b: u8) {
        unsafe {
            while self.line_status.read() & 0x20 == 0 {
                core::hint::spin_loop();
            }
            self.data.write(b);
        }
    }

    /// A received byte, if one is waiting.
    pub fn try_read(&mut self) -> Option<u8> {
        unsafe { (self.line_status.read() & 1 == 1).then(|| self.data.read()) }
    }
}

impl Write for Serial {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes() {
            if b == b'\n' {
                self.write_byte(b'\r');
            }
            self.write_byte(b);
        }
        Ok(())
    }
}

pub static SERIAL: Mutex<Serial> = Mutex::new(Serial::new());

pub fn init() {
    SERIAL.lock().init();
}

#[doc(hidden)]
pub fn _print(args: fmt::Arguments) {
    x86_64::instructions::interrupts::without_interrupts(|| {
        let _ = SERIAL.lock().write_fmt(args);
    });
}

pub fn try_read() -> Option<u8> {
    x86_64::instructions::interrupts::without_interrupts(|| SERIAL.lock().try_read())
}

/// Log to the serial port only.
#[macro_export]
macro_rules! serial_println {
    () => ($crate::serial::_print(format_args!("\n")));
    ($($arg:tt)*) => ($crate::serial::_print(format_args!("{}\n", format_args!($($arg)*))));
}
