//! The window manager and compositor.
//!
//! Everything on screen is composed in a back buffer in RAM (wallpaper,
//! windows back to front, the top bar, the mouse pointer) and only the
//! changed area is copied to the framebuffer.
//!
//! Windows belong to either the kernel (the Terminal, where the shell runs)
//! or a user program. A program asks the **window service** for a window and
//! gets back a capability: a write handle to a private draw channel. Only the
//! holder of that handle can draw in that window, and the program's keyboard
//! and mouse events come back on a channel the program gave the service. When
//! a program ends, its handle goes away and so does its window.
//!
//! Draw commands are lines of text, many per message:
//!
//! ```text
//! clear RRGGBB
//! rect X Y W H RRGGBB
//! text X Y RRGGBB SCALE some text
//! title some title
//! ```
//!
//! Events sent to programs: `key <char>` (or `key enter`, `key backspace`, …),
//! `click X Y`, `drag X Y`, `close`.
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use spin::Mutex;

use crate::cap::{CapSpace, Capability, Channel, Handle, Object, Rights};
use crate::console::{color, Console};
use crate::font::{self, Face};
use crate::gfx::{mix, Rect, Surface};
use crate::keyboard::Key;
use crate::mouse;

pub const BAR_H: i32 = 40;
const TITLE_H: i32 = 30;
const MAX_APP_W: i32 = 1200;
const MAX_APP_H: i32 = 720;
const MIN_W: i32 = 160;
const MIN_H: i32 = 90;
/// The corner you drag to resize a window.
const GRIP: i32 = 16;
const UI_SIZE: u16 = 15;
/// The grid of the `mtext` command.
pub const MONO_W: i32 = 9;
pub const MONO_H: i32 = 20;
const TERMINAL_ID: u32 = 1;
/// Programs in the top bar's launcher.
const LAUNCHERS: [&str; 5] = ["Terminal", "Ask", "Edit", "Clock", "Sketch"];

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

/// The window service's request channel. Request: `create W H title`, sent
/// with a transferred handle (write + transfer) to the program's event channel.
/// Reply, on that channel: `window <id>` with a write handle to the draw channel.
pub static WINDOWS: spin::Lazy<Arc<Channel>> = spin::Lazy::new(|| Channel::new("windows", 16));

enum Content {
    Terminal,
    App { surface: Surface, draw: Arc<Channel>, draw_h: Handle, events_h: Handle },
}

struct Window {
    id: u32,
    title: String,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    content: Content,
}

impl Window {
    /// Everything the window covers, shadow excluded.
    fn frame(&self) -> Rect {
        Rect::new(self.x - 1, self.y - TITLE_H - 1, self.w + 2, self.h + TITLE_H + 2)
    }
    fn with_shadow(&self) -> Rect {
        let f = self.frame();
        Rect::new(f.x, f.y, f.w + 8, f.h + 8)
    }
    fn title_bar(&self) -> Rect {
        Rect::new(self.x, self.y - TITLE_H, self.w, TITLE_H)
    }
    fn content(&self) -> Rect {
        Rect::new(self.x, self.y, self.w, self.h)
    }
    fn close_button(&self) -> Option<Rect> {
        matches!(self.content, Content::App { .. }).then(|| Rect::new(self.x + self.w - 26, self.y - TITLE_H + 7, 16, 16))
    }
    fn grip(&self) -> Rect {
        Rect::new(self.x + self.w - GRIP, self.y + self.h - GRIP, GRIP, GRIP)
    }
}

pub struct Wm {
    fb: Framebuffer,
    screen: Surface,
    wall: Surface,
    term: Console,
    windows: Vec<Window>,
    focus: u32,
    damage: Rect,
    pointer: (i32, i32),
    status: String,
    drag: Option<(u32, i32, i32)>,
    /// Resizing: window, pointer at the start, size at the start, the outline so far.
    resize: Option<(u32, (i32, i32), (i32, i32), Rect)>,
    pressing: Option<u32>,
    left_was_down: bool,
    decoder: mouse::Decoder,
    caps: CapSpace,
    requests: Handle,
    next_id: u32,
    /// A program to start on the next step (from a shortcut).
    pending_launch: Option<&'static str>,
}

static WM: Mutex<Option<Wm>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Wm) -> R) -> Option<R> {
    x86_64::instructions::interrupts::without_interrupts(|| WM.lock().as_mut().map(f))
}

/// For the panic handler: the lock may be held by the code that panicked.
pub unsafe fn force_unlock() {
    WM.force_unlock();
}

pub fn init(fb: Framebuffer) {
    let (w, h) = (fb.width as i32, fb.height as i32);
    let mut wall = Surface::new(w, h, 0);
    paint_wallpaper(&mut wall);
    let term_w = (w - 80).min(1240);
    let term_h = h - BAR_H - TITLE_H - 40;
    let mut caps = CapSpace::new();
    let requests = caps.insert(Capability { object: Object::Channel(WINDOWS.clone()), rights: Rights::READ });
    let terminal = Window { id: TERMINAL_ID, title: "Terminal".into(), x: (w - term_w) / 2, y: BAR_H + TITLE_H + 16, w: term_w, h: term_h, content: Content::Terminal };
    let mut wm = Wm {
        fb,
        screen: Surface::new(w, h, 0),
        wall,
        term: Console::new(term_w, term_h),
        windows: alloc::vec![terminal],
        focus: TERMINAL_ID,
        damage: Rect::new(0, 0, w, h),
        pointer: (w / 2, h / 2),
        status: String::new(),
        drag: None,
        resize: None,
        pressing: None,
        left_was_down: false,
        decoder: mouse::Decoder::default(),
        caps,
        requests,
        next_id: TERMINAL_ID + 1,
        pending_launch: None,
    };
    wm.term.take_dirty();
    wm.flush();
    *WM.lock() = Some(wm);
}

fn paint_wallpaper(s: &mut Surface) {
    let (w, h) = (s.w as i64, s.h as i64);
    for y in 0..h {
        let t = (y * 255 / h.max(1)) as u32;
        let base = if t < 128 { mix(color::WALL[0], color::WALL[1], t * 2) } else { mix(color::WALL[1], color::WALL[2], (t - 128) * 2) };
        for x in 0..w {
            let (dx, dy) = (x - w * 4 / 5, y - h * 9 / 10);
            let d2 = (dx * dx + dy * dy) as u64;
            let r2 = (w as u64 * w as u64) / 9;
            let glow = if d2 < r2 { (180 - (d2 * 180 / r2)) as u32 } else { 0 };
            s.put(x as i32, y as i32, mix(base, color::WALL[3], glow));
        }
    }
}

/// The mouse pointer: '#' outline, '.' fill.
const POINTER: [&str; 17] = [
    "#", "##", "#.#", "#..#", "#...#", "#....#", "#.....#", "#......#", "#.......#", "#........#", "#.....####", "#..#..#",
    "#.# #..#", "##  #..#", "#    #..#", "     #..#", "      ##",
];

impl Wm {
    fn screen_rect(&self) -> Rect {
        Rect::new(0, 0, self.screen.w, self.screen.h)
    }

    fn damage(&mut self, r: Rect) {
        self.damage = self.damage.union(&r);
    }

    fn pointer_rect(&self) -> Rect {
        Rect::new(self.pointer.0, self.pointer.1, 11, 17)
    }

    fn launcher_rects(&self) -> Vec<Rect> {
        let mut x = 120;
        LAUNCHERS
            .iter()
            .map(|name| {
                let r = Rect::new(x, 7, font::width(Face::Ui, name, UI_SIZE) + 24, BAR_H - 14);
                x += r.w + 8;
                r
            })
            .collect()
    }

    fn draw_window(&mut self, i: usize, clip: Rect) {
        let focused = self.windows[i].id == self.focus;
        let (frame, title_bar, content) = (self.windows[i].frame(), self.windows[i].title_bar(), self.windows[i].content());
        let close = self.windows[i].close_button();
        let s = &mut self.screen;
        s.shade(frame.offset(6, 6), 0x000000, 70, clip);
        s.fill(frame, if focused { color::ACCENT } else { color::BORDER }, clip);
        s.fill(title_bar, if focused { 0x262b5e } else { 0x181b38 }, clip);
        s.diamond(title_bar.x + 16, title_bar.y + TITLE_H / 2, 6, color::ACCENT, 0xc2a0ff, clip);
        let title_clip = clip.intersect(&Rect::new(title_bar.x, title_bar.y, title_bar.w - 36, TITLE_H));
        font::draw(s, title_bar.x + 30, title_bar.y + 6, &self.windows[i].title, Face::Ui, UI_SIZE, if focused { color::TEXT } else { color::DIM }, title_clip);
        if let Some(c) = close {
            s.fill(c, if focused { 0xff6b6b } else { 0x4a4f7a }, clip);
            font::draw(s, c.x + 3, c.y - 2, "×", Face::Ui, 16, 0xffffff, clip);
        }
        match &self.windows[i].content {
            Content::Terminal => s.blit(&self.term.surface, content.x, content.y, clip),
            Content::App { surface, .. } => s.blit(surface, content.x, content.y, clip),
        }
        // The resize grip: three short diagonal lines in the corner.
        let g = self.windows[i].grip();
        for k in 0..3 {
            for t in 0..(4 + 4 * k) {
                let (x, y) = (g.right() - 3 - t, g.bottom() - 3 - (4 + 4 * k) + t);
                if clip.contains(x, y) {
                    s.put(x, y, color::DIM);
                }
            }
        }
    }

    fn draw_bar(&mut self, clip: Rect) {
        let w = self.screen.w;
        let launchers = self.launcher_rects();
        let s = &mut self.screen;
        let bar = Rect::new(0, 0, w, BAR_H);
        if bar.intersect(&clip).is_empty() {
            return;
        }
        s.fill(bar, 0x0c0f22, clip);
        s.fill(Rect::new(0, BAR_H - 1, w, 1), color::BORDER, clip);
        s.diamond(22, BAR_H / 2, 10, color::ACCENT, 0xc2a0ff, clip);
        font::draw(s, 40, 9, "Aevora", Face::Ui, 17, color::TEXT, clip);
        for (r, name) in launchers.iter().zip(LAUNCHERS) {
            s.fill(*r, if name == "Ask" { 0x5a68e8 } else { 0x1d2148 }, clip);
            font::draw(s, r.x + 12, r.y + 5, name, Face::Ui, UI_SIZE, color::TEXT, clip);
        }
        let status_w = font::width(Face::Ui, &self.status, UI_SIZE);
        font::draw(s, w - status_w - 20, 11, &self.status, Face::Ui, UI_SIZE, color::DIM, clip);
    }

    fn draw_outline(&mut self, r: Rect, clip: Rect) {
        let s = &mut self.screen;
        for edge in [Rect::new(r.x, r.y, r.w, 2), Rect::new(r.x, r.bottom() - 2, r.w, 2), Rect::new(r.x, r.y, 2, r.h), Rect::new(r.right() - 2, r.y, 2, r.h)] {
            s.fill(edge, color::ACCENT, clip);
        }
    }

    fn draw_pointer(&mut self, clip: Rect) {
        let (px, py) = self.pointer;
        for (dy, row) in POINTER.iter().enumerate() {
            for (dx, c) in row.chars().enumerate() {
                let (x, y) = (px + dx as i32, py + dy as i32);
                if clip.contains(x, y) {
                    match c {
                        '#' => self.screen.put(x, y, 0x0b1026),
                        '.' => self.screen.put(x, y, 0xffffff),
                        _ => {}
                    }
                }
            }
        }
    }

    /// Recompose the damaged area and copy it to the screen.
    fn flush(&mut self) {
        let clip = self.damage.intersect(&self.screen_rect());
        self.damage = Rect::default();
        if clip.is_empty() {
            return;
        }
        self.screen.blit(&self.wall, 0, 0, clip);
        for i in 0..self.windows.len() {
            if !self.windows[i].with_shadow().intersect(&clip).is_empty() {
                self.draw_window(i, clip);
            }
        }
        if let Some((_, _, _, outline)) = self.resize {
            self.draw_outline(outline, clip);
        }
        self.draw_bar(clip);
        self.draw_pointer(clip);
        self.present(clip);
    }

    fn present(&self, r: Rect) {
        let fb = &self.fb;
        let native = fb.red_shift == 16 && fb.green_shift == 8 && fb.blue_shift == 0;
        for y in r.y..r.bottom() {
            let src = &self.screen.px[(y * self.screen.w + r.x) as usize..(y * self.screen.w + r.right()) as usize];
            let dst = unsafe { fb.ptr.add(y as usize * fb.pitch + r.x as usize * 4) as *mut u32 };
            if native {
                unsafe { core::ptr::copy_nonoverlapping(src.as_ptr(), dst, src.len()) };
            } else {
                for (i, &rgb) in src.iter().enumerate() {
                    let (cr, cg, cb) = ((rgb >> 16) & 0xff, (rgb >> 8) & 0xff, rgb & 0xff);
                    let v = (cr << fb.red_shift) | (cg << fb.green_shift) | (cb << fb.blue_shift);
                    unsafe { dst.add(i).write_volatile(v) };
                }
            }
        }
    }

    fn index(&self, id: u32) -> Option<usize> {
        self.windows.iter().position(|w| w.id == id)
    }

    fn raise(&mut self, id: u32) {
        if let Some(i) = self.index(id) {
            let w = self.windows.remove(i);
            self.damage(w.with_shadow());
            self.windows.push(w);
        }
        if self.focus != id {
            if let Some(i) = self.index(self.focus) {
                let r = self.windows[i].frame();
                self.damage(r);
            }
            self.focus = id;
        }
    }

    fn send_event(&mut self, id: u32, event: &str) {
        if let Some(i) = self.index(id) {
            if let Content::App { events_h, .. } = self.windows[i].content {
                let _ = self.caps.send(events_h, event.as_bytes(), &[]);
            }
        }
    }

    fn remove(&mut self, id: u32) {
        let Some(i) = self.index(id) else { return };
        let w = self.windows.remove(i);
        self.damage(w.with_shadow());
        if let Content::App { draw_h, events_h, .. } = w.content {
            let _ = self.caps.close(draw_h);
            let _ = self.caps.close(events_h);
        }
        if self.focus == id {
            self.focus = self.windows.last().map_or(TERMINAL_ID, |w| w.id);
            if let Some(w) = self.windows.last() {
                let r = w.frame();
                self.damage(r);
            }
        }
    }

    /// A left-button press at (x, y). Returns a program to launch, if any.
    fn press(&mut self, x: i32, y: i32) -> Option<&'static str> {
        if y < BAR_H {
            let hit = self.launcher_rects().iter().position(|r| r.contains(x, y))?;
            return match LAUNCHERS[hit] {
                "Terminal" => {
                    self.raise(TERMINAL_ID);
                    None
                }
                "Ask" => Some("ask"),
                "Edit" => Some("edit"),
                "Clock" => Some("clock"),
                _ => Some("sketch"),
            };
        }
        let i = self.windows.iter().rposition(|w| w.frame().contains(x, y))?;
        let (id, title_bar, content, close) = (self.windows[i].id, self.windows[i].title_bar(), self.windows[i].content(), self.windows[i].close_button());
        let (grip, size) = (self.windows[i].grip(), (self.windows[i].w, self.windows[i].h));
        self.raise(id);
        if grip.contains(x, y) {
            self.resize = Some((id, (x, y), size, self.windows[self.windows.len() - 1].frame()));
        } else if close.is_some_and(|c| c.contains(x, y)) {
            self.send_event(id, "close");
            self.remove(id);
        } else if title_bar.contains(x, y) {
            self.drag = Some((id, x - content.x, y - content.y));
        } else if content.contains(x, y) && id != TERMINAL_ID {
            self.send_event(id, &alloc::format!("click {} {}", x - content.x, y - content.y));
            self.pressing = Some(id);
        }
        None
    }

    fn max_size(&self) -> (i32, i32) {
        (MAX_APP_W.min(self.screen.w - 20), MAX_APP_H.min(self.screen.h - BAR_H - TITLE_H - 10))
    }

    fn pointer_moved(&mut self, x: i32, y: i32) {
        if let Some((id, start, (w0, h0), old)) = self.resize {
            if let Some(i) = self.index(id) {
                let (mw, mh) = self.max_size();
                let w = (w0 + x - start.0).clamp(MIN_W, mw);
                let h = (h0 + y - start.1).clamp(MIN_H, mh);
                let win = &self.windows[i];
                let outline = Rect::new(win.x - 1, win.y - TITLE_H - 1, w + 2, h + TITLE_H + 2);
                self.resize = Some((id, start, (w0, h0), outline));
                self.damage(old);
                self.damage(outline);
            }
        } else if let Some((id, ox, oy)) = self.drag {
            if let Some(i) = self.index(id) {
                let before = self.windows[i].with_shadow();
                let w = &mut self.windows[i];
                w.x = x - ox;
                w.y = (y - oy).max(BAR_H + TITLE_H);
                let after = w.with_shadow();
                self.damage(before);
                self.damage(after);
            }
        } else if let Some(id) = self.pressing {
            if let Some(i) = self.index(id) {
                let c = self.windows[i].content();
                self.send_event(id, &alloc::format!("drag {} {}", x - c.x, y - c.y));
            }
        }
    }

    fn on_packet(&mut self, p: mouse::Packet) -> Option<&'static str> {
        let old = self.pointer_rect();
        let (w, h) = (self.screen.w, self.screen.h);
        self.pointer = ((self.pointer.0 + p.dx).clamp(0, w - 1), (self.pointer.1 + p.dy).clamp(0, h - 1));
        let new = self.pointer_rect();
        self.damage(old);
        self.damage(new);
        let (x, y) = self.pointer;
        let mut launch = None;
        if p.left && !self.left_was_down {
            launch = self.press(x, y);
        } else if p.left && (p.dx != 0 || p.dy != 0) {
            self.pointer_moved(x, y);
        } else if !p.left {
            if let Some((id, _, _, outline)) = self.resize.take() {
                self.damage(outline);
                self.apply_resize(id, outline.w - 2, outline.h - TITLE_H - 2);
            }
            self.drag = None;
            self.pressing = None;
        }
        self.left_was_down = p.left;
        launch
    }

    /// Give a window a new content size, keeping what it showed.
    fn apply_resize(&mut self, id: u32, w: i32, h: i32) {
        let Some(i) = self.index(id) else { return };
        if (self.windows[i].w, self.windows[i].h) == (w, h) {
            return;
        }
        let before = self.windows[i].with_shadow();
        self.damage(before);
        match &mut self.windows[i].content {
            Content::Terminal => self.term.resize(w, h),
            Content::App { surface, .. } => {
                let mut next = Surface::new(w, h, color::PANEL);
                let all = next.bounds();
                next.blit(surface, 0, 0, all);
                *surface = next;
            }
        }
        self.windows[i].w = w;
        self.windows[i].h = h;
        self.term.take_dirty();
        let after = self.windows[i].with_shadow();
        self.damage(after);
        self.send_event(id, &alloc::format!("resize {w} {h}"));
    }

    // ── The window service ─────────────────────────────────────────────

    fn serve_requests(&mut self) {
        for _ in 0..4 {
            let Ok((data, handles)) = self.caps.recv(self.requests) else { return };
            let Some(&events_h) = handles.first() else { continue };
            for &h in &handles[1..] {
                let _ = self.caps.close(h);
            }
            let text = String::from_utf8_lossy(&data).into_owned();
            let mut parts = text.splitn(4, ' ');
            let (cmd, w, h) = (parts.next(), parts.next().and_then(|v| v.parse::<i32>().ok()), parts.next().and_then(|v| v.parse::<i32>().ok()));
            let title: String = parts.next().unwrap_or("Untitled").chars().take(40).collect();
            let (Some("create"), Some(w), Some(h)) = (cmd, w, h) else {
                let _ = self.caps.send(events_h, b"error: create W H title", &[]);
                let _ = self.caps.close(events_h);
                continue;
            };
            let (w, h) = (w.clamp(64, MAX_APP_W.min(self.screen.w - 40)), h.clamp(48, MAX_APP_H.min(self.screen.h - BAR_H - TITLE_H - 20)));
            let draw = Channel::new("window", 64);
            let draw_h = self.caps.insert(Capability { object: Object::Channel(draw.clone()), rights: Rights::READ });
            let give = self.caps.insert(Capability { object: Object::Channel(draw.clone()), rights: Rights::WRITE | Rights::TRANSFER });
            let id = self.next_id;
            self.next_id += 1;
            if self.caps.send(events_h, alloc::format!("window {id}").as_bytes(), &[give]).is_err() {
                let _ = self.caps.close(give);
                let _ = self.caps.close(draw_h);
                let _ = self.caps.close(events_h);
                continue;
            }
            let n = self.windows.len() as i32;
            let x = (self.screen.w - w - 60 - 30 * (n % 5)).max(20);
            let y = BAR_H + TITLE_H + 40 + 30 * (n % 5);
            let win = Window { id, title, x, y, w, h, content: Content::App { surface: Surface::new(w, h, color::PANEL), draw, draw_h, events_h } };
            self.damage(win.with_shadow());
            self.windows.push(win);
            self.raise(id);
        }
    }

    /// Apply draw commands that programs sent; drop windows whose program is gone.
    fn serve_windows(&mut self) {
        let mut gone = Vec::new();
        for i in 0..self.windows.len() {
            let Content::App { draw, draw_h, .. } = &self.windows[i].content else { continue };
            let (draw_h, alive) = (*draw_h, Arc::strong_count(draw) > 2 || draw.pending() > 0);
            if !alive {
                gone.push(self.windows[i].id);
                continue;
            }
            for _ in 0..16 {
                let Ok((msg, handles)) = self.caps.recv(draw_h) else { break };
                for h in handles {
                    let _ = self.caps.close(h);
                }
                let text = String::from_utf8_lossy(&msg).into_owned();
                let changed = self.apply(i, &text);
                let content = self.windows[i].content();
                let title = self.windows[i].title_bar();
                if let Some(r) = changed {
                    self.damage(r.offset(content.x, content.y));
                }
                if text.lines().any(|l| l.starts_with("title ")) {
                    self.damage(title);
                }
            }
        }
        for id in gone {
            self.remove(id);
        }
    }

    /// Run draw commands on window `i`. Returns the changed area (window coordinates).
    fn apply(&mut self, i: usize, cmds: &str) -> Option<Rect> {
        let mut changed = Rect::default();
        let win = &mut self.windows[i];
        let Content::App { surface, .. } = &mut win.content else { return None };
        let all = surface.bounds();
        for line in cmds.lines() {
            let (op, rest) = line.split_once(' ').unwrap_or((line, ""));
            let toks: Vec<&str> = rest.split(' ').collect();
            let num = |k: usize| toks.get(k).and_then(|v| v.parse::<i32>().ok());
            let hex = |k: usize| toks.get(k).and_then(|v| u32::from_str_radix(v, 16).ok());
            match op {
                "clear" => {
                    if let Some(c) = hex(0) {
                        surface.fill(all, c, all);
                        changed = all;
                    }
                }
                "rect" => {
                    if let (Some(x), Some(y), Some(w), Some(h), Some(c)) = (num(0), num(1), num(2), num(3), hex(4)) {
                        let r = Rect::new(x, y, w, h).intersect(&all);
                        surface.fill(r, c, all);
                        changed = changed.union(&r);
                    }
                }
                "text" | "ctext" => {
                    if let (Some(x), Some(y), Some(c), Some(scale)) = (num(0), num(1), hex(2), num(3)) {
                        let size = font::size_for_scale(scale);
                        let s: String = rest.splitn(5, ' ').nth(4).unwrap_or("").chars().take(200).collect();
                        let width = font::width(Face::Ui, &s, size);
                        // ctext: centred on x.
                        let x = if op == "ctext" { x - width / 2 } else { x };
                        font::draw(surface, x, y, &s, Face::Ui, size, c, all);
                        let r = Rect::new(x, y, width + 2, font::line_height(size)).intersect(&all);
                        changed = changed.union(&r);
                    }
                }
                "mtext" => {
                    // Monospace on a fixed 9 × 20 px grid, so programs can place a cursor.
                    if let (Some(x), Some(y), Some(c)) = (num(0), num(1), hex(2)) {
                        let s = rest.splitn(4, ' ').nth(3).unwrap_or("");
                        let mut n = 0;
                        for (i, ch) in s.chars().take(400).enumerate() {
                            let cell = Rect::new(x + i as i32 * MONO_W, y, MONO_W, MONO_H);
                            font::draw_char(surface, cell.x, y + 1, ch, Face::Mono, 15, c, cell.intersect(&all));
                            n = i as i32 + 1;
                        }
                        changed = changed.union(&Rect::new(x, y, n * MONO_W, MONO_H).intersect(&all));
                    }
                }
                "title" => win.title = rest.chars().take(40).collect(),
                _ => {}
            }
        }
        (!changed.is_empty()).then_some(changed)
    }
}

// ── Kernel-facing API ──────────────────────────────────────────────────────

/// Run `f` with the terminal and show what it changed.
pub fn with_terminal<R>(f: impl FnOnce(&mut Console) -> R) -> Option<R> {
    with(|wm| {
        let r = f(&mut wm.term);
        let d = wm.term.take_dirty();
        if !d.is_empty() {
            if let Some(i) = wm.index(TERMINAL_ID) {
                let c = wm.windows[i].content();
                wm.damage(d.offset(c.x, c.y).intersect(&c));
            }
            wm.flush();
        }
        r
    })
}

/// The text on the right of the top bar.
pub fn set_status(s: &str) {
    with(|wm| {
        if wm.status != s {
            let w = wm.screen.w;
            wm.status = s.into();
            wm.damage(Rect::new(w / 2, 0, w / 2, BAR_H));
            wm.flush();
        }
    });
}

/// A key from the keyboard: true if it went to a program's window
/// (otherwise it's for the Terminal).
pub fn deliver_key(key: Key) -> bool {
    with(|wm| {
        // Ctrl+K anywhere: ask Aevora AI.
        if key == Key::Ctrl('k') {
            wm.pending_launch = Some("ask");
            return true;
        }
        if wm.focus == TERMINAL_ID {
            return false;
        }
        let name = match key {
            Key::Char(c) => alloc::format!("key {c}"),
            Key::Enter => "key enter".into(),
            Key::Backspace => "key backspace".into(),
            Key::Tab => "key tab".into(),
            Key::Escape => "key escape".into(),
            Key::Up => "key up".into(),
            Key::Down => "key down".into(),
            Key::Left => "key left".into(),
            Key::Right => "key right".into(),
            Key::Home => "key home".into(),
            Key::End => "key end".into(),
            Key::Delete => "key delete".into(),
            Key::Ctrl(c) => alloc::format!("key ctrl+{c}"),
        };
        let id = wm.focus;
        wm.send_event(id, &name);
        true
    })
    .unwrap_or(false)
}

/// One round of window management: mouse, requests, drawing. Returns a
/// program the user asked to launch.
pub fn step() -> Option<&'static str> {
    with(|wm| {
        let mut launch = wm.pending_launch.take();
        while let Some(b) = crate::arch::MOUSE_BYTES.pop() {
            if let Some(p) = wm.decoder.feed(b) {
                launch = wm.on_packet(p).or(launch);
            }
        }
        wm.serve_requests();
        wm.serve_windows();
        wm.flush();
        launch
    })
    .flatten()
}

/// The window manager as a kernel task.
pub async fn run() {
    loop {
        if let Some(program) = step() {
            if let Err(e) = crate::sched::spawn(program, crate::sched::caps_for(program)) {
                crate::kcolor!(color::BAD, "can't start {program}: {e}\n");
            }
        }
        // Back after the next interrupt (timer, keyboard or mouse).
        let mut first = true;
        core::future::poll_fn(|_| {
            if core::mem::take(&mut first) {
                core::task::Poll::Pending
            } else {
                core::task::Poll::Ready(())
            }
        })
        .await;
    }
}

// ── For the self-tests ─────────────────────────────────────────────────────

pub fn available() -> bool {
    with(|_| ()).is_some()
}

/// (id, title) of the programs' windows.
pub fn app_windows() -> Vec<(u32, String)> {
    with(|wm| wm.windows.iter().filter(|w| matches!(w.content, Content::App { .. })).map(|w| (w.id, w.title.clone())).collect()).unwrap_or_default()
}

/// A pixel inside a program's window (window coordinates).
pub fn pixel(id: u32, x: i32, y: i32) -> Option<u32> {
    with(|wm| match &wm.windows[wm.index(id)?].content {
        Content::App { surface, .. } => Some(surface.get(x, y)),
        Content::Terminal => None,
    })
    .flatten()
}

/// Click inside a window's content, as if with the mouse.
pub fn click(id: u32, x: i32, y: i32) {
    with(|wm| {
        if let Some(i) = wm.index(id) {
            let c = wm.windows[i].content();
            let release = mouse::Packet { dx: 0, dy: 0, left: false, right: false };
            wm.pointer = (c.x + x, c.y + y);
            wm.on_packet(mouse::Packet { dx: 0, dy: 0, left: true, right: false });
            wm.on_packet(release);
        }
    });
}

/// Press a window's close button.
pub fn close(id: u32) {
    with(|wm| {
        if let Some(c) = wm.index(id).and_then(|i| wm.windows[i].close_button()) {
            wm.pointer = (c.x + 4, c.y + 4);
            wm.on_packet(mouse::Packet { dx: 0, dy: 0, left: true, right: false });
            wm.on_packet(mouse::Packet { dx: 0, dy: 0, left: false, right: false });
        }
    });
}

/// Is the window still there, and where is it (content's top-left)?
pub fn position(id: u32) -> Option<(i32, i32)> {
    with(|wm| wm.index(id).map(|i| (wm.windows[i].x, wm.windows[i].y))).flatten()
}

/// Drag a window by its title bar, as if with the mouse.
/// Window content size.
pub fn size(id: u32) -> Option<(i32, i32)> {
    with(|wm| wm.index(id).map(|i| (wm.windows[i].w, wm.windows[i].h))).flatten()
}

/// Drag a window's resize grip, as if with the mouse.
pub fn drag_grip(id: u32, dx: i32, dy: i32) {
    with(|wm| {
        if let Some(i) = wm.index(id) {
            let g = wm.windows[i].grip();
            wm.pointer = (g.x + 8, g.y + 8);
            wm.on_packet(mouse::Packet { dx: 0, dy: 0, left: true, right: false });
            wm.on_packet(mouse::Packet { dx, dy, left: true, right: false });
            wm.on_packet(mouse::Packet { dx: 0, dy: 0, left: false, right: false });
        }
    });
}

/// Send a key to a window, as if typed while it had focus.
pub fn key(id: u32, key: Key) {
    let focus = with(|wm| core::mem::replace(&mut wm.focus, id));
    deliver_key(key);
    with(|wm| wm.focus = focus.unwrap_or(TERMINAL_ID));
}

pub fn drag_title(id: u32, dx: i32, dy: i32) {
    with(|wm| {
        if let Some(i) = wm.index(id) {
            let t = wm.windows[i].title_bar();
            wm.pointer = (t.x + 60, t.y + 10);
            wm.on_packet(mouse::Packet { dx: 0, dy: 0, left: true, right: false });
            wm.on_packet(mouse::Packet { dx, dy, left: true, right: false });
            wm.on_packet(mouse::Packet { dx: 0, dy: 0, left: false, right: false });
        }
    });
}
