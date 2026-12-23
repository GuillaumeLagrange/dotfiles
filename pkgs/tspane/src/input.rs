//! Takes the mouse and the answers tspane asked for out of the pane's input.

use stencil_input::{Modifiers, PointerButton};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mouse {
    Down(PointerButton),
    Up(PointerButton),
    Move,
    /// Wheel steps: right and down are positive.
    Wheel(f32, f32),
}

#[derive(Debug, PartialEq)]
pub enum Input<'a> {
    /// Bytes for the program.
    Raw(&'a [u8]),
    /// A mouse report at a zero-based cell, and its bytes.
    Mouse(Mouse, u16, u16, Modifiers, &'a [u8]),
    /// A cursor position report: the zero-based row, and its bytes.
    Cursor(u16, &'a [u8]),
    PageUp(&'a [u8]),
    PageDown(&'a [u8]),
}

#[derive(Default)]
pub struct Decoder {
    pending: Vec<u8>,
}

impl Decoder {
    pub fn feed(&mut self, bytes: &[u8], mut each: impl FnMut(Input<'_>)) {
        self.pending.extend_from_slice(bytes);
        let input = std::mem::take(&mut self.pending);
        let (mut start, mut at) = (0, 0);
        while let Some(esc) = memchr::memmem::find(&input[at..], b"\x1b[").map(|i| at + i) {
            let Some(len) = input[esc + 2..]
                .iter()
                .position(|b| !(0x20..=0x3f).contains(b))
            else {
                if start < esc {
                    each(Input::Raw(&input[start..esc]));
                }
                self.pending = input[esc..].to_vec();
                return;
            };
            let end = esc + 2 + len;
            at = end + 1;
            let raw = &input[esc..at];
            if let Some(input_event) = decode(&input[esc + 2..end], input[end], raw) {
                if start < esc {
                    each(Input::Raw(&input[start..esc]));
                }
                each(input_event);
                start = at;
            }
        }
        if start < input.len() {
            each(Input::Raw(&input[start..]));
        }
    }
}

fn decode<'a>(params: &[u8], last: u8, raw: &'a [u8]) -> Option<Input<'a>> {
    let params = std::str::from_utf8(params).ok()?;
    match last {
        b'M' | b'm' => {
            let mut fields = params.strip_prefix('<')?.split(';').map(str::parse::<u16>);
            let (code, x, y) = (
                fields.next()?.ok()?,
                fields.next()?.ok()?,
                fields.next()?.ok()?,
            );
            let mods = Modifiers {
                shift: code & 4 != 0,
                alt: code & 8 != 0,
                primary: code & 16 != 0,
                ..Modifiers::default()
            };
            let mouse = if code & 64 != 0 {
                match code & 3 {
                    0 => Mouse::Wheel(0.0, -1.0),
                    1 => Mouse::Wheel(0.0, 1.0),
                    2 => Mouse::Wheel(-1.0, 0.0),
                    _ => Mouse::Wheel(1.0, 0.0),
                }
            } else if code & 32 != 0 {
                Mouse::Move
            } else {
                let button = match code & 3 {
                    0 => PointerButton::Primary,
                    1 => PointerButton::Auxiliary,
                    _ => PointerButton::Secondary,
                };
                if last == b'M' {
                    Mouse::Down(button)
                } else {
                    Mouse::Up(button)
                }
            };
            Some(Input::Mouse(
                mouse,
                x.saturating_sub(1),
                y.saturating_sub(1),
                mods,
                raw,
            ))
        }
        b'R' => {
            let row: u16 = params.split(';').next()?.parse().ok()?;
            Some(Input::Cursor(row.saturating_sub(1), raw))
        }
        b'~' if params == "5" => Some(Input::PageUp(raw)),
        b'~' if params == "6" => Some(Input::PageDown(raw)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mouse_is_cut_out_of_the_keys() {
        let mut decoder = Decoder::default();
        let mut seen = Vec::new();
        for chunk in [b"ab\x1b[<0;5".as_slice(), b";3Mc\x1b[A"] {
            decoder.feed(chunk, |input| {
                seen.push(match input {
                    Input::Raw(b) => String::from_utf8_lossy(b).into_owned(),
                    Input::Mouse(mouse, x, y, ..) => format!("{mouse:?} {x},{y}"),
                    other => format!("{other:?}"),
                })
            });
        }
        assert_eq!(seen, ["ab", "Down(Primary) 4,2", "c\u{1b}[A"]);
    }
}
