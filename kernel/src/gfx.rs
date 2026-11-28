//! Pixels: surfaces (0xRRGGBB buffers in RAM), rectangles and text.
use alloc::vec;
use alloc::vec::Vec;

use font8x8::UnicodeFonts;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Rect {
        Rect { x, y, w, h }
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }

    pub fn intersect(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let (r, b) = (self.right().min(o.right()), self.bottom().min(o.bottom()));
        Rect::new(x, y, (r - x).max(0), (b - y).max(0))
    }

    pub fn union(&self, o: &Rect) -> Rect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Rect::new(x, y, self.right().max(o.right()) - x, self.bottom().max(o.bottom()) - y)
    }

    pub fn offset(&self, dx: i32, dy: i32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }
}

pub fn mix(a: u32, b: u32, t: u32) -> u32 {
    // t in 0..=255
    let ch = |s: u32| {
        let (ca, cb) = ((a >> s) & 0xff, (b >> s) & 0xff);
        ((ca * (255 - t.min(255)) + cb * t.min(255)) / 255) << s
    };
    ch(16) | ch(8) | ch(0)
}

/// Aevora's diamond, which the 8x8 font doesn't have.
const DIAMOND: [u8; 8] = [0x08, 0x1C, 0x3E, 0x7F, 0x3E, 0x1C, 0x08, 0x00];

pub fn glyph_rows(ch: char) -> [u8; 8] {
    if ch == '◆' {
        return DIAMOND;
    }
    font8x8::BASIC_FONTS
        .get(ch)
        .or_else(|| font8x8::LATIN_FONTS.get(ch))
        .or_else(|| font8x8::BOX_FONTS.get(ch))
        .unwrap_or_else(|| font8x8::BASIC_FONTS.get('?').unwrap())
}

/// A rectangle of pixels in RAM.
pub struct Surface {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

impl Surface {
    pub fn new(w: i32, h: i32, color: u32) -> Surface {
        let (w, h) = (w.max(1), h.max(1));
        Surface { w, h, px: vec![color; (w * h) as usize] }
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }

    #[inline]
    pub fn get(&self, x: i32, y: i32) -> u32 {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            self.px[(y * self.w + x) as usize]
        } else {
            0
        }
    }

    #[inline]
    pub fn put(&mut self, x: i32, y: i32, c: u32) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            self.px[(y * self.w + x) as usize] = c;
        }
    }

    /// Fill `r`, clipped to the surface and to `clip`.
    pub fn fill(&mut self, r: Rect, c: u32, clip: Rect) {
        let r = r.intersect(&clip).intersect(&self.bounds());
        for y in r.y..r.bottom() {
            let row = (y * self.w) as usize;
            self.px[row + r.x as usize..row + r.right() as usize].fill(c);
        }
    }

    /// Blend `c` over `r` with opacity `alpha` (0–255).
    pub fn shade(&mut self, r: Rect, c: u32, alpha: u32, clip: Rect) {
        let r = r.intersect(&clip).intersect(&self.bounds());
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                let i = (y * self.w + x) as usize;
                self.px[i] = mix(self.px[i], c, alpha);
            }
        }
    }

    /// Copy `src` (all of it) to (`x`, `y`), clipped.
    pub fn blit(&mut self, src: &Surface, x: i32, y: i32, clip: Rect) {
        let dst = Rect::new(x, y, src.w, src.h).intersect(&clip).intersect(&self.bounds());
        for yy in dst.y..dst.bottom() {
            let s = ((yy - y) * src.w + (dst.x - x)) as usize;
            let d = (yy * self.w + dst.x) as usize;
            self.px[d..d + dst.w as usize].copy_from_slice(&src.px[s..s + dst.w as usize]);
        }
    }

    /// Draw one character with the 8x8 font scaled by `scale`; `bg` fills the cell.
    pub fn glyph(&mut self, x: i32, y: i32, ch: char, fg: u32, bg: Option<u32>, scale: i32, clip: Rect) {
        let cell = Rect::new(x, y, 8 * scale, 8 * scale);
        let clip = clip.intersect(&self.bounds());
        if cell.intersect(&clip).is_empty() {
            return;
        }
        for (ry, bits) in glyph_rows(ch).iter().enumerate() {
            for rx in 0..8 {
                let c = if bits & (1 << rx) != 0 { Some(fg) } else { bg };
                if let Some(c) = c {
                    let r = Rect::new(x + rx * scale, y + ry as i32 * scale, scale, scale);
                    self.fill(r, c, clip);
                }
            }
        }
    }

    #[allow(dead_code)]
    pub fn text(&mut self, x: i32, y: i32, s: &str, fg: u32, scale: i32, clip: Rect) {
        for (i, ch) in s.chars().enumerate() {
            self.glyph(x + i as i32 * 8 * scale, y, ch, fg, None, scale, clip);
        }
    }

    /// A filled diamond (the Aevora mark) centred on (`cx`, `cy`).
    pub fn diamond(&mut self, cx: i32, cy: i32, r: i32, a: u32, b: u32, clip: Rect) {
        for dy in -r..=r {
            let half = r - dy.abs();
            for dx in -half..=half {
                let (x, y) = (cx + dx, cy + dy);
                if clip.contains(x, y) {
                    let t = (((x + y).rem_euclid(40)) * 6) as u32;
                    self.put(x, y, mix(a, b, t));
                }
            }
        }
    }
}
