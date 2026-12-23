//! gibus' sessions, then zellij's, live and resurrectable, each in zellij-sessions' order: zsm's
//! picker. A gibus session's id is its name after `gibus:`.

use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use launcher_core::{Action, Ctx, Entry, Icon, Mode, Outcome, Source, Status};
use zellij_sessions::Store;

use crate::argv;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Listed {
    name: String,
    exited: bool,
    gibus: bool,
}

#[derive(Default)]
struct State {
    entries: Arc<Vec<Entry>>,
    status: Option<Status>,
    /// Bumped by each refresh; an older refresh's result is dropped.
    generation: u64,
}

pub struct Sessions {
    state: Arc<Mutex<State>>,
    actions: Arc<[Action]>,
    gibus_actions: Arc<[Action]>,
    new_actions: Arc<[Action]>,
}

impl Default for Sessions {
    fn default() -> Self {
        Self::new()
    }
}

impl Sessions {
    pub fn new() -> Sessions {
        Sessions {
            state: Arc::default(),
            actions: Arc::from(vec![
                Action::new("open", "Open", Some("Return")),
                Action::new("here", "Open in a new window", Some("Alt+Return")),
                Action::new("restart", "Restart", Some("Ctrl+R")),
                Action::new("delete", "Delete session", Some("Shift+Delete")),
            ]),
            gibus_actions: Arc::from(vec![
                Action::new("open", "Open", Some("Return")),
                Action::new("here", "Open in a new window", Some("Alt+Return")),
                Action::new("delete", "End session", Some("Shift+Delete")),
            ]),
            new_actions: Arc::from(vec![
                Action::new("open", "Create", Some("Return")),
                Action::new("zellij", "Create in zellij", Some("Alt+Return")),
            ]),
        }
    }

    fn refresh(&self, ctx: &Ctx) {
        let generation = {
            let mut state = self.state.lock().unwrap();
            state.generation += 1;
            if state.entries.is_empty() {
                state.status = Some(Status::loading("Listing sessions…"));
            }
            state.generation
        };
        let (state, ctx) = (self.state.clone(), ctx.clone());
        let (actions, gibus) = (self.actions.clone(), self.gibus_actions.clone());
        std::thread::spawn(move || {
            let result =
                listing().map(|listed| entries(listed, &Store::from_env(), &actions, &gibus));
            let mut state = state.lock().unwrap();
            if state.generation != generation {
                return;
            }
            match result {
                Ok(entries) => {
                    state.entries = Arc::new(entries);
                    state.status = None;
                }
                Err(err) => state.status = Some(Status::error(format!("{err:#}"))),
            }
            drop(state);
            ctx.updated(Mode::Sessions);
        });
    }

    fn remove(&self, name: &str) {
        let mut state = self.state.lock().unwrap();
        let entries: Vec<Entry> = state
            .entries
            .iter()
            .filter(|e| e.id != name)
            .cloned()
            .collect();
        state.entries = Arc::new(entries);
    }

    /// Sets the session's colour in zellij-sessions' registry, which recolours its zellij,
    /// niri border and bar dot, and shows the new one on its row at once.
    fn set_color(&self, name: &str, swatch: &str) -> Outcome {
        let color = Store::from_env().update(|registry, palette| {
            if !registry.set_color(name, swatch, palette) {
                return None;
            }
            registry.swatch(name, palette).map(|s| s.color.clone())
        });
        let color = match color {
            Ok(Some(color)) => color,
            Ok(None) => return Outcome::Error(format!("no colour {swatch}")),
            Err(err) => return Outcome::Error(format!("Could not recolour {name}: {err}")),
        };
        // Refused by a session only zellij has: it follows the registry.
        let _ = gibus(&["--session", name, "accent", &color]);
        let mut state = self.state.lock().unwrap();
        let entries: Vec<Entry> = state
            .entries
            .iter()
            .map(|e| {
                let mut e = e.clone();
                if e.title == name {
                    e.color = Some(color.clone());
                }
                e
            })
            .collect();
        state.entries = Arc::new(entries);
        Outcome::Stay
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "-_.".contains(c))
}

impl Source for Sessions {
    fn mode(&self) -> Mode {
        Mode::Sessions
    }

    fn open(&mut self, ctx: &Ctx) {
        self.refresh(ctx);
    }

    fn entries(&self) -> Arc<Vec<Entry>> {
        self.state.lock().unwrap().entries.clone()
    }

    fn status(&self) -> Option<Status> {
        self.state.lock().unwrap().status.clone()
    }

    fn extra(&self, query: &str) -> Vec<Entry> {
        let name = query.trim();
        if !valid_name(name)
            || self
                .state
                .lock()
                .unwrap()
                .entries
                .iter()
                .any(|e| e.id.strip_prefix("gibus:") == Some(name))
        {
            return Vec::new();
        }
        let mut entry = Entry::new(
            format!("new:{name}"),
            format!("New session «{name}»"),
            self.new_actions.clone(),
        );
        entry.icon = Icon::Glyph("sessions".into());
        vec![entry]
    }

    fn activate(&mut self, id: &str, action: &str, ctx: &Ctx) -> Outcome {
        if let Some(name) = id.strip_prefix("new:") {
            return match action {
                "zellij" => ctx.spawn(&argv(&["zellij-attach", "--focus", name])),
                _ => ctx.spawn(&argv(&["gibus-open", name])),
            };
        }
        if let Some(name) = id.strip_prefix("gibus:") {
            return match action {
                "open" => ctx.spawn(&argv(&["gibus-open", name])),
                "here" => ctx.spawn(&argv(&["gibus-open", "--new", name])),
                "delete" => match gibus(&["kill", name]) {
                    Ok(_) => {
                        self.remove(id);
                        Outcome::Stay
                    }
                    Err(err) => Outcome::Error(format!("Could not end {name}: {err:#}")),
                },
                other => match other.strip_prefix("color:") {
                    Some(swatch) => self.set_color(name, swatch),
                    None => Outcome::Error(format!("unknown action {other}")),
                },
            };
        }
        let name = id;
        match action {
            "open" => ctx.spawn(&argv(&["zellij-attach", "--focus", name])),
            "here" => {
                // xdg-terminal-exec takes the window's app id; zellij-attach in a zellij-session
                // window attaches in place even when another window shows the session.
                let mut args = Vec::new();
                if ctx
                    .config
                    .terminal
                    .first()
                    .is_some_and(|t| t.ends_with("xdg-terminal-exec"))
                {
                    args.push("--app-id=zellij-session".to_owned());
                }
                args.extend(argv(&["zellij-attach", name]));
                ctx.spawn_in_terminal(&args)
            }
            "restart" => {
                let (name, ctx) = (name.to_owned(), ctx.clone());
                std::thread::spawn(move || {
                    let result = restart(&name).and_then(|()| {
                        match ctx.spawn(&argv(&["zellij-attach", "--focus", &name])) {
                            Outcome::Error(err) => Err(anyhow::anyhow!(err)),
                            _ => Ok(()),
                        }
                    });
                    if let Err(err) = result {
                        ctx.notify(&format!("Could not restart {name}"), &format!("{err:#}"));
                    }
                });
                Outcome::Close
            }
            "delete" => {
                self.remove(name);
                let (owned, ctx2) = (name.to_owned(), ctx.clone());
                let this = Sessions {
                    state: self.state.clone(),
                    actions: self.actions.clone(),
                    gibus_actions: self.gibus_actions.clone(),
                    new_actions: self.new_actions.clone(),
                };
                std::thread::spawn(move || {
                    if let Err(err) = delete(&owned) {
                        ctx2.notify(&format!("Could not delete {owned}"), &format!("{err:#}"));
                    }
                    this.refresh(&ctx2);
                });
                Outcome::Stay
            }
            other => match other.strip_prefix("color:") {
                Some(swatch) => self.set_color(name, swatch),
                None => Outcome::Error(format!("unknown action {other}")),
            },
        }
    }
}

fn zellij(args: &[&str]) -> Result<std::process::Output> {
    Command::new("zellij")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running zellij {}", args.join(" ")))
}

fn gibus(args: &[&str]) -> Result<String> {
    let out = Command::new("gibus")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running gibus {}", args.join(" ")))?;
    if !out.status.success() {
        anyhow::bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// gibus' sessions; none where it is not built.
fn gibus_sessions() -> Vec<Listed> {
    let list = gibus(&["list", "--json"]).unwrap_or_default();
    let list: Vec<serde_json::Value> = serde_json::from_str(&list).unwrap_or_default();
    list.iter()
        .filter_map(|session| session["name"].as_str())
        .map(|name| Listed {
            name: name.to_owned(),
            exited: false,
            gibus: true,
        })
        .collect()
}

fn list_once() -> Result<Vec<Listed>> {
    // No sessions at all is a non-zero exit, not a failure to answer.
    let out = zellij(&["list-sessions", "--no-formatting"])?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let name = line.split_whitespace().next()?;
            Some(Listed {
                name: name.to_owned(),
                exited: line.contains("EXITED"),
                gibus: false,
            })
        })
        .collect())
}

/// Two listings merged: zellij's can leave a live session out, so a session either shows
/// live is live.
fn listing() -> Result<Vec<Listed>> {
    let mut merged: Vec<Listed> = list_once()?;
    for listed in list_once()? {
        match merged.iter_mut().find(|l| l.name == listed.name) {
            Some(known) => known.exited &= listed.exited,
            None => merged.push(listed),
        }
    }
    merged.extend(gibus_sessions());
    Ok(merged)
}

fn entries(
    listed: Vec<Listed>,
    store: &Store,
    actions: &Arc<[Action]>,
    gibus_actions: &Arc<[Action]>,
) -> Vec<Entry> {
    let registry = store.load();
    let palette = store.palette();
    let with_colors = |actions: &Arc<[Action]>| -> Arc<[Action]> {
        if palette.is_empty() {
            return actions.clone();
        }
        let mut colors = Action::new("color", "Colour", Some("Alt+C"));
        colors.menu = palette
            .iter()
            .map(|swatch| {
                let mut label = swatch.name.clone();
                if let Some(first) = label.get_mut(..1) {
                    first.make_ascii_uppercase();
                }
                let mut action = Action::new(&format!("color:{}", swatch.name), &label, None);
                action.color = Some(swatch.color.clone());
                action
            })
            .collect();
        actions.iter().cloned().chain([colors]).collect()
    };
    let (actions, gibus_actions) = (with_colors(actions), with_colors(gibus_actions));
    let mut names: Vec<String> = listed.iter().map(|l| l.name.clone()).collect();
    registry.sort(&mut names);
    let place = |l: &Listed| names.iter().position(|name| *name == l.name);
    let mut listed = listed;
    listed.sort_by_key(|l| (!l.gibus, l.exited, place(l)));
    listed
        .into_iter()
        .map(
            |Listed {
                 name,
                 exited,
                 gibus,
             }| {
                let (id, actions) = if gibus {
                    (format!("gibus:{name}"), &gibus_actions)
                } else {
                    (name.clone(), &actions)
                };
                let mut entry = Entry::new(id, name.clone(), actions.clone());
                entry.icon = Icon::Glyph("sessions".into());
                entry.color = registry.swatch(&name, &palette).map(|s| s.color.clone());
                if gibus {
                    entry.accessory = "gibus".into();
                } else if exited {
                    entry.accessory = "exited".into();
                }
                entry
            },
        )
        .collect()
}

/// Kills the session until several listings in a row agree it is down: the kill can be lost
/// or return early.
fn restart(name: &str) -> Result<()> {
    let mut down = 0;
    for _ in 0..100 {
        let live = list_once()?.iter().any(|l| l.name == name && !l.exited);
        if live {
            down = 0;
            zellij(&["kill-session", name])?;
        } else {
            down += 1;
            if down >= 3 {
                return Ok(());
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    anyhow::bail!("{name} did not stop")
}

fn delete(name: &str) -> Result<()> {
    let out = zellij(&["delete-session", "--force", name])?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    // Nothing to delete is the state being asked for.
    if !out.status.success() && !stderr.contains("not found") {
        anyhow::bail!("{}", stderr.trim());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Fixture;

    const GIBUS: &str = r#"#!/bin/sh
echo "$*" >> "$STUB_LOG/gibus"
[ "$1" != list ] || echo '[{"name":"lab","windows":0,"tabs":[]}]'
"#;

    const ZELLIJ: &str = r#"#!/bin/sh
echo "$*" >> "$STUB_LOG/zellij"
case "$1" in
list-sessions)
  n=$(cat "$STUB_LOG/count" 2>/dev/null || echo 0); n=$((n + 1)); echo $n > "$STUB_LOG/count"
  if [ -e "$STUB_LOG/killed" ]; then
    echo "work [Created 1h ago] (EXITED - attach to resurrect)"
  elif [ "$n" = 1 ]; then
    echo "work [Created 1h ago]"
  else
    echo "work [Created 1h ago]"; echo "alpha [Created 2h ago] (current)"
  fi
  echo "zeta [Created 1d ago]"
  echo "old [Created 3d ago] (EXITED - attach to resurrect)"
  ;;
kill-session) touch "$STUB_LOG/killed" ;;
delete-session) ;;
esac
"#;

    fn fixture() -> Fixture {
        let fx = Fixture::new(&[Mode::Sessions]);
        fx.stub("zellij", ZELLIJ);
        fx.stub("gibus", GIBUS);
        fx.write(
            "config/zellij-sessions/palette.json",
            r##"[{"name":"red","color":"#ff0000"},{"name":"blue","color":"#0000ff"}]"##,
        );
        fx.write(
            "state/zellij-sessions/sessions.json",
            r#"{"sessions":[{"name":"zeta","color":"blue"},{"name":"old"},{"name":"work","color":"red"}]}"#,
        );
        fx
    }

    fn opened(fx: &Fixture) -> Sessions {
        let mut source = Sessions::new();
        source.open(&fx.ctx);
        assert!(fx
            .handles
            .wait_updated(Mode::Sessions, Duration::from_secs(10)));
        source
    }

    #[test]
    fn lists_in_registry_order_live_first_and_keeps_a_session_one_listing_missed() {
        let fx = fixture();
        let source = opened(&fx);
        let entries = source.entries();
        let rows: Vec<(&str, Option<&str>, &str)> = entries
            .iter()
            .map(|e| (e.title.as_str(), e.color.as_deref(), e.accessory.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("lab", None, "gibus"),
                ("zeta", Some("#0000ff"), ""),
                ("work", Some("#ff0000"), ""),
                ("alpha", None, ""),
                ("old", None, "exited"),
            ]
        );
        assert_eq!(entries[0].icon, Icon::Glyph("sessions".into()));
        assert_eq!(source.status(), None);
    }

    #[test]
    fn actions_hand_their_argv_to_niri() {
        let fx = fixture();
        let mut source = opened(&fx);
        assert_eq!(source.activate("work", "open", &fx.ctx), Outcome::Close);
        assert_eq!(source.activate("work", "here", &fx.ctx), Outcome::Close);
        assert_eq!(
            source.activate("new:fresh", "open", &fx.ctx),
            Outcome::Close
        );
        assert_eq!(
            source.activate("new:fresh", "zellij", &fx.ctx),
            Outcome::Close
        );
        assert_eq!(
            fx.spawned(),
            [
                "zellij-attach --focus work",
                "xdg-terminal-exec --app-id=zellij-session zellij-attach work",
                "gibus-open fresh",
                "zellij-attach --focus fresh",
            ]
        );
    }

    #[test]
    fn a_new_session_row_only_for_an_unlisted_valid_name() {
        let fx = fixture();
        let source = opened(&fx);
        let extra = source.extra(" fresh ");
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].id, "new:fresh");
        assert_eq!(extra[0].title, "New session «fresh»");
        assert!(source.extra("lab").is_empty());
        // zellij having one of that name does not keep gibus from it.
        assert_eq!(source.extra("work").len(), 1);
        assert!(source.extra("two words").is_empty());
        assert!(source.extra("").is_empty());
    }

    #[test]
    fn restart_kills_until_down_then_attaches() {
        let fx = fixture();
        let mut source = opened(&fx);
        assert_eq!(source.activate("work", "restart", &fx.ctx), Outcome::Close);
        let spawned = fx.wait_spawned(1);
        assert_eq!(spawned, ["zellij-attach --focus work"]);
        let calls = fx.log("zellij");
        assert_eq!(
            calls.iter().filter(|c| *c == "kill-session work").count(),
            1
        );
    }

    #[test]
    fn delete_removes_the_row_and_runs_delete_session() {
        let fx = fixture();
        let mut source = opened(&fx);
        assert_eq!(source.activate("old", "delete", &fx.ctx), Outcome::Stay);
        assert!(source.entries().iter().all(|e| e.id != "old"));
        assert!(fx
            .handles
            .wait_updated(Mode::Sessions, Duration::from_secs(10)));
        assert!(fx
            .log("zellij")
            .contains(&"delete-session --force old".to_owned()));
    }

    #[test]
    fn the_colour_submenu_lists_the_palette_and_sets_the_picked_one() {
        let fx = fixture();
        let mut source = opened(&fx);
        let color = |source: &Sessions| {
            source
                .entries()
                .iter()
                .find(|e| e.id == "work")
                .and_then(|e| e.color.clone())
        };
        let entries = source.entries();
        let menu = &entries[0].actions.last().unwrap().menu;
        let listed: Vec<(&str, &str, Option<&str>)> = menu
            .iter()
            .map(|a| (a.id.as_str(), a.label.as_str(), a.color.as_deref()))
            .collect();
        assert_eq!(
            listed,
            [
                ("color:red", "Red", Some("#ff0000")),
                ("color:blue", "Blue", Some("#0000ff")),
            ]
        );
        assert_eq!(
            source.activate("work", "color:blue", &fx.ctx),
            Outcome::Stay
        );
        assert_eq!(color(&source).as_deref(), Some("#0000ff"));
        let registry = Store::from_env().load();
        assert_eq!(
            registry.get("work").and_then(|e| e.color.as_deref()),
            Some("blue")
        );
        assert!(matches!(
            source.activate("work", "color:mauve", &fx.ctx),
            Outcome::Error(_)
        ));
        assert_eq!(color(&source).as_deref(), Some("#0000ff"));
    }
    #[test]
    fn a_gibus_session_is_opened_recoloured_and_ended_by_gibus() {
        let fx = fixture();
        let mut source = opened(&fx);
        let id = "gibus:lab";
        assert_eq!(source.activate(id, "open", &fx.ctx), Outcome::Close);
        assert_eq!(source.activate(id, "here", &fx.ctx), Outcome::Close);
        assert_eq!(fx.spawned(), ["gibus-open lab", "gibus-open --new lab"]);
        assert_eq!(source.activate(id, "color:blue", &fx.ctx), Outcome::Stay);
        assert_eq!(source.entries()[0].color.as_deref(), Some("#0000ff"));
        assert_eq!(source.activate(id, "delete", &fx.ctx), Outcome::Stay);
        assert!(source.entries().iter().all(|e| e.id != id));
        assert_eq!(
            fx.log("gibus")[1..],
            ["--session lab accent #0000ff", "kill lab"]
        );
        assert!(!fx.log("zellij").iter().any(|call| call.contains("lab")));
    }
}
