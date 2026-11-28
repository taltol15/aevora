//! Text with real fonts: anti-aliased glyphs rasterized by fontdue from two
//! fonts compiled into the kernel (see `kernel/fonts/` for their licenses):
//! Inter for the interface and JetBrains Mono for the terminal. Each glyph is
//! rasterized once per size and kept.
use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use fontdue::{Font, FontSettings, Metrics};
use spin::{Lazy, Mutex};

use crate::gfx::{mix, Rect, Surface};

static UI_FONT: &[u8] = include_bytes!("../fonts/Inter-Medium.otf");
static MONO_FONT: &[u8] = include_bytes!("../fonts/JetBrainsMono-Regular.ttf");

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Face {
    Ui,
    Mono,
}

struct Fonts {
    ui: Font,
    mono: Font,
}

static FONTS: Lazy<Fonts> = Lazy::new(|| {
    let load = |bytes| Font::from_bytes(bytes, FontSettings { scale: 32.0, ..FontSettings::default() }).expect("bundled font");
    Fonts { ui: load(UI_FONT), mono: load(MONO_FONT) }
});

struct Glyph {
    m: Metrics,
    coverage: Vec<u8>,
    /// Not in the font: draw the 8x8 fallback instead.
    missing: bool,
}

static CACHE: Mutex<BTreeMap<(Face, char, u16), Glyph>> = Mutex::new(BTreeMap::new());

fn font(face: Face) -> &'static Font {
    match face {
        Face::Ui => &FONTS.ui,
        Face::Mono => &FONTS.mono,
    }
}

/// Round to the nearest integer (no `f32::round` without std).
fn round(v: f32) -> i32 {
    if v >= 0.0 {
        (v + 0.5) as i32
    } else {
        (v - 0.5) as i32
    }
}

/// Parse the fonts now (at boot) rather than at the first character.
pub fn init() {
    Lazy::force(&FONTS);
}

fn with_glyph<R>(face: Face, ch: char, size: u16, f: impl FnOnce(&Glyph) -> R) -> R {
    let mut cache = CACHE.lock();
    let g = cache.entry((face, ch, size)).or_insert_with(|| {
        let font = font(face);
        let missing = font.lookup_glyph_index(ch) == 0 && ch != ' ';
        let (m, coverage) = font.rasterize(ch, size as f32);
        Glyph { m, coverage, missing }
    });
    f(g)
}

/// Distance from the top of a line to the baseline.
pub fn ascent(face: Face, size: u16) -> i32 {
    font(face).horizontal_line_metrics(size as f32).map_or(size as i32, |m| round(m.ascent))
}

/// A comfortable line height for `size`.
pub fn line_height(size: u16) -> i32 {
    (size as i32 * 5 + 3) / 4
}

pub fn advance(face: Face, ch: char, size: u16) -> i32 {
    with_glyph(face, ch, size, |g| if g.missing { size as i32 * 6 / 10 } else { round(g.m.advance_width) })
}

pub fn width(face: Face, s: &str, size: u16) -> i32 {
    s.chars().map(|c| advance(face, c, size)).sum()
}

/// Draw one character with the top of its line at `y`; returns its advance.
pub fn draw_char(surface: &mut Surface, x: i32, y: i32, ch: char, face: Face, size: u16, fg: u32, clip: Rect) -> i32 {
    let base = y + ascent(face, size);
    with_glyph(face, ch, size, |g| {
        if g.missing {
            // Symbols the font doesn't have (e.g. ◆): the built-in 8x8 font.
            let scale = (size as i32 / 8).max(1);
            surface.glyph(x, base - 7 * scale, ch, fg, None, scale, clip);
            return size as i32 * 6 / 10;
        }
        let (gx, gy) = (x + g.m.xmin, base - g.m.height as i32 - g.m.ymin);
        let area = Rect::new(gx, gy, g.m.width as i32, g.m.height as i32).intersect(&clip).intersect(&surface.bounds());
        for yy in area.y..area.bottom() {
            for xx in area.x..area.right() {
                let a = g.coverage[((yy - gy) * g.m.width as i32 + (xx - gx)) as usize];
                if a != 0 {
                    let i = (yy * surface.w + xx) as usize;
                    surface.px[i] = mix(surface.px[i], fg, a as u32);
                }
            }
        }
        round(g.m.advance_width)
    })
}

/// Draw a string with the top of its line at `y`; returns its width.
pub fn draw(surface: &mut Surface, x: i32, y: i32, s: &str, face: Face, size: u16, fg: u32, clip: Rect) -> i32 {
    let mut cx = x;
    for ch in s.chars() {
        cx += draw_char(surface, cx, y, ch, face, size, fg, clip);
    }
    cx - x
}

/// The text size for the draw protocol's SCALE (1–6).
pub fn size_for_scale(scale: i32) -> u16 {
    [12, 16, 22, 30, 40, 52][(scale.clamp(1, 6) - 1) as usize]
}
