//! A clock in a window. Asks the clock service for the date every second and
//! redraws; closes when its window is closed.
#![no_std]
#![no_main]
use core::fmt::Write;

use aevora_rt::gui::{Event, Window};
use aevora_rt::{handles, println, request, Buf};

fn main() -> i32 {
    let win = match Window::create(330, 150, "Clock") {
        Ok(w) => w,
        Err(e) => {
            println!("clock: no window: {e:?}");
            return 1;
        }
    };
    let mut cmds = Buf::<512>::new();
    loop {
        let mut answer = [0u8; 64];
        let n = request(handles::CLOCK, b"date", &mut answer).unwrap_or(0);
        let text = core::str::from_utf8(&answer[..n]).unwrap_or("");
        let (date, time) = text.split_once(' ').unwrap_or(("", text));
        let time = time.split(' ').next().unwrap_or("");
        cmds.clear();
        let _ = write!(
            cmds,
            "clear 12142a\nrect 0 0 330 4 7c8cff\ntext 37 34 eef0ff 4 {time}\ntext 85 92 9aa0c8 2 {date}\ntext 125 120 6b70a0 1 UTC, from the RTC\n"
        );
        let _ = win.draw(cmds.as_bytes());
        // Sleep about a second, but notice a close within a quarter of one.
        for _ in 0..4 {
            while let Some(e) = win.poll_event() {
                if e == Event::Close {
                    return 0;
                }
            }
            aevora_rt::sleep_ms(250);
        }
    }
}
aevora_rt::entry!(main);
