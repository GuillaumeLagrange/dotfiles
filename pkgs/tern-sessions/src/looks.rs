//! Each session's colour and its place in the order sessions are listed in.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Swatch {
    pub name: String,
    /// `#rrggbb`.
    pub color: String,
}

impl Swatch {
    /// The colour at half brightness, opaque: unlike an alpha, the wallpaper does not show through.
    pub fn dimmed(&self) -> String {
        let byte = |i: usize| {
            let hex = self.color.strip_prefix('#')?;
            u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()
        };
        match (byte(0), byte(2), byte(4)) {
            (Some(r), Some(g), Some(b)) => format!("#{:02x}{:02x}{:02x}", r / 2, g / 2, b / 2),
            _ => self.color.clone(),
        }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// A palette swatch's name.
    pub color: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Registry {
    pub sessions: Vec<Entry>,
}

impl Registry {
    pub fn get(&self, name: &str) -> Option<&Entry> {
        self.sessions.iter().find(|e| e.name == name)
    }

    pub fn swatch<'a>(&self, name: &str, palette: &'a [Swatch]) -> Option<&'a Swatch> {
        let color = self.get(name)?.color.as_deref()?;
        palette.iter().find(|s| s.name == color)
    }

    /// Adds `name` if it is missing, and gives it the colour the fewest others have when
    /// it has none of the palette. Ties go to palette order.
    pub fn ensure(&mut self, name: &str, palette: &[Swatch]) {
        if self.swatch(name, palette).is_some() {
            return;
        }
        let mut used: HashMap<&str, usize> = HashMap::new();
        for color in self.sessions.iter().filter_map(|e| e.color.as_deref()) {
            *used.entry(color).or_default() += 1;
        }
        let pick = palette
            .iter()
            .min_by_key(|s| used.get(s.name.as_str()).copied().unwrap_or(0))
            .map(|s| s.name.clone());
        self.entry(name).color = pick;
    }

    pub fn set_color(&mut self, name: &str, color: &str, palette: &[Swatch]) -> bool {
        let known = palette.iter().any(|s| s.name == color);
        if known {
            self.entry(name).color = Some(color.to_owned());
        }
        known
    }

    fn entry(&mut self, name: &str) -> &mut Entry {
        let at = self.sessions.iter().position(|e| e.name == name);
        let at = at.unwrap_or_else(|| {
            self.sessions.push(Entry {
                name: name.to_owned(),
                color: None,
            });
            self.sessions.len() - 1
        });
        &mut self.sessions[at]
    }

    /// A name's place in the order; unknown ones last.
    pub fn place(&self, name: &str) -> usize {
        self.sessions
            .iter()
            .position(|e| e.name == name)
            .unwrap_or(usize::MAX)
    }
}

/// A window rule per session: its windows bordered in its colour, in place of the focus ring.
pub fn niri_rules(registry: &Registry, palette: &[Swatch]) -> String {
    let mut out =
        String::from("// Written by tern-sessions: each session's windows in its colour.\n");
    for entry in &registry.sessions {
        let Some(swatch) = registry.swatch(&entry.name, palette) else {
            continue;
        };
        let title = format!("^{}( \\| |$)", regex_escape(&entry.name));
        out.push_str(&format!(
            "window-rule {{\n    match app-id=\"^so\\\\.stencil\\\\.tern$\" title={}\n    focus-ring {{\n        off\n    }}\n    border {{\n        on\n        width 2\n        active-color \"{}\"\n        inactive-color \"{}\"\n    }}\n}}\n",
            kdl_string(&title),
            swatch.color,
            swatch.dimmed(),
        ));
    }
    out
}

fn regex_escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if r"\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn kdl_string(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> Vec<Swatch> {
        ["red", "green"]
            .iter()
            .enumerate()
            .map(|(i, name)| Swatch {
                name: (*name).into(),
                color: format!("#80000{i}"),
            })
            .collect()
    }

    #[test]
    fn a_new_session_takes_the_least_used_colour_and_keeps_it() {
        let mut r = Registry::default();
        for name in ["a", "b", "c", "a"] {
            r.ensure(name, &palette());
        }
        let colors: Vec<_> = r.sessions.iter().map(|e| e.color.as_deref()).collect();
        assert_eq!(colors, [Some("red"), Some("green"), Some("red")]);
        assert!(!r.set_color("a", "mauve", &palette()));
        assert_eq!(r.get("a").unwrap().color.as_deref(), Some("red"));
    }

    #[test]
    fn a_colour_the_palette_dropped_is_reassigned() {
        let mut r = Registry {
            sessions: vec![Entry {
                name: "a".into(),
                color: Some("pink".into()),
            }],
        };
        r.ensure("a", &palette());
        assert_eq!(r.get("a").unwrap().color.as_deref(), Some("red"));
    }

    #[test]
    fn niri_matches_the_session_and_not_one_it_prefixes() {
        let mut r = Registry::default();
        r.ensure("my.app", &palette());
        let rules = niri_rules(&r, &palette());
        assert!(rules.contains(r#"title="^my\\.app( \\| |$)""#), "{rules}");
        assert!(rules.contains("active-color \"#800000\""), "{rules}");
        assert!(rules.contains("inactive-color \"#400000\""), "{rules}");
    }
}
