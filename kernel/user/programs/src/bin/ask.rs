//! Ask: Aevora AI in a window (Ctrl+K, or Ask in the top bar). Type a
//! question, press Enter. Needs the `ai` permission (handle 7): the kernel's
//! AI service may open programs and write files for you, and says what it did.
#![no_std]
#![no_main]
use core::fmt::Write;

use aevora_rt::gui::{self, Event, Window};
use aevora_rt::{println, request, Buf};

const AI: u32 = 7;
const CELL_W: i32 = 9;
const LINE_H: i32 = 20;
const PAD: i32 = 14;
const INPUT_Y: i32 = 18;
const ANSWER_Y: i32 = 70;

struct State {
    input: Buf<512>,
    /// The question the answer belongs to.
    asked: Buf<512>,
    answer: [u8; 8192],
    answer_len: usize,
    error: bool,
    busy: bool,
    w: i32,
    h: i32,
}

static mut STATE: State = State { input: Buf::new(), asked: Buf::new(), answer: [0; 8192], answer_len: 0, error: false, busy: false, w: 0, h: 0 };

impl State {
    fn answer(&self) -> &str {
        core::str::from_utf8(&self.answer[..self.answer_len]).unwrap_or("")
    }

    fn draw(&self, win: &Window) {
        let mut c = Buf::<12288>::new();
        let (w, h) = (self.w, self.h);
        let cols = ((w - 2 * PAD) / CELL_W).max(10) as usize;
        let _ = write!(c, "clear 12142a\nrect 0 0 {w} 56 1a1d3a\nrect {PAD} {} {} 30 0f1124\n", INPUT_Y - 6, w - 2 * PAD);
        let input = core::str::from_utf8(self.input.as_bytes()).unwrap_or("");
        if input.is_empty() && !self.busy {
            let _ = write!(c, "text {} {} 6b70a0 2 Ask anything, or try: open the clock\n", PAD + 10, INPUT_Y - 1);
        } else {
            // Show the end of a long question.
            let shown: Buf<512> = {
                let mut b = Buf::new();
                let skip = input.chars().count().saturating_sub(cols - 3);
                for ch in input.chars().skip(skip) {
                    let _ = b.write_char(ch);
                }
                b
            };
            let text = core::str::from_utf8(shown.as_bytes()).unwrap_or("");
            let _ = write!(c, "mtext {} {INPUT_Y} eef0ff {text}\n", PAD + 10);
            if !self.busy {
                let _ = write!(c, "rect {} {} 2 18 7c8cff\n", PAD + 10 + text.chars().count() as i32 * CELL_W, INPUT_Y + 1);
            }
        }
        if self.busy {
            let _ = write!(c, "text {PAD} {} 9aa0c8 2 thinking…\n", ANSWER_Y);
        } else {
            // The question, then the answer, wrapped at word boundaries.
            let mut y = ANSWER_Y;
            let asked = core::str::from_utf8(self.asked.as_bytes()).unwrap_or("");
            if !asked.is_empty() && self.answer_len > 0 {
                let shown: Buf<512> = {
                    let mut b = Buf::new();
                    for ch in asked.chars().take(cols.saturating_sub(4)) {
                        let _ = b.write_char(ch);
                    }
                    b
                };
                let _ = write!(c, "mtext {PAD} {y} 9aa0c8 › {}\n", core::str::from_utf8(shown.as_bytes()).unwrap_or(""));
                y += LINE_H + 6;
            }
            for para in self.answer().lines() {
                let (color, para) = match para.strip_prefix("> ") {
                    Some(a) => ("3fd07a", a),
                    None => (if self.error { "ff7b72" } else { "eef0ff" }, para),
                };
                let mut line = Buf::<512>::new();
                let mut len = 0;
                if color == "3fd07a" {
                    let _ = line.write_str("✓");
                    len = 1;
                }
                for word in para.split(' ') {
                    let n = word.chars().count();
                    if len > 0 && len + 1 + n > cols {
                        let _ = write!(c, "mtext {PAD} {y} {color} {}\n", core::str::from_utf8(line.as_bytes()).unwrap_or(""));
                        y += LINE_H;
                        line.clear();
                        len = 0;
                    }
                    if len > 0 {
                        let _ = line.write_char(' ');
                        len += 1;
                    }
                    let _ = line.write_str(word);
                    len += n;
                }
                let _ = write!(c, "mtext {PAD} {y} {color} {}\n", core::str::from_utf8(line.as_bytes()).unwrap_or(""));
                y += LINE_H;
                if y > h - LINE_H {
                    break;
                }
            }
            let _ = write!(c, "text {PAD} {} 6b70a0 1 Enter asks · Esc clears · it can open programs and write files for you\n", h - 18);
        }
        let _ = win.draw(c.as_bytes());
    }

    fn ask(&mut self, win: &Window) {
        if self.input.as_bytes().is_empty() {
            return;
        }
        self.busy = true;
        self.draw(win);
        let mut q = [0u8; 512];
        let n = self.input.as_bytes().len();
        q[..n].copy_from_slice(self.input.as_bytes());
        match request(AI, &q[..n], &mut self.answer) {
            Ok(len) if len > 0 => {
                self.error = self.answer[0] != 0;
                self.answer.copy_within(1..len, 0);
                self.answer_len = len - 1;
            }
            _ => {
                self.error = true;
                let msg = b"Aevora AI isn't available to this program.";
                self.answer[..msg.len()].copy_from_slice(msg);
                self.answer_len = msg.len();
            }
        }
        self.asked = core::mem::take(&mut self.input);
        self.busy = false;
    }
}

fn main() -> i32 {
    let st = unsafe { &mut *core::ptr::addr_of_mut!(STATE) };
    (st.w, st.h) = (620, 330);
    let win = match Window::create(st.w as u32, st.h as u32, "Aevora AI") {
        Ok(w) => w,
        Err(e) => {
            println!("ask: no window: {e:?}");
            return 1;
        }
    };
    st.draw(&win);
    while let Some(event) = win.wait_event() {
        match event {
            Event::Close => return 0,
            Event::Resize(w, h) => (st.w, st.h) = (w, h),
            Event::Key(ch) => {
                let _ = st.input.write_char(ch);
            }
            Event::Special(gui::BACKSPACE) => {
                let s = core::str::from_utf8(st.input.as_bytes()).unwrap_or("");
                let keep = s.char_indices().last().map_or(0, |(i, _)| i);
                let mut b = Buf::<512>::new();
                let _ = b.write_str(&s[..keep]);
                st.input = b;
            }
            Event::Special(gui::ESCAPE) => {
                st.input.clear();
                st.asked.clear();
                st.answer_len = 0;
            }
            Event::Special(gui::ENTER) => st.ask(&win),
            _ => continue,
        }
        st.draw(&win);
    }
    0
}
aevora_rt::entry!(main);
