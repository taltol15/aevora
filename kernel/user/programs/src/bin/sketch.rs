//! Draw with the mouse. Keys pick a color: r g b y w; c clears.
#![no_std]
#![no_main]
use core::fmt::Write;

use aevora_rt::gui::{Event, Window};
use aevora_rt::{println, Buf};

const PAPER: &str = "f4f5ff";
const HINT_H: i32 = 24;

fn hint(c: &mut Buf<512>, w: i32, h: i32) {
    let _ = write!(c, "rect 0 {} {w} {HINT_H} e2e5ff\ntext 10 {} 5a5f8a 1 drag to draw  -  keys: r g b y w (colors), c (clear)\n", h - HINT_H, h - HINT_H + 5);
}

fn clear(win: &Window, w: i32, h: i32) {
    let mut c = Buf::<512>::new();
    let _ = write!(c, "clear {PAPER}\n");
    hint(&mut c, w, h);
    let _ = win.draw(c.as_bytes());
}

/// After a resize: paper over the new space and the old hint bar, keep the drawing.
fn grow(win: &Window, (ow, oh): (i32, i32), (w, h): (i32, i32)) {
    let mut c = Buf::<512>::new();
    let _ = write!(c, "rect 0 {} {w} {} {PAPER}\nrect {ow} 0 {} {h} {PAPER}\n", oh - HINT_H, (h - oh + HINT_H).max(HINT_H), (w - ow).max(0));
    hint(&mut c, w, h);
    let _ = win.draw(c.as_bytes());
}

fn main() -> i32 {
    let (mut w, mut h) = (480, 320);
    let win = match Window::create(w as u32, h as u32, "Sketch") {
        Ok(w) => w,
        Err(e) => {
            println!("sketch: no window: {e:?}");
            return 1;
        }
    };
    clear(&win, w, h);
    let mut ink = "7c8cff";
    let mut last: Option<(i32, i32)> = None;
    let mut cmds = Buf::<4000>::new();
    while let Some(event) = win.wait_event() {
        match event {
            Event::Close => return 0,
            Event::Key('c') => clear(&win, w, h),
            Event::Resize(nw, nh) => {
                grow(&win, (w, h), (nw, nh));
                (w, h) = (nw, nh);
            }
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
                    if py < h - HINT_H - 4 {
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
