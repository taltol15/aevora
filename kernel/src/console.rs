//! The graphical console: the Aevora look drawn straight onto the framebuffer.
//! An aurora gradient wallpaper, a top bar with the diamond logo, and a text
//! panel with colored output that scrolls.
use core::fmt::{self, Write};

use font8x8::UnicodeFonts;
use spin::Mutex;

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

const SCALE: usize = 2;
/// Character cell: 16 px wide, 20 px tall (2 px of air above and below).
const CELL: usize = 8 * SCALE;
const LINE: usize = CELL + 4;
const GLYPH_TOP: usize = 2;
const BAR_H: usize = 44;
const MARGIN: usize = 24;
const PAD: usize = 14;

pub struct Framebuffer {
    pub ptr: *mut u8,
    pub width: usize,
    pub height: usize,
    pub pitch: usize,
    pub red_shift: u8,
    pub green_shift: u8,
    pub blue_shift: u8,
}

unsafe impl Send for Framebuffer {}

impl Framebuffer {
    #[inline]
    fn encode(&self, rgb: u32) -> u32 {
        let (r, g, b) = ((rgb >> 16) & 0xff, (rgb >> 8) & 0xff, rgb & 0xff);
        (r << self.red_shift) | (g << self.green_shift) | (b << self.blue_shift)
    }

    #[inline]
    fn put(&self, x: usize, y: usize, rgb: u32) {
        if x < self.width && y < self.height {
            unsafe { (self.ptr.add(y * self.pitch + x * 4) as *mut u32).write_volatile(self.encode(rgb)) };
        }
    }

    fn fill(&self, x: usize, y: usize, w: usize, h: usize, rgb: u32) {
        let px = self.encode(rgb);
        for yy in y..(y + h).min(self.height) {
            let row = unsafe { self.ptr.add(yy * self.pitch) as *mut u32 };
            for xx in x..(x + w).min(self.width) {
                unsafe { row.add(xx).write_volatile(px) };
            }
        }
    }
}

fn mix(a: u32, b: u32, t: u32) -> u32 {
    // t in 0..=255
    let ch = |s: u32| {
        let (ca, cb) = ((a >> s) & 0xff, (b >> s) & 0xff);
        ((ca * (255 - t) + cb * t) / 255) << s
    };
    ch(16) | ch(8) | ch(0)
}

pub struct Console {
    fb: Framebuffer,
    // Text panel, in pixels.
    px: usize,
    py: usize,
    pw: usize,
    ph: usize,
    cols: usize,
    rows: usize,
    col: usize,
    row: usize,
    fg: u32,
}

impl Console {
    pub fn new(fb: Framebuffer) -> Self {
        let px = MARGIN;
        let py = BAR_H + MARGIN;
        let pw = fb.width.saturating_sub(2 * MARGIN);
        let ph = fb.height.saturating_sub(py + MARGIN);
        let cols = (pw - 2 * PAD) / CELL;
        let rows = (ph - 2 * PAD) / LINE;
        let mut c = Console { fb, px, py, pw, ph, cols, rows, col: 0, row: 0, fg: color::TEXT };
        c.draw_chrome();
        c
    }

    pub fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    fn draw_chrome(&mut self) {
        let (w, h) = (self.fb.width, self.fb.height);
        // Wallpaper: vertical blend through the theme colors plus a soft glow.
        for y in 0..h {
            let t = (y * 255 / h.max(1)) as u32;
            let base = if t < 128 { mix(color::WALL[0], color::WALL[1], t * 2) } else { mix(color::WALL[1], color::WALL[2], (t - 128) * 2) };
            for x in 0..w {
                let dx = x as i64 - (w as i64 * 4 / 5);
                let dy = y as i64 - (h as i64 * 9 / 10);
                let d2 = (dx * dx + dy * dy) as u64;
                let r2 = (w as u64 * w as u64) / 9;
                let glow = if d2 < r2 { (180 - (d2 * 180 / r2)) as u32 } else { 0 };
                self.fb.put(x, y, mix(base, color::WALL[3], glow));
            }
        }
        // Top bar.
        self.fb.fill(0, 0, w, BAR_H, 0x0c0f22);
        self.fb.fill(0, BAR_H - 1, w, 1, color::BORDER);
        self.draw_diamond(26, BAR_H / 2, 11);
        self.draw_text_at(48, (BAR_H - CELL) / 2, "Aevora Kernel", color::TEXT);
        let version = concat!("v", env!("CARGO_PKG_VERSION"), " · x86_64");
        self.draw_text_at(48 + 14 * CELL, (BAR_H - CELL) / 2, version, color::DIM);
        // Text panel with an accent border.
        self.fb.fill(self.px - 1, self.py - 1, self.pw + 2, self.ph + 2, color::BORDER);
        self.fb.fill(self.px, self.py, self.pw, self.ph, color::PANEL);
    }

    fn draw_diamond(&self, cx: usize, cy: usize, r: usize) {
        for dy in 0..=2 * r {
            let y = cy + dy - r;
            let half = r - (dy as i64 - r as i64).unsigned_abs() as usize;
            for x in cx - half..=cx + half {
                let t = ((x + y) % 40 * 6) as u32;
                self.fb.put(x, y, mix(color::ACCENT, 0xc2a0ff, t.min(255)));
            }
        }
    }

    fn glyph(&self, x: usize, y: usize, ch: char, fg: u32, bg: Option<u32>) {
        /// Aevora's diamond, which the 8x8 font doesn't have.
        const DIAMOND: [u8; 8] = [0x08, 0x1C, 0x3E, 0x7F, 0x3E, 0x1C, 0x08, 0x00];
        let rows = if ch == '◆' { DIAMOND } else { font8x8::BASIC_FONTS
            .get(ch)
            .or_else(|| font8x8::LATIN_FONTS.get(ch))
            .or_else(|| font8x8::BOX_FONTS.get(ch))
            .unwrap_or_else(|| font8x8::BASIC_FONTS.get('?').unwrap()) };
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..8 {
                let on = bits & (1 << rx) != 0;
                let c = if on { Some(fg) } else { bg };
                if let Some(c) = c {
                    for sy in 0..SCALE {
                        for sx in 0..SCALE {
                            self.fb.put(x + rx * SCALE + sx, y + ry * SCALE + sy, c);
                        }
                    }
                }
            }
        }
    }

    fn draw_text_at(&self, x: usize, y: usize, s: &str, fg: u32) {
        for (i, ch) in s.chars().enumerate() {
            self.glyph(x + i * CELL, y, ch, fg, None);
        }
    }

    /// Update the right side of the top bar (e.g. the clock).
    pub fn status(&mut self, s: &str) {
        let width = 28 * CELL;
        let x = self.fb.width.saturating_sub(width + 20);
        self.fb.fill(x, 0, width, BAR_H - 1, 0x0c0f22);
        let tx = x + width - s.chars().count() * CELL;
        self.draw_text_at(tx, (BAR_H - CELL) / 2, s, color::DIM);
    }

    pub fn set_color(&mut self, rgb: u32) {
        self.fg = rgb;
    }

    pub fn clear(&mut self) {
        self.fb.fill(self.px, self.py, self.pw, self.ph, color::PANEL);
        self.col = 0;
        self.row = 0;
    }

    /// Top-left of a text cell (the full line height, including spacing).
    fn cell_xy(&self, col: usize, row: usize) -> (usize, usize) {
        (self.px + PAD + col * CELL, self.py + PAD + row * LINE)
    }

    fn newline(&mut self) {
        self.col = 0;
        if self.row + 1 < self.rows {
            self.row += 1;
            return;
        }
        // Scroll the text area up by one line.
        let (x0, y0) = self.cell_xy(0, 0);
        let line_bytes = self.cols * CELL * 4;
        for y in y0..y0 + (self.rows - 1) * LINE {
            unsafe {
                let dst = self.fb.ptr.add(y * self.fb.pitch + x0 * 4);
                let src = self.fb.ptr.add((y + LINE) * self.fb.pitch + x0 * 4);
                core::ptr::copy(src, dst, line_bytes);
            }
        }
        let (_, ly) = self.cell_xy(0, self.rows - 1);
        self.fb.fill(x0, ly, self.cols * CELL, LINE, color::PANEL);
    }

    pub fn backspace(&mut self) {
        if self.col > 0 {
            self.col -= 1;
            let (x, y) = self.cell_xy(self.col, self.row);
            self.fb.fill(x, y, CELL, LINE, color::PANEL);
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
                self.glyph(x, y + GLYPH_TOP, c, self.fg, Some(color::PANEL));
                self.col += 1;
            }
        }
    }

    /// Draw (or erase) the text cursor at the current position.
    pub fn cursor(&mut self, visible: bool) {
        if self.col < self.cols {
            let (x, y) = self.cell_xy(self.col, self.row);
            self.fb.fill(x, y + GLYPH_TOP + CELL, CELL, 2, if visible { color::ACCENT } else { color::PANEL });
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

pub static CONSOLE: Mutex<Option<Console>> = Mutex::new(None);

pub fn init(fb: Framebuffer) {
    *CONSOLE.lock() = Some(Console::new(fb));
}

/// Run `f` with the console, if there is a screen. Interrupts stay off meanwhile.
pub fn with<R>(f: impl FnOnce(&mut Console) -> R) -> Option<R> {
    x86_64::instructions::interrupts::without_interrupts(|| CONSOLE.lock().as_mut().map(f))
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
