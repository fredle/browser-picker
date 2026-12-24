//! Which key was pressed, told apart from everything that only looks like it.

/// A key the popup does something with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Position in the list, 0 to 9.
    Pick(usize),
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Enter,
    Private,
    Always,
    Copy,
    Space,
    Tab { back: bool },
    Escape,
}

/// `WM_KEYDOWN` in parts.
#[derive(Clone, Copy, Debug, Default)]
pub struct Press {
    pub vk: u16,
    pub scan: u8,
    pub extended: bool,
    /// Windows says the key was already down.
    pub repeat: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub num_lock: bool,
}

/// Remembers which keys went down while the popup had the keyboard. A key
/// still held from the click or key press that opened the link only repeats,
/// and must not choose anything.
#[derive(Default)]
pub struct Keyboard {
    ours: Vec<(u8, bool)>,
}

/// Numeric pad positions of 1, 2, ... 9, 0.
const PAD: [u8; 10] = [0x4f, 0x50, 0x51, 0x4b, 0x4c, 0x4d, 0x47, 0x48, 0x49, 0x52];

impl Keyboard {
    pub fn down(&mut self, p: Press) -> Option<Key> {
        let id = (p.scan, p.extended);
        if !p.repeat {
            self.ours.push(id);
        }
        let key = read(p)?;
        let moves = matches!(
            key,
            Key::Up | Key::Down | Key::PageUp | Key::PageDown | Key::Tab { .. } | Key::Left | Key::Right
        );
        (!p.repeat || (moves && self.ours.contains(&id))).then_some(key)
    }

    pub fn up(&mut self, scan: u8, extended: bool) {
        self.ours.retain(|k| *k != (scan, extended));
    }

    /// The popup lost the keyboard: it no longer hears keys go up.
    pub fn forget(&mut self) {
        self.ours.clear();
    }
}

fn read(p: Press) -> Option<Key> {
    if p.alt {
        return None;
    }
    if p.ctrl {
        return match p.vk {
            0x43 => Some(Key::Copy),
            0x0d => Some(Key::Private),
            _ => None,
        };
    }
    // By position, so Shift does not matter, nor a layout such as French that
    // has other characters on these keys.
    if !p.extended {
        if (0x02..=0x0b).contains(&p.scan) {
            return Some(Key::Pick(p.scan as usize - 2));
        }
        if p.num_lock && let Some(n) = PAD.iter().position(|s| *s == p.scan) {
            return Some(Key::Pick(n));
        }
    }
    // Typed by a program, without a position.
    if p.scan == 0 {
        match p.vk {
            0x30 | 0x60 => return Some(Key::Pick(9)),
            0x31..=0x39 => return Some(Key::Pick(p.vk as usize - 0x31)),
            0x61..=0x69 => return Some(Key::Pick(p.vk as usize - 0x61)),
            _ => {}
        }
    }
    Some(match p.vk {
        0x26 => Key::Up,
        0x28 => Key::Down,
        0x25 => Key::Left,
        0x27 => Key::Right,
        0x24 => Key::Home,
        0x23 => Key::End,
        0x21 => Key::PageUp,
        0x22 => Key::PageDown,
        0x0d => Key::Enter,
        0x1b => Key::Escape,
        0x20 => Key::Space,
        0x09 => Key::Tab { back: p.shift },
        0x50 => Key::Private,
        0x41 => Key::Always,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(vk: u16, scan: u8) -> Press {
        Press { vk, scan, ..Default::default() }
    }

    fn once(p: Press) -> Option<Key> {
        Keyboard::default().down(p)
    }

    #[test]
    fn digits_by_position() {
        assert_eq!(once(key(0x31, 0x02)), Some(Key::Pick(0)));
        assert_eq!(once(key(0x30, 0x0b)), Some(Key::Pick(9)));
        // French layout: the key left of 2 is "&"; and Shift still held.
        assert_eq!(once(key(0x31, 0x02)), once(Press { shift: true, ..key(0xc0, 0x02) }));
        // Injected without a scan code.
        assert_eq!(once(key(0x33, 0)), Some(Key::Pick(2)));
        assert_eq!(once(Press { ctrl: true, ..key(0x31, 0x02) }), None);
        assert_eq!(once(Press { alt: true, ..key(0x31, 0x02) }), None);
    }

    #[test]
    fn the_numeric_pad() {
        let pad = |vk, scan, num_lock, extended| once(Press { num_lock, extended, ..key(vk, scan) });
        assert_eq!(pad(0x61, 0x4f, true, false), Some(Key::Pick(0)));
        assert_eq!(pad(0x60, 0x52, true, false), Some(Key::Pick(9)));
        // Shift turns pad 1 into End; it is still the 1 key.
        assert_eq!(pad(0x23, 0x4f, true, false), Some(Key::Pick(0)));
        assert_eq!(pad(0x23, 0x4f, false, false), Some(Key::End));
        // The separate End key, and the pad's Enter.
        assert_eq!(pad(0x23, 0x4f, true, true), Some(Key::End));
        assert_eq!(pad(0x0d, 0x1c, true, true), Some(Key::Enter));
    }

    #[test]
    fn letters_and_the_rest() {
        assert_eq!(once(key(0x50, 0x19)), Some(Key::Private));
        assert_eq!(once(Press { ctrl: true, ..key(0x0d, 0x1c) }), Some(Key::Private));
        assert_eq!(once(key(0x41, 0x1e)), Some(Key::Always));
        assert_eq!(once(Press { ctrl: true, ..key(0x43, 0x2e) }), Some(Key::Copy));
        assert_eq!(once(key(0x43, 0x2e)), None);
        assert_eq!(once(Press { shift: true, ..key(0x09, 0x0f) }), Some(Key::Tab { back: true }));
    }

    #[test]
    fn a_key_held_from_before_does_nothing() {
        let mut k = Keyboard::default();
        let enter = Press { repeat: true, ..key(0x0d, 0x1c) };
        assert_eq!(k.down(enter), None);
        assert_eq!(k.down(Press { repeat: true, ..key(0x28, 0x50) }), None);
        k.up(0x1c, false);
        assert_eq!(k.down(Press { repeat: false, ..enter }), Some(Key::Enter));
        assert_eq!(k.down(enter), None, "holding Enter does not open twice");
        // Our own arrow key may repeat.
        let down = key(0x28, 0x50);
        assert_eq!(k.down(down), Some(Key::Down));
        assert_eq!(k.down(Press { repeat: true, ..down }), Some(Key::Down));
        k.forget();
        assert_eq!(k.down(Press { repeat: true, ..down }), None);
    }
}
