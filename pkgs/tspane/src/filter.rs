//! Splits a program's output into what the pane gets and what tspane keeps.

/// What a run of output bytes does to a terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Draws: text, cursor moves, styles, images.
    Grid,
    /// Queries and modes, which must reach the terminal whatever is drawn over the pane.
    Control,
    /// Sets or resets mouse reporting.
    Mouse,
    /// A `tsp;` APC string.
    Tsp,
}

#[derive(Default)]
pub struct Filter {
    pending: Vec<u8>,
}

impl Filter {
    /// Calls `each` with every complete run of `bytes`, in order; an unfinished sequence waits for
    /// the next call.
    pub fn feed(&mut self, bytes: &[u8], mut each: impl FnMut(Kind, &[u8])) {
        let joined;
        let input = if self.pending.is_empty() {
            bytes
        } else {
            self.pending.extend_from_slice(bytes);
            joined = std::mem::take(&mut self.pending);
            &joined
        };
        let mut start = 0;
        let mut at = 0;
        while let Some(esc) = memchr::memchr(0x1b, &input[at..]).map(|i| at + i) {
            let Some((len, kind)) = sequence(&input[esc..]) else {
                if start < esc {
                    each(Kind::Grid, &input[start..esc]);
                }
                self.pending = input[esc..].to_vec();
                return;
            };
            at = esc + len;
            if kind == Kind::Grid {
                continue;
            }
            if start < esc {
                each(Kind::Grid, &input[start..esc]);
            }
            each(kind, &input[esc..at]);
            start = at;
        }
        if start < input.len() {
            each(Kind::Grid, &input[start..]);
        }
    }
}

/// Whether a sequence changes the kitty keyboard flags (`CSI > u`, `CSI < u`, `CSI = u`).
pub fn sets_keys(sequence: &[u8]) -> bool {
    matches!(sequence, [0x1b, b'[', b'<'..=b'>', .., b'u'])
}

/// The length and kind of the escape sequence `bytes` starts with; `None` while it is unfinished.
fn sequence(bytes: &[u8]) -> Option<(usize, Kind)> {
    match *bytes.get(1)? {
        b'[' => {
            let end = 2 + bytes[2..].iter().position(|b| !(0x20..=0x3f).contains(b))?;
            Some((end + 1, csi(&bytes[2..end], bytes[end])))
        }
        b']' => string(bytes, true).map(|len| (len, Kind::Control)),
        b'P' => string(bytes, false).map(|len| (len, Kind::Control)),
        b'_' => {
            let len = string(bytes, false)?;
            let kind = if bytes[2..].starts_with(b"tsp;") {
                Kind::Tsp
            } else {
                Kind::Grid
            };
            Some((len, kind))
        }
        b'=' | b'>' => Some((2, Kind::Control)),
        0x20..=0x2f => Some((
            2 + bytes[2..].iter().position(|b| !(0x20..=0x2f).contains(b))?,
            Kind::Grid,
        ))
        .map(|(end, kind)| (end + 1, kind)),
        // An ESC restarts a sequence: the first one stands alone.
        0x1b => Some((1, Kind::Grid)),
        _ => Some((2, Kind::Grid)),
    }
}

/// The length of a string sequence up to its terminator.
fn string(bytes: &[u8], bel: bool) -> Option<usize> {
    let mut at = 2;
    loop {
        let i = at + memchr::memchr2(0x1b, 0x07, &bytes[at..])?;
        if bytes[i] == 0x07 {
            if bel {
                return Some(i + 1);
            }
            at = i + 1;
        } else if *bytes.get(i + 1)? == b'\\' {
            return Some(i + 2);
        } else {
            at = i + 1;
        }
    }
}

fn csi(params: &[u8], last: u8) -> Kind {
    let private = params.first().is_some_and(|b| matches!(b, b'<'..=b'?'));
    match last {
        b'h' | b'l' if private => {
            let modes = params[1..].split(|b| *b == b';');
            let mut kind = Kind::Control;
            for mode in modes {
                match mode {
                    b"1000" | b"1001" | b"1002" | b"1003" | b"1005" | b"1006" | b"1015"
                    | b"1016" => {
                        return Kind::Mouse;
                    }
                    b"25" | b"47" | b"1047" | b"1048" | b"1049" | b"2026" | b"6" | b"7" => {
                        kind = Kind::Grid;
                    }
                    _ => {}
                }
            }
            kind
        }
        b'c' | b'n' | b't' => Kind::Control,
        b'u' | b'q' | b'p' | b'm' if private => Kind::Control,
        b'p' if params.ends_with(b"$") => Kind::Control,
        _ => Kind::Grid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(chunks: &[&[u8]]) -> Vec<(Kind, Vec<u8>)> {
        let mut filter = Filter::default();
        let mut out: Vec<(Kind, Vec<u8>)> = Vec::new();
        for chunk in chunks {
            filter.feed(chunk, |kind, bytes| match out.last_mut() {
                Some((last, run)) if *last == kind && kind == Kind::Grid => {
                    run.extend_from_slice(bytes);
                }
                _ => out.push((kind, bytes.to_vec())),
            });
        }
        out
    }

    #[test]
    fn a_surface_message_leaves_the_text_around_it() {
        let all = b"a\x1b[31mb\x1b_tsp;o;{\"id\":\"s\"}\x1b\\c\x1b[c";
        let want = vec![
            (Kind::Grid, b"a\x1b[31mb".to_vec()),
            (Kind::Tsp, b"\x1b_tsp;o;{\"id\":\"s\"}\x1b\\".to_vec()),
            (Kind::Grid, b"c".to_vec()),
            (Kind::Control, b"\x1b[c".to_vec()),
        ];
        assert_eq!(split(&[all]), want);
        // However the reads cut it.
        for cut in 1..all.len() {
            assert_eq!(split(&[&all[..cut], &all[cut..]]), want, "cut at {cut}");
        }
    }

    #[test]
    fn kitty_images_and_bells_stay_with_the_grid() {
        let out = split(&[b"\x1b_Ga=T;AAAA\x1b\\\x07x"]);
        assert_eq!(out, [(Kind::Grid, b"\x1b_Ga=T;AAAA\x1b\\\x07x".to_vec())]);
    }

    #[test]
    fn modes_are_told_apart() {
        let out = split(&[b"\x1b[?1003;1006h\x1b[?1049h\x1b[?2004h\x1b[>1u\x1b[u"]);
        let kinds: Vec<Kind> = out.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(
            kinds,
            [
                Kind::Mouse,
                Kind::Grid,
                Kind::Control,
                Kind::Control,
                Kind::Grid
            ]
        );
    }
}
