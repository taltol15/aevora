//! Draw with the mouse. Keys pick a color: r g b y w; c clears.
#![no_std]
#![no_main]
use core::fmt::Write;

use aevora_rt::gui::{Event, Window};
use aevora_rt::{println, Buf};

const W: i32 = 480;
const H: i32 = 320;
const PAPER: &str = "f4f5ff";

fn clear(win: &Window) {
    let mut c = Buf::<256>::new();
    let _ = write!(c, "clear {PAPER}\nrect 0 {} {W} 22 e2e5ff\ntext 8 {} 5a5f8a 1 drag to draw - keys: r g b y w (colors), c (clear)\n", H - 22, H - 15);
    let _ = win.draw(c.as_bytes());
}

fn main() -> i32 {
    let win = match Window::create(W as u32, H as u32, "Sketch") {
        Ok(w) => w,
        Err(e) => {
            println!("sketch: no window: {e:?}");
            return 1;
        }
    };
    clear(&win);
    let mut ink = "7c8cff";
    let mut last: Option<(i32, i32)> = None;
    let mut cmds = Buf::<4000>::new();
    while let Some(event) = win.wait_event() {
        match event {
            Event::Close => return 0,
            Event::Key('c') => clear(&win),
            Event::Key(k) => {
                ink = match k {
                    'r' => "ff5c7a",
                    'g' => "3fd07a",
                    'b' => "7c8cff",
                    'y' => "febc2e",
                    'w' => PAPER,
                    _ => ink,
                }
            }
            Event::Click(x, y) | Event::Drag(x, y) => {
                // Join the points so fast strokes stay solid.
                let (fx, fy) = match (event, last) {
                    (Event::Drag(..), Some(p)) => p,
                    _ => (x, y),
                };
                cmds.clear();
                let steps = ((x - fx).abs().max((y - fy).abs()) / 3).clamp(1, 80);
                for i in 0..=steps {
                    let px = fx + (x - fx) * i / steps;
                    let py = fy + (y - fy) * i / steps;
                    if py < H - 26 {
                        let _ = write!(cmds, "rect {} {} 6 6 {ink}\n", px - 3, py - 3);
                    }
                }
                let _ = win.draw(cmds.as_bytes());
                last = Some((x, y));
            }
            _ => {}
        }
    }
    0
}
aevora_rt::entry!(main);
