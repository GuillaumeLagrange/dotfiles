//! The pane side: raw mode, the pane's size in cells and pixels, and decoding what
//! zellij sends the pane (kitty keyboard protocol presses, SGR mouse, bracketed paste).

use std::io::Write;
use std::os::fd::BorrowedFd;

use rustix::termios::{self, OptionalActions, Termios};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
    pub cell_w: u32,
    pub cell_h: u32,
}

impl Size {
    pub fn px(&self) -> (u32, u32) {
        (
            self.cols as u32 * self.cell_w,
            self.rows as u32 * self.cell_h,
        )
    }
}

pub fn size() -> Size {
    let ws = termios::tcgetwinsize(stdin()).expect("the pane is not a terminal");
    let cols = ws.ws_col.max(1);
    let rows = ws.ws_row.max(1);
    // Without pixel sizes, assume a common cell so something still draws.
    let (cell_w, cell_h) = if ws.ws_xpixel == 0 || ws.ws_ypixel == 0 {
        (9, 19)
    } else {
        (
            (ws.ws_xpixel as u32 / cols as u32).max(1),
            (ws.ws_ypixel as u32 / rows as u32).max(1),
        )
    };
    Size {
        cols,
        rows,
        cell_w,
        cell_h,
    }
}

fn stdin() -> BorrowedFd<'static> {
    rustix::stdio::stdin()
}

pub struct RawMode {
    saved: Termios,
    leave: &'static str,
}

// Alternate screen, no cursor, any-motion SGR mouse, bracketed paste, kitty keys (disambiguate).
const ENTER: &str = "\x1b[?1049h\x1b[?25l\x1b[2J\x1b[?1003h\x1b[?1006h\x1b[?2004h\x1b[>1u";
const LEAVE: &str =
    "\x1b_Ga=d,d=A,q=2\x1b\\\x1b[<u\x1b[?2004l\x1b[?1006l\x1b[?1003l\x1b[?25h\x1b[?1049l";
// Alternate screen, no cursor, focus reports, bracketed paste and kitty keys: the pane holds the
// place of an embedded app, and gets the keys typed before the app had the keyboard.
const ENTER_PLAIN: &str = "\x1b[?1049h\x1b[?25l\x1b[2J\x1b[?1004h\x1b[?2004h\x1b[>1u";
const LEAVE_PLAIN: &str = "\x1b[<u\x1b[?2004l\x1b[?1004l\x1b[?25h\x1b[?1049l";

impl RawMode {
    pub fn enter() -> RawMode {
        Self::enter_with(ENTER, LEAVE)
    }

    pub fn enter_plain() -> RawMode {
        Self::enter_with(ENTER_PLAIN, LEAVE_PLAIN)
    }

    fn enter_with(enter: &str, leave: &'static str) -> RawMode {
        let saved = termios::tcgetattr(stdin()).expect("the pane is not a terminal");
        let mut raw = saved.clone();
        raw.make_raw();
        termios::tcsetattr(stdin(), OptionalActions::Now, &raw).expect("raw mode");
        let mut out = std::io::stdout();
        let _ = out.write_all(enter.as_bytes());
        let _ = out.flush();
        RawMode { saved, leave }
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let mut out = std::io::stdout();
        let _ = out.write_all(self.leave.as_bytes());
        let _ = out.flush();
        let _ = termios::tcsetattr(stdin(), OptionalActions::Now, &self.saved);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    pub sup: bool,
}

impl Mods {
    fn from_param(param: u32) -> Mods {
        let bits = param.saturating_sub(1);
        Mods {
            shift: bits & 1 != 0,
            alt: bits & 2 != 0,
            ctrl: bits & 4 != 0,
            sup: bits & 8 != 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    Backspace,
    Esc,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    F(u8),
    Menu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseKind {
    Press(Button),
    Release(Button),
    Move,
    /// Wheel steps: (horizontal, vertical), positive is right/down.
    Wheel(i32, i32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Key(Key, Mods),
    Paste(String),
    /// Zero-based cell.
    Mouse(MouseKind, u16, u16, Mods),
}

/// Decodes the bytes zellij writes to the pane. Keeps an incomplete sequence for the next read.
#[derive(Default)]
pub struct Decoder {
    pending: Vec<u8>,
    paste: Option<Vec<u8>>,
}

const PASTE_END: &[u8] = b"\x1b[201~";

impl Decoder {
    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<Input>) {
        self.pending.extend_from_slice(bytes);
        let mut at = 0;
        loop {
            if let Some(paste) = self.paste.as_mut() {
                let rest = &self.pending[at..];
                match find(rest, PASTE_END) {
                    Some(end) => {
                        paste.extend_from_slice(&rest[..end]);
                        let text = String::from_utf8_lossy(paste).into_owned();
                        out.push(Input::Paste(text));
                        self.paste = None;
                        at += end + PASTE_END.len();
                        continue;
                    }
                    None => {
                        // Keep a tail that may be the start of the end marker.
                        let keep = rest.len().min(PASTE_END.len() - 1);
                        paste.extend_from_slice(&rest[..rest.len() - keep]);
                        at = self.pending.len() - keep;
                        break;
                    }
                }
            }
            match decode_one(&self.pending[at..]) {
                Step::Done(len, input) => {
                    at += len;
                    match input {
                        Some(Decoded::Input(input)) => out.push(input),
                        Some(Decoded::PasteStart) => self.paste = Some(Vec::new()),
                        None => {}
                    }
                }
                Step::Incomplete => break,
            }
        }
        self.pending.drain(..at);
        // A lone ESC never completes: zellij sends Esc as CSI 27 u, so this is a legacy Esc.
        if self.pending == b"\x1b" && self.paste.is_none() {
            self.pending.clear();
            out.push(Input::Key(Key::Esc, Mods::default()));
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

enum Decoded {
    Input(Input),
    PasteStart,
}

enum Step {
    Done(usize, Option<Decoded>),
    Incomplete,
}

fn key(key: Key, mods: Mods) -> Option<Decoded> {
    Some(Decoded::Input(Input::Key(key, mods)))
}

fn decode_one(bytes: &[u8]) -> Step {
    let Some(&first) = bytes.first() else {
        return Step::Incomplete;
    };
    let none = Mods::default();
    match first {
        0x1b => decode_escape(bytes),
        b'\r' | b'\n' => Step::Done(1, key(Key::Enter, none)),
        b'\t' => Step::Done(1, key(Key::Tab, none)),
        0x7f | 0x08 => Step::Done(1, key(Key::Backspace, none)),
        0x00 => Step::Done(1, key(Key::Char(' '), Mods { ctrl: true, ..none })),
        0x01..=0x1a => {
            let c = (b'a' + first - 1) as char;
            Step::Done(1, key(Key::Char(c), Mods { ctrl: true, ..none }))
        }
        0x1c..=0x1f => Step::Done(1, None),
        _ => {
            let len = utf8_len(first);
            if bytes.len() < len {
                return Step::Incomplete;
            }
            match std::str::from_utf8(&bytes[..len])
                .ok()
                .and_then(|s| s.chars().next())
            {
                Some(c) => {
                    let mods = Mods {
                        shift: c.is_uppercase(),
                        ..none
                    };
                    Step::Done(len, key(Key::Char(c), mods))
                }
                None => Step::Done(1, None),
            }
        }
    }
}

fn utf8_len(first: u8) -> usize {
    match first {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        _ => 1,
    }
}

fn decode_escape(bytes: &[u8]) -> Step {
    let Some(&second) = bytes.get(1) else {
        return Step::Incomplete;
    };
    match second {
        b'[' => decode_csi(bytes),
        b'O' => {
            let Some(&third) = bytes.get(2) else {
                return Step::Incomplete;
            };
            let k = match third {
                b'P' => Some(Key::F(1)),
                b'Q' => Some(Key::F(2)),
                b'R' => Some(Key::F(3)),
                b'S' => Some(Key::F(4)),
                b'A' => Some(Key::Up),
                b'B' => Some(Key::Down),
                b'C' => Some(Key::Right),
                b'D' => Some(Key::Left),
                b'H' => Some(Key::Home),
                b'F' => Some(Key::End),
                _ => None,
            };
            Step::Done(3, k.and_then(|k| key(k, Mods::default())))
        }
        // Legacy Alt+key.
        _ => match decode_one(&bytes[1..]) {
            Step::Done(len, Some(Decoded::Input(Input::Key(k, mut mods)))) => {
                mods.alt = true;
                Step::Done(len + 1, key(k, mods))
            }
            Step::Done(len, other) => Step::Done(len + 1, other),
            Step::Incomplete => Step::Incomplete,
        },
    }
}

fn decode_csi(bytes: &[u8]) -> Step {
    // ESC [ params final, params in 0x30..=0x3f, final in 0x40..=0x7e.
    let mut end = 2;
    loop {
        let Some(&b) = bytes.get(end) else {
            return Step::Incomplete;
        };
        if (0x40..=0x7e).contains(&b) {
            break;
        }
        if !(0x20..=0x3f).contains(&b) {
            return Step::Done(end, None);
        }
        end += 1;
    }
    let len = end + 1;
    let fin = bytes[end];
    let params = &bytes[2..end];
    if params.first() == Some(&b'<') {
        return Step::Done(len, decode_sgr_mouse(&params[1..], fin));
    }
    let text = std::str::from_utf8(params).unwrap_or("");
    let mut fields = text.split(';');
    let first: u32 = fields
        .next()
        .and_then(|f| f.split(':').next())
        .and_then(|f| f.parse().ok())
        .unwrap_or(1);
    let mods = fields
        .next()
        .and_then(|f| f.split(':').next())
        .and_then(|f| f.parse().ok())
        .map(Mods::from_param)
        .unwrap_or_default();
    let k = match fin {
        b'A' => Some(Key::Up),
        b'B' => Some(Key::Down),
        b'C' => Some(Key::Right),
        b'D' => Some(Key::Left),
        b'H' => Some(Key::Home),
        b'F' => Some(Key::End),
        b'P' => Some(Key::F(1)),
        b'Q' => Some(Key::F(2)),
        b'R' => Some(Key::F(3)),
        b'S' => Some(Key::F(4)),
        b'~' => match first {
            200 => return Step::Done(len, Some(Decoded::PasteStart)),
            1 | 7 => Some(Key::Home),
            4 | 8 => Some(Key::End),
            2 => Some(Key::Insert),
            3 => Some(Key::Delete),
            5 => Some(Key::PageUp),
            6 => Some(Key::PageDown),
            11..=15 => Some(Key::F((first - 10) as u8)),
            17..=21 => Some(Key::F((first - 11) as u8)),
            23 | 24 => Some(Key::F((first - 12) as u8)),
            _ => None,
        },
        b'u' => match first {
            9 => Some(Key::Tab),
            13 => Some(Key::Enter),
            27 => Some(Key::Esc),
            127 => Some(Key::Backspace),
            57363 => Some(Key::Menu),
            57376..=57398 => Some(Key::F((first - 57376 + 13) as u8)),
            57344..=63743 => None,
            c => char::from_u32(c).map(Key::Char),
        },
        _ => None,
    };
    Step::Done(len, k.and_then(|k| key(k, mods)))
}

fn decode_sgr_mouse(params: &[u8], fin: u8) -> Option<Decoded> {
    let text = std::str::from_utf8(params).ok()?;
    let mut fields = text.split(';').map(|f| f.parse::<u32>().ok());
    let b = fields.next()??;
    let col = fields.next()??.saturating_sub(1) as u16;
    let row = fields.next()??.saturating_sub(1) as u16;
    let mods = Mods {
        shift: b & 4 != 0,
        alt: b & 8 != 0,
        ctrl: b & 16 != 0,
        sup: false,
    };
    let button = match b & 3 {
        0 => Some(Button::Left),
        1 => Some(Button::Middle),
        2 => Some(Button::Right),
        _ => None,
    };
    let kind = if b & 64 != 0 {
        match b & 3 {
            0 => MouseKind::Wheel(0, -1),
            1 => MouseKind::Wheel(0, 1),
            2 => MouseKind::Wheel(-1, 0),
            _ => MouseKind::Wheel(1, 0),
        }
    } else if b & 32 != 0 {
        MouseKind::Move
    } else {
        match (fin, button) {
            (b'M', Some(button)) => MouseKind::Press(button),
            (b'm', Some(button)) => MouseKind::Release(button),
            _ => MouseKind::Move,
        }
    };
    Some(Decoded::Input(Input::Mouse(kind, col, row, mods)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(chunks: &[&[u8]]) -> Vec<Input> {
        let mut decoder = Decoder::default();
        let mut out = vec![];
        for chunk in chunks {
            decoder.feed(chunk, &mut out);
        }
        out
    }

    fn ctrl() -> Mods {
        Mods {
            ctrl: true,
            ..Mods::default()
        }
    }

    #[test]
    fn kitty_keys_and_text() {
        assert_eq!(
            decode(&[b"aB\x1b[99;5u\x1b[27u\x1b[1;5A\x1b[3~\r"]),
            vec![
                Input::Key(Key::Char('a'), Mods::default()),
                Input::Key(
                    Key::Char('B'),
                    Mods {
                        shift: true,
                        ..Mods::default()
                    }
                ),
                Input::Key(Key::Char('c'), ctrl()),
                Input::Key(Key::Esc, Mods::default()),
                Input::Key(Key::Up, ctrl()),
                Input::Key(Key::Delete, Mods::default()),
                Input::Key(Key::Enter, Mods::default()),
            ]
        );
    }

    #[test]
    fn sequences_split_across_reads() {
        assert_eq!(
            decode(&[b"\x1b[<0;1", b"0;4M\x1b[<0;10;4m\xc3", b"\xa9"]),
            vec![
                Input::Mouse(MouseKind::Press(Button::Left), 9, 3, Mods::default()),
                Input::Mouse(MouseKind::Release(Button::Left), 9, 3, Mods::default()),
                Input::Key(Key::Char('é'), Mods::default()),
            ]
        );
    }

    #[test]
    fn wheel_and_motion() {
        assert_eq!(
            decode(&[b"\x1b[<65;3;2M\x1b[<35;5;6M"]),
            vec![
                Input::Mouse(MouseKind::Wheel(0, 1), 2, 1, Mods::default()),
                Input::Mouse(MouseKind::Move, 4, 5, Mods::default()),
            ]
        );
    }

    #[test]
    fn paste_split_inside_end_marker() {
        assert_eq!(
            decode(&[b"\x1b[200~hello \x1b[2", b"01~x"]),
            vec![
                Input::Paste("hello ".into()),
                Input::Key(Key::Char('x'), Mods::default()),
            ]
        );
    }
}
