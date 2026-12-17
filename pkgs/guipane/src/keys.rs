//! Turns decoded keys into evdev keycodes and modifier masks of a US keymap, which the
//! virtual keyboard uploads to the compositor. A character the US layout lacks (é, ç, an
//! emoji) gets a free keycode of its own and the keymap is uploaded again, as wtype does.

use std::collections::HashMap;

use xkbcommon::xkb::{self, keysyms, Keysym};

use crate::term::{Key, Mods};

pub struct Keymap {
    context: xkb::Context,
    /// The US keymap, as libxkbcommon writes it out.
    base: String,
    /// What the virtual keyboard uploads: `base` with the added keys.
    pub text: String,
    by_keysym: HashMap<u32, (u32, bool)>,
    free: Vec<u32>,
    added: Vec<(u32, Keysym)>,
    shift: u32,
    ctrl: u32,
    alt: u32,
    sup: u32,
    shift_code: u32,
    ctrl_code: u32,
    alt_code: u32,
    sup_code: u32,
}

/// One key event to replay: modifiers held, then the evdev keycode pressed and released.
#[derive(Debug, PartialEq, Eq)]
pub struct Stroke {
    pub mods_mask: u32,
    /// Evdev codes of the modifier keys held, pressed before and released after.
    pub mod_keys: Vec<u32>,
    pub code: u32,
}

impl Keymap {
    pub fn us() -> Keymap {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap = xkb::Keymap::new_from_names(
            &context,
            "",
            "",
            "us",
            "",
            None,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .expect("libxkbcommon has no US keymap");
        let mut by_keysym = HashMap::new();
        let mut free = Vec::new();
        let min = keymap.min_keycode().raw();
        let max = keymap.max_keycode().raw();
        for code in min..=max {
            if keymap.key_get_name(code.into()).is_none() {
                free.push(code);
                continue;
            }
            for level in 0..2 {
                for sym in keymap.key_get_syms_by_level(code.into(), 0, level) {
                    by_keysym.entry(sym.raw()).or_insert((code - 8, level == 1));
                }
            }
        }
        // `learn` pops the highest codes first, far from the keys apps know.
        let mask = |name: &str| 1u32 << keymap.mod_get_index(name);
        let code_of = |sym: u32| by_keysym.get(&sym).map(|(c, _)| *c).unwrap_or(0);
        let base = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
        Keymap {
            text: base.clone(),
            base,
            shift: mask(xkb::MOD_NAME_SHIFT),
            ctrl: mask(xkb::MOD_NAME_CTRL),
            alt: mask(xkb::MOD_NAME_ALT),
            sup: mask(xkb::MOD_NAME_LOGO),
            shift_code: code_of(keysyms::KEY_Shift_L),
            ctrl_code: code_of(keysyms::KEY_Control_L),
            alt_code: code_of(keysyms::KEY_Alt_L),
            sup_code: code_of(keysyms::KEY_Super_L),
            by_keysym,
            free,
            added: Vec::new(),
            context,
        }
    }

    fn lookup(&self, key: Key) -> Option<(u32, bool)> {
        let sym = keysym(key);
        if let Some(found) = self.by_keysym.get(&sym.raw()) {
            return Some(*found);
        }
        // Ctrl+Shift+A may arrive as 'A' with shift: press the key of 'a'.
        let Key::Char(c) = key else { return None };
        let lower = c.to_lowercase().next().unwrap_or(c);
        self.by_keysym
            .get(&xkb::utf32_to_keysym(lower as u32).raw())
            .map(|(code, _)| (*code, true))
    }

    /// Gives the key's character a keycode when the keymap lacks one. Returns whether the
    /// keymap changed, so it must be uploaded again.
    pub fn learn(&mut self, key: Key) -> bool {
        if self.lookup(key).is_some() {
            return false;
        }
        let sym = keysym(key);
        if sym.raw() == keysyms::KEY_NoSymbol {
            return false;
        }
        let Some(code) = self.free.pop() else {
            return false;
        };
        self.added.push((code, sym));
        let text = with_keys(&self.base, &self.added);
        match xkb::Keymap::new_from_string(
            &self.context,
            text,
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        ) {
            Some(keymap) => {
                self.text = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
                self.by_keysym.insert(sym.raw(), (code - 8, false));
                true
            }
            None => {
                self.added.pop();
                false
            }
        }
    }

    pub fn stroke(&self, key: Key, mods: Mods) -> Option<Stroke> {
        let (code, needs_shift) = self.lookup(key)?;
        let shift = mods.shift || needs_shift;
        let mut mods_mask = 0;
        let mut mod_keys = Vec::new();
        for (on, mask, code) in [
            (shift, self.shift, self.shift_code),
            (mods.ctrl, self.ctrl, self.ctrl_code),
            (mods.alt, self.alt, self.alt_code),
            (mods.sup, self.sup, self.sup_code),
        ] {
            if on {
                mods_mask |= mask;
                mod_keys.push(code);
            }
        }
        Some(Stroke {
            mods_mask,
            mod_keys,
            code,
        })
    }
}

fn keysym(key: Key) -> Keysym {
    match key {
        Key::Char(c) => xkb::utf32_to_keysym(c as u32),
        other => Keysym::new(named(other)),
    }
}

/// The keymap text with one more key per (keycode, keysym), named <GPn>.
fn with_keys(base: &str, added: &[(u32, Keysym)]) -> String {
    let mut text = base.to_owned();
    // Each section closes on a line of its own; insert before the symbols' close first,
    // since it comes after the keycodes'.
    let close = |text: &str, section: &str| {
        let start = text.find(section)?;
        text[start..].find("\n};").map(|end| start + end)
    };
    if let Some(at) = close(&text, "xkb_symbols") {
        let keys: String = added
            .iter()
            .enumerate()
            .map(|(i, (_, sym))| {
                format!("\n\tkey <GP{i}> {{ [ {} ] }};", xkb::keysym_get_name(*sym))
            })
            .collect();
        text.insert_str(at, &keys);
    }
    if let Some(at) = close(&text, "xkb_keycodes") {
        let codes: String = added
            .iter()
            .enumerate()
            .map(|(i, (code, _))| format!("\n\t<GP{i}> = {code};"))
            .collect();
        text.insert_str(at, &codes);
    }
    text
}

fn named(key: Key) -> u32 {
    match key {
        Key::Enter => keysyms::KEY_Return,
        Key::Tab => keysyms::KEY_Tab,
        Key::Backspace => keysyms::KEY_BackSpace,
        Key::Esc => keysyms::KEY_Escape,
        Key::Up => keysyms::KEY_Up,
        Key::Down => keysyms::KEY_Down,
        Key::Left => keysyms::KEY_Left,
        Key::Right => keysyms::KEY_Right,
        Key::Home => keysyms::KEY_Home,
        Key::End => keysyms::KEY_End,
        Key::PageUp => keysyms::KEY_Prior,
        Key::PageDown => keysyms::KEY_Next,
        Key::Insert => keysyms::KEY_Insert,
        Key::Delete => keysyms::KEY_Delete,
        Key::F(n) => keysyms::KEY_F1 + n.saturating_sub(1) as u32,
        Key::Menu => keysyms::KEY_Menu,
        Key::Char(_) => keysyms::KEY_NoSymbol,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Evdev codes of the US layout.
    const KEY_A: u32 = 30;
    const KEY_1: u32 = 2;
    const KEY_LEFTSHIFT: u32 = 42;
    const KEY_LEFTCTRL: u32 = 29;
    const KEY_ENTER: u32 = 28;

    #[test]
    fn shifted_symbols_hold_shift() {
        let keymap = Keymap::us();
        let bang = keymap.stroke(Key::Char('!'), Mods::default()).unwrap();
        assert_eq!((bang.code, bang.mod_keys), (KEY_1, vec![KEY_LEFTSHIFT]));
        let upper = keymap.stroke(Key::Char('A'), Mods::default()).unwrap();
        assert_eq!((upper.code, upper.mod_keys), (KEY_A, vec![KEY_LEFTSHIFT]));
    }

    #[test]
    fn modifiers_and_named_keys() {
        let keymap = Keymap::us();
        let ctrl = Mods {
            ctrl: true,
            ..Mods::default()
        };
        let ctrl_a = keymap.stroke(Key::Char('a'), ctrl).unwrap();
        assert_eq!((ctrl_a.code, ctrl_a.mod_keys), (KEY_A, vec![KEY_LEFTCTRL]));
        assert_ne!(ctrl_a.mods_mask, 0);
        assert_eq!(
            keymap.stroke(Key::Enter, Mods::default()).unwrap().code,
            KEY_ENTER
        );
    }

    #[test]
    fn characters_outside_the_layout_get_their_own_key() {
        let mut keymap = Keymap::us();
        assert!(keymap.stroke(Key::Char('é'), Mods::default()).is_none());
        assert!(keymap.learn(Key::Char('é')));
        assert!(keymap.learn(Key::Char('ç')));
        assert!(!keymap.learn(Key::Char('é')));
        let e = keymap.stroke(Key::Char('é'), Mods::default()).unwrap();
        let cedilla = keymap.stroke(Key::Char('ç'), Mods::default()).unwrap();
        assert!(e.mod_keys.is_empty() && e.code != cedilla.code);
        // The uploaded keymap types them on those keys.
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let compiled = xkb::Keymap::new_from_string(
            &context,
            keymap.text.clone(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .unwrap();
        let state = xkb::State::new(&compiled);
        assert_eq!(state.key_get_utf8((e.code + 8).into()), "é");
        assert_eq!(state.key_get_utf8((cedilla.code + 8).into()), "ç");
    }
}
