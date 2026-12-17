//! The keys zellij acts on in locked mode, read from its config: they go to zellij even while an
//! embedded app has the keyboard, as they do over a terminal program.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use kdl::{KdlDocument, KdlNode};

fn config_path() -> PathBuf {
    if let Some(file) = std::env::var_os("ZELLIJ_CONFIG_FILE") {
        return file.into();
    }
    if let Some(dir) = std::env::var_os("ZELLIJ_CONFIG_DIR") {
        return PathBuf::from(dir).join("config.kdl");
    }
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_default();
    config.join("zellij/config.kdl")
}

/// The locked-mode keys of the user's zellij config, in niri's key syntax.
pub fn locked_keys() -> Vec<String> {
    let user = std::fs::read_to_string(config_path()).unwrap_or_default();
    let mut keys = Vec::new();
    if !clears_defaults(&user) {
        let defaults = Command::new("zellij")
            .args(["setup", "--dump-config"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        apply(&defaults, &mut keys);
    }
    apply(&user, &mut keys);
    keys
}

fn parse(config: &str) -> Option<KdlDocument> {
    KdlDocument::parse_v1(config)
        .or_else(|_| KdlDocument::parse(config))
        .ok()
}

fn keybinds(doc: &KdlDocument) -> Option<&KdlNode> {
    doc.nodes().iter().find(|n| n.name().value() == "keybinds")
}

fn clears_defaults(config: &str) -> bool {
    parse(config)
        .and_then(|doc| keybinds(&doc)?.entry("clear-defaults")?.value().as_bool())
        .unwrap_or(false)
}

fn strings(node: &KdlNode) -> impl Iterator<Item = &str> {
    node.entries()
        .iter()
        .filter(|e| e.name().is_none())
        .filter_map(|e| e.value().as_string())
}

/// Adds the locked-mode binds of `config` to `keys`, and removes its unbinds.
fn apply(config: &str, keys: &mut Vec<String>) {
    let Some(doc) = parse(config) else {
        return;
    };
    let Some(modes) = keybinds(&doc).and_then(KdlNode::children) else {
        return;
    };
    let add = |key: &str, keys: &mut Vec<String>| {
        if let Some(key) = niri_key(key) {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    };
    let remove = |key: &str, keys: &mut Vec<String>| {
        if let Some(key) = niri_key(key) {
            keys.retain(|k| *k != key);
        }
    };
    for mode in modes.nodes() {
        let name = mode.name().value();
        if name == "unbind" {
            strings(mode).for_each(|key| remove(key, keys));
            continue;
        }
        let locked = match name {
            "locked" | "shared" => true,
            "shared_among" => strings(mode).any(|m| m == "locked"),
            "shared_except" => !strings(mode).any(|m| m == "locked"),
            _ => false,
        };
        let Some(binds) = mode.children().filter(|_| locked) else {
            continue;
        };
        for bind in binds.nodes() {
            match bind.name().value() {
                "bind" => strings(bind).for_each(|key| add(key, keys)),
                "unbind" => strings(bind).for_each(|key| remove(key, keys)),
                _ => {}
            }
        }
    }
}

/// `Alt Shift Tab` (zellij) to `Alt+Shift+Tab` (niri), with xkb names for the key.
fn niri_key(zellij: &str) -> Option<String> {
    let mut parts: Vec<&str> = zellij.split_whitespace().collect();
    let key = parts.pop()?;
    let mut out = String::new();
    for modifier in parts {
        let modifier = match modifier.to_ascii_lowercase().as_str() {
            "ctrl" => "Ctrl",
            "alt" => "Alt",
            "shift" => "Shift",
            "super" => "Super",
            _ => return None,
        };
        out.push_str(modifier);
        out.push('+');
    }
    let named = match key.to_ascii_lowercase().as_str() {
        "left" => Some("Left"),
        "right" => Some("Right"),
        "up" => Some("Up"),
        "down" => Some("Down"),
        "home" => Some("Home"),
        "end" => Some("End"),
        "pageup" => Some("Prior"),
        "pagedown" => Some("Next"),
        "tab" => Some("Tab"),
        "esc" => Some("Escape"),
        "enter" => Some("Return"),
        "backspace" => Some("BackSpace"),
        "delete" | "del" => Some("Delete"),
        "insert" | "ins" => Some("Insert"),
        "space" => Some("space"),
        _ => None,
    };
    if let Some(named) = named {
        out.push_str(named);
        return Some(out);
    }
    let lower = key.to_ascii_lowercase();
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
        out.push_str(&format!("F{n}"));
        return Some(out);
    }
    let mut chars = key.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    // zellij reads an uppercase letter as the letter with Shift.
    if c.is_uppercase() && !out.contains("Shift+") {
        out.push_str("Shift+");
    }
    let c = c.to_lowercase().next()?;
    let sym = xkbcommon::xkb::utf32_to_keysym(c as u32);
    let name = xkbcommon::xkb::keysym_get_name(sym);
    if name.is_empty() || name == "NoSymbol" {
        return None;
    }
    out.push_str(&name);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_written_for_niri() {
        assert_eq!(niri_key("Ctrl b").as_deref(), Some("Ctrl+b"));
        assert_eq!(niri_key("Alt Shift Tab").as_deref(), Some("Alt+Shift+Tab"));
        assert_eq!(niri_key("Alt +").as_deref(), Some("Alt+plus"));
        assert_eq!(niri_key("Alt [").as_deref(), Some("Alt+bracketleft"));
        assert_eq!(niri_key("Alt left").as_deref(), Some("Alt+Left"));
        assert_eq!(niri_key("Alt P").as_deref(), Some("Alt+Shift+p"));
        assert_eq!(niri_key("F12").as_deref(), Some("F12"));
    }

    #[test]
    fn locked_mode_binds_and_unbinds() {
        let config = r#"
keybinds clear-defaults=true {
    locked {
        bind "Ctrl b" { SwitchToMode "normal"; }
    }
    normal {
        bind "c" { NewPane; }
    }
    shared_among "normal" "locked" {
        bind "Alt h" "Alt left" { MoveFocus "left"; }
        bind "Alt x" { CloseFocus; }
    }
    shared_except "locked" "renametab" {
        bind "Ctrl q" { Quit; }
    }
    shared_except "normal" {
        bind "Alt =" { Resize "Increase"; }
        unbind "Alt x"
    }
}
"#;
        assert!(clears_defaults(config));
        let mut keys = Vec::new();
        apply(config, &mut keys);
        assert_eq!(keys, ["Ctrl+b", "Alt+h", "Alt+Left", "Alt+equal"]);
    }
}
