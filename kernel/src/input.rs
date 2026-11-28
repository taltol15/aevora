//! Keyboard input from both the PS/2 keyboard and the serial port.
use spin::Mutex;

use crate::keyboard::{Decoder, Key};
use crate::{arch, serial};

static DECODER: Mutex<Option<Decoder>> = Mutex::new(None);

fn poll() -> Option<Key> {
    let mut guard = DECODER.lock();
    let decoder = guard.get_or_insert_with(Decoder::new);
    while let Some(code) = arch::SCANCODES.pop() {
        if let Some(key) = decoder.feed(code) {
            // Keys typed while a program's window has focus go to that program.
            if crate::wm::deliver_key(key) {
                continue;
            }
            return Some(key);
        }
    }
    match serial::try_read()? {
        b'\r' | b'\n' => Some(Key::Enter),
        0x7f | 0x08 => Some(Key::Backspace),
        b'\t' => Some(Key::Tab),
        0x1b => Some(Key::Escape),
        b if b.is_ascii() && !b.is_ascii_control() => Some(Key::Char(b as char)),
        _ => None,
    }
}

/// The next key press. Waits without using the CPU.
pub async fn next_key() -> Key {
    core::future::poll_fn(|_| match poll() {
        Some(k) => core::task::Poll::Ready(k),
        None => core::task::Poll::Pending,
    })
    .await
}
