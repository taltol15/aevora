//! Edit: a text editor in a window. Lists the files on the disk, opens one,
//! and saves with Ctrl+S. It is the one program with the files.write
//! permission (handle 6). While a file is open and unchanged, it checks the
//! disk every second, so edits that arrive through live sync show up here.
#![no_std]
#![no_main]
use core::fmt::Write;

use aevora_rt::gui::{self, Event, Window};
use aevora_rt::{handles, println, request, Buf};

const MAX: usize = 64 * 1024;
const MAX_FILES: usize = 64;
const BAR: i32 = 32;
const TOP: i32 = BAR + 6;
const CELL_W: i32 = 9;
const LINE_H: i32 = 20;
const LEFT: i32 = 12;

struct Editor {
    text: [u8; MAX],
    len: usize,
    cursor: usize,
    top: usize,
    hscroll: usize,
    name: [u8; 48],
    name_len: usize,
    dirty: bool,
    editing: bool,
    files: [[u8; 48]; MAX_FILES],
    file_lens: [usize; MAX_FILES],
    nfiles: usize,
    w: i32,
    h: i32,
    io: [u8; MAX + 512],
    req: [u8; MAX + 64],
    status: Buf<80>,
    last_check: u64,
}

static mut EDITOR: Editor = Editor {
    text: [0; MAX],
    len: 0,
    cursor: 0,
    top: 0,
    hscroll: 0,
    name: [0; 48],
    name_len: 0,
    dirty: false,
    editing: false,
    files: [[0; 48]; MAX_FILES],
    file_lens: [0; MAX_FILES],
    nfiles: 0,
    // All zeros, so the 200 KiB of buffers cost nothing in the program file.
    w: 0,
    h: 0,
    io: [0; MAX + 512],
    req: [0; MAX + 64],
    status: Buf::new(),
    last_check: 0,
};

impl Editor {
    fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..self.name_len]).unwrap_or("?")
    }

    fn say(&mut self, msg: &str) {
        self.status.clear();
        let _ = self.status.write_str(msg);
    }

    /// Ask the file service (read-write handle). Ok(range of the answer in `io`).
    fn ask(&mut self, q_len: usize) -> Result<(usize, usize), ()> {
        match request(handles::FILES_RW, &self.req[..q_len], &mut self.io) {
            Ok(n) if n > 0 && self.io[0] == 0 => Ok((1, n)),
            Ok(n) if n > 0 => {
                let msg = core::str::from_utf8(&self.io[1..n.min(60)]).unwrap_or("error");
                let mut b = Buf::<80>::new();
                let _ = write!(b, "error: {msg}");
                self.status = b;
                Err(())
            }
            _ => {
                self.say("the file service didn't answer");
                Err(())
            }
        }
    }

    fn set_req(&mut self, head: &str, body: &[u8]) -> usize {
        let h = head.as_bytes();
        self.req[..h.len()].copy_from_slice(h);
        self.req[h.len()..h.len() + body.len()].copy_from_slice(body);
        h.len() + body.len()
    }

    fn load_list(&mut self) {
        let n = self.set_req("list", &[]);
        let Ok((a, b)) = self.ask(n) else { return };
        self.nfiles = 0;
        let mut io = [0u8; 4096];
        let len = (b - a).min(io.len());
        io[..len].copy_from_slice(&self.io[a..a + len]);
        for line in core::str::from_utf8(&io[..len]).unwrap_or("").lines() {
            let name = line.split('\t').next().unwrap_or("");
            if !name.is_empty() && name.len() <= 47 && self.nfiles < MAX_FILES {
                self.files[self.nfiles][..name.len()].copy_from_slice(name.as_bytes());
                self.file_lens[self.nfiles] = name.len();
                self.nfiles += 1;
            }
        }
    }

    /// Read the open file from the disk. Returns false if it's gone.
    fn read_file(&mut self) -> Option<usize> {
        let mut head = Buf::<64>::new();
        let _ = write!(head, "read {}", self.name());
        let n = self.set_req(core::str::from_utf8(head.as_bytes()).unwrap_or(""), &[]);
        let (a, b) = self.ask(n).ok()?;
        let len = (b - a).min(MAX);
        Some(len).filter(|_| a <= b).map(|len| {
            self.req[..len].copy_from_slice(&self.io[a..a + len]);
            len
        })
    }

    fn open(&mut self, i: usize) {
        self.name_len = self.file_lens[i];
        self.name = self.files[i];
        if let Some(len) = self.read_file() {
            self.text[..len].copy_from_slice(&self.req[..len]);
            self.len = len;
            self.cursor = 0;
            self.top = 0;
            self.hscroll = 0;
            self.dirty = false;
            self.editing = true;
            self.say("Ctrl+S saves · Esc goes back to the files");
        }
    }

    fn new_file(&mut self) {
        self.load_list();
        for k in 1..1000 {
            let mut b = Buf::<48>::new();
            let _ = write!(b, "untitled-{k}.txt");
            let taken = (0..self.nfiles).any(|i| &self.files[i][..self.file_lens[i]] == b.as_bytes());
            if !taken {
                self.name_len = b.as_bytes().len();
                self.name[..self.name_len].copy_from_slice(b.as_bytes());
                break;
            }
        }
        self.len = 0;
        self.cursor = 0;
        self.top = 0;
        self.hscroll = 0;
        self.dirty = true;
        self.editing = true;
        self.say("a new file: type, then Ctrl+S to save");
    }

    fn save(&mut self) {
        if !self.editing {
            return;
        }
        let mut head = Buf::<64>::new();
        let _ = write!(head, "write {}\n", self.name());
        let hl = head.as_bytes().len();
        self.req[..hl].copy_from_slice(head.as_bytes());
        self.req[hl..hl + self.len].copy_from_slice(&self.text[..self.len]);
        if self.ask(hl + self.len).is_ok() {
            self.dirty = false;
            self.say("saved");
        }
    }

    // ── Text ────────────────────────────────────────────────────────────

    fn line_start(&self, i: usize) -> usize {
        self.text[..i].iter().rposition(|&b| b == b'\n').map_or(0, |p| p + 1)
    }

    fn line_end(&self, i: usize) -> usize {
        self.text[i..self.len].iter().position(|&b| b == b'\n').map_or(self.len, |p| i + p)
    }

    fn chars(&self, a: usize, b: usize) -> usize {
        self.text[a..b].iter().filter(|&&c| c & 0xC0 != 0x80).count()
    }

    /// Byte index `col` characters into the line starting at `start`.
    fn at_col(&self, start: usize, col: usize) -> usize {
        let end = self.line_end(start);
        let mut i = start;
        let mut c = 0;
        while i < end && c < col {
            i += 1;
            while i < end && self.text[i] & 0xC0 == 0x80 {
                i += 1;
            }
            c += 1;
        }
        i
    }

    fn insert(&mut self, s: &[u8]) {
        if self.len + s.len() > MAX {
            self.say("the file is full (64 KiB)");
            return;
        }
        self.text.copy_within(self.cursor..self.len, self.cursor + s.len());
        self.text[self.cursor..self.cursor + s.len()].copy_from_slice(s);
        self.len += s.len();
        self.cursor += s.len();
        self.dirty = true;
    }

    fn remove(&mut self, a: usize, b: usize) {
        self.text.copy_within(b..self.len, a);
        self.len -= b - a;
        self.cursor = a;
        self.dirty = true;
    }

    fn prev(&self, i: usize) -> usize {
        let mut j = i.saturating_sub(1);
        while j > 0 && self.text[j] & 0xC0 == 0x80 {
            j -= 1;
        }
        j
    }

    fn next(&self, i: usize) -> usize {
        let mut j = (i + 1).min(self.len);
        while j < self.len && self.text[j] & 0xC0 == 0x80 {
            j += 1;
        }
        j
    }

    fn key(&mut self, k: u8) {
        let start = self.line_start(self.cursor);
        let col = self.chars(start, self.cursor);
        match k {
            gui::ENTER => self.insert(b"\n"),
            gui::TAB => self.insert(b"    "),
            gui::BACKSPACE if self.cursor > 0 => {
                let p = self.prev(self.cursor);
                self.remove(p, self.cursor);
            }
            gui::DELETE if self.cursor < self.len => {
                let n = self.next(self.cursor);
                let c = self.cursor;
                self.remove(c, n);
            }
            gui::LEFT => self.cursor = self.prev(self.cursor),
            gui::RIGHT => self.cursor = self.next(self.cursor),
            gui::HOME => self.cursor = start,
            gui::END => self.cursor = self.line_end(self.cursor),
            gui::UP if start > 0 => {
                let prev_start = self.line_start(start - 1);
                self.cursor = self.at_col(prev_start, col);
            }
            gui::DOWN => {
                let end = self.line_end(self.cursor);
                if end < self.len {
                    self.cursor = self.at_col(end + 1, col);
                }
            }
            _ => {}
        }
    }

    fn rows(&self) -> usize {
        ((self.h - TOP - 8) / LINE_H).max(1) as usize
    }

    fn cols(&self) -> usize {
        ((self.w - 2 * LEFT) / CELL_W).max(4) as usize
    }

    /// Keep the cursor on screen.
    fn follow(&mut self) {
        let line = self.text[..self.cursor].iter().filter(|&&b| b == b'\n').count();
        let rows = self.rows();
        if line < self.top {
            self.top = line;
        } else if line >= self.top + rows {
            self.top = line + 1 - rows;
        }
        let col = self.chars(self.line_start(self.cursor), self.cursor);
        let cols = self.cols();
        if col < self.hscroll {
            self.hscroll = col;
        } else if col >= self.hscroll + cols {
            self.hscroll = col + 1 - cols;
        }
    }

    fn click_text(&mut self, x: i32, y: i32) {
        let row = self.top + ((y - TOP).max(0) / LINE_H) as usize;
        let col = self.hscroll + ((x - LEFT).max(0) / CELL_W) as usize;
        let mut start = 0;
        for _ in 0..row {
            let end = self.line_end(start);
            if end >= self.len {
                break;
            }
            start = end + 1;
        }
        self.cursor = self.at_col(start, col);
    }

    // ── Drawing ─────────────────────────────────────────────────────────

    fn draw(&mut self, win: &Window) {
        let mut c = Buf::<16384>::new();
        let (w, h) = (self.w, self.h);
        let _ = write!(c, "clear 12142a\nrect 0 0 {w} {BAR} 1a1d3a\n");
        for (x, label) in [(8, "Files"), (70, "New"), (124, "Save")] {
            let _ = write!(c, "rect {x} 5 {} 22 2c3166\nctext {} 10 eef0ff 1 {label}\n", if label == "Files" { 56 } else { 48 }, x + if label == "Files" { 28 } else { 24 });
        }
        let _ = write!(c, "text 186 11 9aa0c8 1 {}\n", core::str::from_utf8(self.status.as_bytes()).unwrap_or(""));
        if !self.editing {
            let _ = write!(c, "text {LEFT} {} 9aa0c8 2 Files on the disk: click one to open it, or New\n", TOP + 2);
            for i in 0..self.nfiles {
                let y = TOP + 34 + i as i32 * 26;
                if y > h - 20 {
                    break;
                }
                let name = core::str::from_utf8(&self.files[i][..self.file_lens[i]]).unwrap_or("?");
                let _ = write!(c, "text {} {y} eef0ff 2 {name}\n", LEFT + 8);
            }
            let _ = win.draw(c.as_bytes());
            let _ = win.draw(b"title Edit\n");
            return;
        }
        self.follow();
        let (rows, cols) = (self.rows(), self.cols());
        // Skip to the first visible line.
        let mut start = 0;
        let mut line = 0;
        while line < self.top {
            let end = self.line_end(start);
            if end >= self.len {
                break;
            }
            start = end + 1;
            line += 1;
        }
        for row in 0..rows {
            let end = self.line_end(start);
            let y = TOP + row as i32 * LINE_H;
            let text = core::str::from_utf8(&self.text[start..end]).unwrap_or("(not UTF-8)");
            let visible: Buf<1024> = {
                let mut b = Buf::new();
                for ch in text.chars().skip(self.hscroll).take(cols) {
                    let _ = b.write_char(if ch == '\t' { ' ' } else { ch });
                }
                b
            };
            if !visible.as_bytes().is_empty() {
                let _ = write!(c, "mtext {LEFT} {y} eef0ff {}\n", core::str::from_utf8(visible.as_bytes()).unwrap_or(""));
            }
            if (start..=end).contains(&self.cursor) {
                let col = self.chars(start, self.cursor).saturating_sub(self.hscroll);
                let _ = write!(c, "rect {} {} 2 18 7c8cff\n", LEFT + col as i32 * CELL_W, y + 1);
            }
            if end >= self.len {
                break;
            }
            start = end + 1;
        }
        let _ = win.draw(c.as_bytes());
        let mut t = Buf::<96>::new();
        let _ = write!(t, "title Edit — {}{}\n", self.name(), if self.dirty { " •" } else { "" });
        let _ = win.draw(t.as_bytes());
    }

    /// If the open file changed on the disk (e.g. from the cloud) and we have
    /// no unsaved changes, show the new version.
    fn check_disk(&mut self) -> bool {
        if !self.editing || self.dirty {
            return false;
        }
        match self.read_file() {
            Some(len) if self.req[..len] != self.text[..self.len] => {
                self.text[..len].copy_from_slice(&self.req[..len]);
                self.len = len;
                self.cursor = self.cursor.min(len);
                while self.cursor > 0 && self.cursor < self.len && self.text[self.cursor] & 0xC0 == 0x80 {
                    self.cursor -= 1;
                }
                self.say("updated: the file changed on the disk");
                true
            }
            _ => false,
        }
    }
}

fn main() -> i32 {
    let ed = unsafe { &mut *core::ptr::addr_of_mut!(EDITOR) };
    (ed.w, ed.h) = (640, 420);
    let win = match Window::create(ed.w as u32, ed.h as u32, "Edit") {
        Ok(w) => w,
        Err(e) => {
            println!("edit: no window: {e:?}");
            return 1;
        }
    };
    ed.load_list();
    ed.say("files.write: this program may change files");
    ed.draw(&win);
    loop {
        let mut redraw = false;
        while let Some(event) = win.poll_event() {
            redraw = true;
            match event {
                Event::Close => {
                    if ed.dirty {
                        ed.save();
                    }
                    return 0;
                }
                Event::Resize(w, h) => (ed.w, ed.h) = (w, h),
                Event::Click(x, y) if y < BAR => {
                    if (8..64).contains(&x) {
                        if ed.dirty {
                            ed.save();
                        }
                        ed.editing = false;
                        ed.load_list();
                        ed.say("");
                    } else if (70..118).contains(&x) {
                        ed.new_file();
                    } else if (124..172).contains(&x) {
                        ed.save();
                    }
                }
                Event::Click(x, y) if ed.editing => ed.click_text(x, y),
                Event::Click(_, y) => {
                    let i = (y - TOP - 34).max(-1) / 26;
                    if y >= TOP + 34 && (i as usize) < ed.nfiles {
                        ed.open(i as usize);
                    }
                }
                Event::Ctrl('s') => ed.save(),
                Event::Special(gui::ESCAPE) if ed.editing => {
                    if ed.dirty {
                        ed.save();
                    }
                    ed.editing = false;
                    ed.load_list();
                }
                Event::Special(k) if ed.editing => ed.key(k),
                Event::Key(ch) if ed.editing => {
                    let mut b = [0u8; 4];
                    ed.insert(ch.encode_utf8(&mut b).as_bytes());
                }
                _ => redraw = false,
            }
        }
        let now = aevora_rt::uptime_ms();
        if now >= ed.last_check + 1000 {
            ed.last_check = now;
            if ed.check_disk() {
                redraw = true;
            }
        }
        if redraw {
            ed.draw(&win);
        }
        aevora_rt::sleep_ms(30);
    }
}
aevora_rt::entry!(main);
