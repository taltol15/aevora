//! PS/2 keyboard: scancode set 1 to keys, with Shift and Caps Lock.
//! (Small on purpose: US layout, the keys a shell needs.)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Tab,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Delete,
    /// A letter with Ctrl held (lowercase).
    Ctrl(char),
}

#[derive(Default)]
pub struct Decoder {
    shift: bool,
    caps: bool,
    ctrl: bool,
    extended: bool,
}

const NORMAL: &[u8; 58] = b"\0\x1b1234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
const SHIFTED: &[u8; 58] = b"\0\x1b!@#$%^&*()_+\x08\tQWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";

impl Decoder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one scancode byte; returns a key when one was pressed.
    pub fn feed(&mut self, code: u8) -> Option<Key> {
        if code == 0xE0 {
            self.extended = true;
            return None;
        }
        let extended = core::mem::take(&mut self.extended);
        let released = code & 0x80 != 0;
        let make = code & 0x7F;
        match (extended, make) {
            (_, 0x2A) | (_, 0x36) => {
                self.shift = !released;
                return None;
            }
            (_, 0x1D) => {
                self.ctrl = !released;
                return None;
            }
            (false, 0x3A) if !released => {
                self.caps = !self.caps;
                return None;
            }
            (true, 0x48) if !released => return Some(Key::Up),
            (true, 0x50) if !released => return Some(Key::Down),
            (true, 0x4B) if !released => return Some(Key::Left),
            (true, 0x4D) if !released => return Some(Key::Right),
            (true, 0x47) if !released => return Some(Key::Home),
            (true, 0x4F) if !released => return Some(Key::End),
            (true, 0x53) if !released => return Some(Key::Delete),
            (true, 0x1C) if !released => return Some(Key::Enter),
            _ => {}
        }
        if released || extended || make as usize >= NORMAL.len() {
            return None;
        }
        let plain = NORMAL[make as usize];
        let letter = plain.is_ascii_lowercase();
        if self.ctrl && letter {
            return Some(Key::Ctrl(plain as char));
        }
        let shifted = self.shift ^ (self.caps && letter);
        let byte = if shifted { SHIFTED[make as usize] } else { plain };
        match byte {
            0 => None,
            b'\n' => Some(Key::Enter),
            0x08 => Some(Key::Backspace),
            b'\t' => Some(Key::Tab),
            0x1b => Some(Key::Escape),
            b => Some(Key::Char(b as char)),
        }
    }
}
