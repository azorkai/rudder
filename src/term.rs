//! Terminal emulation for the exec shell: a `vt100` screen plus keyboard encoding.

use std::num::NonZeroU16;

use egui::{Key, Modifiers};

pub struct Terminal {
    parser: vt100::Parser,
}

fn nz(v: u16) -> NonZeroU16 {
    NonZeroU16::new(v.max(1)).unwrap_or(NonZeroU16::MIN)
}

impl Terminal {
    pub fn new(rows: u16, cols: u16) -> Self {
        Terminal {
            parser: vt100::Parser::new(nz(rows), nz(cols), 2000),
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.parser.process(bytes);
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        let (r, c) = self.size();
        if (r, c) != (rows.max(1), cols.max(1)) {
            self.parser.set_size(nz(rows), nz(cols));
        }
    }

    /// (rows, cols)
    pub fn size(&self) -> (u16, u16) {
        let (r, c) = self.parser.screen().size();
        (r.get(), c.get())
    }

    pub fn screen(&self) -> &vt100::Screen {
        self.parser.screen()
    }

    pub fn set_scrollback(&mut self, rows: usize) {
        self.parser.screen_mut().set_scrollback(rows);
    }

    pub fn scrollback(&self) -> usize {
        self.parser.screen().scrollback()
    }

    /// Visible text, for tests.
    pub fn text(&self) -> String {
        self.parser.screen().contents()
    }

    pub fn bracketed_paste(&self) -> bool {
        self.parser.screen().bracketed_paste()
    }

    pub fn app_cursor(&self) -> bool {
        self.parser.screen().application_cursor()
    }
}

/// Bytes a terminal sends for a key press, or `None` when the key only produces text.
pub fn encode_key(key: Key, m: Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    let csi = |c: char| -> Vec<u8> {
        let prefix: &[u8] = if app_cursor && m.is_none() {
            b"\x1bO"
        } else {
            b"\x1b["
        };
        // Modified arrows use the xterm `1;<mod>` form.
        let md = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * (m.ctrl || m.command) as u8;
        if md > 1 {
            format!("\x1b[1;{md}{c}").into_bytes()
        } else {
            let mut v = prefix.to_vec();
            v.push(c as u8);
            v
        }
    };
    let tilde = |n: u8| -> Vec<u8> { format!("\x1b[{n}~").into_bytes() };
    let out = match key {
        Key::Enter => b"\r".to_vec(),
        Key::Backspace => vec![0x7f],
        Key::Tab => {
            if m.shift {
                b"\x1b[Z".to_vec()
            } else {
                b"\t".to_vec()
            }
        }
        Key::Escape => vec![0x1b],
        Key::ArrowUp => csi('A'),
        Key::ArrowDown => csi('B'),
        Key::ArrowRight => csi('C'),
        Key::ArrowLeft => csi('D'),
        Key::Home => csi('H'),
        Key::End => csi('F'),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::F1 => b"\x1bOP".to_vec(),
        Key::F2 => b"\x1bOQ".to_vec(),
        Key::F3 => b"\x1bOR".to_vec(),
        Key::F4 => b"\x1bOS".to_vec(),
        Key::F5 => tilde(15),
        Key::F6 => tilde(17),
        Key::F7 => tilde(18),
        Key::F8 => tilde(19),
        Key::F9 => tilde(20),
        Key::F10 => tilde(21),
        Key::F11 => tilde(23),
        Key::F12 => tilde(24),
        _ => {
            // Ctrl+letter -> C0 control code, Alt+letter -> ESC prefix.
            let name = key.name();
            let ch = if name.len() == 1 {
                name.chars().next()
            } else {
                None
            }?;
            if m.ctrl && ch.is_ascii_alphabetic() {
                return Some(vec![(ch.to_ascii_uppercase() as u8) - b'A' + 1]);
            }
            if m.ctrl {
                return match ch {
                    '[' => Some(vec![0x1b]),
                    '\\' => Some(vec![0x1c]),
                    ']' => Some(vec![0x1d]),
                    '2' | ' ' => Some(vec![0]),
                    _ => None,
                };
            }
            if m.alt {
                let c = if m.shift { ch } else { ch.to_ascii_lowercase() };
                let mut v = vec![0x1b];
                let mut buf = [0u8; 4];
                v.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                return Some(v);
            }
            return None;
        }
    };
    Some(out)
}

/// Bytes for pasted text, honoring bracketed paste mode.
pub fn encode_paste(text: &str, bracketed: bool) -> Vec<u8> {
    let t = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        let mut v = b"\x1b[200~".to_vec();
        v.extend_from_slice(t.as_bytes());
        v.extend_from_slice(b"\x1b[201~");
        v
    } else {
        t.into_bytes()
    }
}

/// Command run in the container: bash when present, else sh.
pub const SHELL_CMD: [&str; 3] = [
    "/bin/sh",
    "-c",
    "if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_plain_text_and_cursor_moves() {
        let mut t = Terminal::new(5, 20);
        t.feed(b"hello\r\nworld");
        let text = t.text();
        assert!(text.contains("hello"));
        assert!(text.contains("world"));
        assert_eq!(t.screen().cursor_position(), (1, 5));
    }

    #[test]
    fn colors_and_clear() {
        let mut t = Terminal::new(3, 10);
        t.feed(b"\x1b[31mred\x1b[0m ok");
        let c = t.screen().cell(0, 0).unwrap();
        assert_eq!(c.contents(), "r");
        assert_eq!(c.fgcolor(), vt100::Color::Idx(1));
        t.feed(b"\x1b[2J\x1b[H");
        assert!(t.text().trim().is_empty());
    }

    #[test]
    fn resize_changes_size() {
        let mut t = Terminal::new(24, 80);
        t.resize(30, 100);
        assert_eq!(t.size(), (30, 100));
        t.resize(0, 0);
        assert_eq!(t.size(), (1, 1));
    }

    #[test]
    fn key_encoding() {
        let none = Modifiers::NONE;
        assert_eq!(encode_key(Key::Enter, none, false), Some(b"\r".to_vec()));
        assert_eq!(
            encode_key(Key::ArrowUp, none, false),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            encode_key(Key::ArrowUp, none, true),
            Some(b"\x1bOA".to_vec())
        );
        assert_eq!(
            encode_key(Key::ArrowRight, Modifiers::CTRL, false),
            Some(b"\x1b[1;5C".to_vec())
        );
        assert_eq!(encode_key(Key::C, Modifiers::CTRL, false), Some(vec![3]));
        assert_eq!(encode_key(Key::D, Modifiers::CTRL, false), Some(vec![4]));
        assert_eq!(
            encode_key(Key::F, Modifiers::ALT, false),
            Some(vec![0x1b, b'f'])
        );
        assert_eq!(encode_key(Key::A, none, false), None);
        assert_eq!(
            encode_key(Key::Delete, none, false),
            Some(b"\x1b[3~".to_vec())
        );
    }

    #[test]
    fn paste() {
        assert_eq!(encode_paste("a\nb", false), b"a\rb".to_vec());
        assert_eq!(encode_paste("x", true), b"\x1b[200~x\x1b[201~".to_vec());
    }
}
