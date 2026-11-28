//! The terminal: colored text that scrolls, drawn into a surface that the
//! window manager shows as the "Terminal" window. Everything printed with
//! `kprint!` also goes to the serial port.
use core::fmt::{self, Write};

use crate::font::{self, Face};
use crate::gfx::{Rect, Surface};
use crate::wm;

/// 0xRRGGBB colors, matching Aevora OS's default "Aurora" theme.
pub mod color {
    pub const TEXT: u32 = 0xeef0ff;
    pub const DIM: u32 = 0x9aa0c8;
    pub const ACCENT: u32 = 0x7c8cff;
    pub const GOOD: u32 = 0x3fd07a;
    pub const WARN: u32 = 0xfebc2e;
    pub const BAD: u32 = 0xff7b72;
    pub const PANEL: u32 = 0x12142a;
    pub const BORDER: u32 = 0x2c3166;
    pub const WALL: [u32; 4] = [0x0b1026, 0x3b2a8c, 0x0f6e8c, 0xc2407a];
}

/// JetBrains Mono at 16 px in a 10 × 21 px cell.
const FONT_SIZE: u16 = 16;
const CELL: i32 = 10;
const LINE: i32 = 21;
const GLYPH_TOP: i32 = 1;
const PAD: i32 = 12;

pub struct Console {
    pub surface: Surface,
    cols: i32,
    rows: i32,
    col: i32,
    row: i32,
    fg: u32,
    /// What changed since the window manager last looked (surface coordinates).
    dirty: Rect,
}

impl Console {
    /// A terminal that fills a `w` × `h` pixel area.
    pub fn new(w: i32, h: i32) -> Self {
        let (cols, rows) = Self::grid(w, h);
        Console { surface: Surface::new(w, h, color::PANEL), cols, rows, col: 0, row: 0, fg: color::TEXT, dirty: Rect::new(0, 0, w, h) }
    }

    fn grid(w: i32, h: i32) -> (i32, i32) {
        (((w - 2 * PAD) / CELL).max(10), ((h - 2 * PAD) / LINE).max(3))
    }

    /// Change the terminal's size, keeping what's on screen (the newest lines
    /// stay if it gets shorter).
    pub fn resize(&mut self, w: i32, h: i32) {
        let (cols, rows) = Self::grid(w, h);
        let mut next = Surface::new(w, h, color::PANEL);
        let shift = (self.row + 1 - rows).max(0);
        let mut old = core::mem::replace(&mut self.surface, Surface::new(1, 1, 0));
        // Move the kept lines up, then copy what fits.
        if shift > 0 {
            let start = (PAD * old.w) as usize;
            let by = (shift * LINE * old.w) as usize;
            let len = old.px.len() - start - by;
            old.px.copy_within(start + by..start + by + len, start);
        }
        let keep = Rect::new(0, 0, w.min(PAD + cols * CELL), h.min(PAD + rows * LINE));
        next.blit(&old, 0, 0, keep);
        self.surface = next;
        self.cols = cols;
        self.rows = rows;
        self.row = (self.row - shift).min(rows - 1);
        self.col = self.col.min(cols - 1);
        self.dirty = self.surface.bounds();
    }

    pub fn size(&self) -> (usize, usize) {
        (self.cols as usize, self.rows as usize)
    }

    pub fn take_dirty(&mut self) -> Rect {
        core::mem::take(&mut self.dirty)
    }

    fn touch(&mut self, r: Rect) {
        self.dirty = self.dirty.union(&r);
    }

    pub fn set_color(&mut self, rgb: u32) {
        self.fg = rgb;
    }

    pub fn clear(&mut self) {
        let all = self.surface.bounds();
        self.surface.fill(all, color::PANEL, all);
        self.col = 0;
        self.row = 0;
        self.touch(all);
    }

    /// Top-left of a text cell (the full line height, including spacing).
    fn cell_xy(&self, col: i32, row: i32) -> (i32, i32) {
        (PAD + col * CELL, PAD + row * LINE)
    }

    fn newline(&mut self) {
        self.col = 0;
        if self.row + 1 < self.rows {
            self.row += 1;
            return;
        }
        // Scroll the text area up by one line.
        let (_, y0) = self.cell_xy(0, 0);
        let w = self.surface.w as usize;
        let start = y0 as usize * w;
        let len = ((self.rows - 1) * LINE) as usize * w;
        self.surface.px.copy_within(start + LINE as usize * w..start + LINE as usize * w + len, start);
        let (_, ly) = self.cell_xy(0, self.rows - 1);
        let all = self.surface.bounds();
        self.surface.fill(Rect::new(0, ly, self.surface.w, LINE), color::PANEL, all);
        self.touch(all);
    }

    pub fn backspace(&mut self) {
        if self.col > 0 {
            self.col -= 1;
            let (x, y) = self.cell_xy(self.col, self.row);
            let r = Rect::new(x, y, CELL, LINE);
            let all = self.surface.bounds();
            self.surface.fill(r, color::PANEL, all);
            self.touch(r);
        }
    }

    fn put_char(&mut self, ch: char) {
        match ch {
            '\n' => self.newline(),
            '\r' => self.col = 0,
            c => {
                if self.col >= self.cols {
                    self.newline();
                }
                let (x, y) = self.cell_xy(self.col, self.row);
                let all = self.surface.bounds();
                let cell = Rect::new(x, y, CELL, LINE);
                self.surface.fill(cell, color::PANEL, all);
                font::draw_char(&mut self.surface, x, y + GLYPH_TOP, c, Face::Mono, FONT_SIZE, self.fg, cell);
                self.touch(cell);
                self.col += 1;
            }
        }
    }

    /// Draw (or erase) the text cursor at the current position.
    pub fn cursor(&mut self, visible: bool) {
        if self.col < self.cols {
            let (x, y) = self.cell_xy(self.col, self.row);
            let r = Rect::new(x, y + LINE - 3, CELL, 2);
            let all = self.surface.bounds();
            self.surface.fill(r, if visible { color::ACCENT } else { color::PANEL }, all);
            self.touch(r);
        }
    }
}

impl Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for ch in s.chars() {
            self.put_char(ch);
        }
        Ok(())
    }
}

/// Run `f` with the terminal, if there is a screen, then show the changes.
pub fn with<R>(f: impl FnOnce(&mut Console) -> R) -> Option<R> {
    wm::with_terminal(f)
}

#[doc(hidden)]
pub fn _print(args: fmt::Arguments) {
    crate::serial::_print(args);
    with(|c| {
        let _ = c.write_fmt(args);
    });
}

#[doc(hidden)]
pub fn _print_colored(rgb: u32, args: fmt::Arguments) {
    crate::serial::_print(args);
    with(|c| {
        c.set_color(rgb);
        let _ = c.write_fmt(args);
        c.set_color(color::TEXT);
    });
}

/// Print to the screen and the serial port.
#[macro_export]
macro_rules! kprint {
    ($($arg:tt)*) => ($crate::console::_print(format_args!($($arg)*)));
}
#[macro_export]
macro_rules! kprintln {
    () => ($crate::kprint!("\n"));
    ($($arg:tt)*) => ($crate::console::_print(format_args!("{}\n", format_args!($($arg)*))));
}
/// Print in a color: `kcolor!(color::GOOD, "ok")`.
#[macro_export]
macro_rules! kcolor {
    ($rgb:expr, $($arg:tt)*) => ($crate::console::_print_colored($rgb, format_args!($($arg)*)));
}
