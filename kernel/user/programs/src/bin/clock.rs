//! A clock in a window. Asks the clock service for the date every second and
//! redraws, centred in whatever size the window has; closes with its window.
#![no_std]
#![no_main]
use core::fmt::Write;

use aevora_rt::gui::{Event, Window};
use aevora_rt::{handles, println, request, Buf};

fn main() -> i32 {
    let (mut w, mut h) = (330, 160);
    let win = match Window::create(w as u32, h as u32, "Clock") {
        Ok(win) => win,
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
        // Bigger digits in a bigger window.
        let scale = if w >= 560 && h >= 260 { 6 } else if w >= 300 { 5 } else { 4 };
        let top = h / 2 - [0, 0, 0, 0, 28, 34, 44][scale as usize];
        cmds.clear();
        let _ = write!(
            cmds,
            "clear 12142a\nrect 0 0 {w} 4 7c8cff\nctext {cx} {top} eef0ff {scale} {time}\nctext {cx} {d} 9aa0c8 2 {date}\nctext {cx} {u} 6b70a0 1 UTC, from the real-time clock\n",
            cx = w / 2,
            d = top + [0, 0, 0, 0, 44, 56, 70][scale as usize],
            u = h - 22,
        );
        let _ = win.draw(cmds.as_bytes());
        // Sleep about a second, but react within a quarter of one.
        for _ in 0..4 {
            while let Some(e) = win.poll_event() {
                match e {
                    Event::Close => return 0,
                    Event::Resize(nw, nh) => (w, h) = (nw, nh),
                    _ => {}
                }
            }
            aevora_rt::sleep_ms(250);
        }
    }
}
aevora_rt::entry!(main);
