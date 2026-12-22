//! Work to pick up: wt's sessions, read from the file system on every open, then the other
//! Tern sessions. Picking one goes to its window, starting it if need be.

use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use anyhow::{bail, Context, Result};
use launcher_core::{Action, Ctx, Entry, Icon, Mode, Outcome, Source, Status};
use serde::Deserialize;
use tern_sessions::{valid_name, Tern};

use crate::argv;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    /// wt, on a machine that has it.
    pub wt: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Listed {
    id: String,
    title: Option<String>,
    members: Vec<Member>,
}

#[derive(Debug, Deserialize)]
struct Member {
    repo: String,
    branch: Option<String>,
}

#[derive(Default)]
struct State {
    entries: Arc<Vec<Entry>>,
    status: Option<Status>,
    /// Bumped by each refresh; an older refresh's result is dropped.
    generation: u64,
}

pub struct Sessions {
    config: Config,
    state: Arc<Mutex<State>>,
}

impl Sessions {
    pub fn new(config: Config) -> Sessions {
        Sessions {
            config,
            state: Arc::default(),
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
        let (state, config, ctx) = (self.state.clone(), self.config.clone(), ctx.clone());
        std::thread::spawn(move || {
            let result = entries(&config);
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

    /// Recolours the session's Tern, niri border and bar dot, and its row at once.
    fn set_color(&self, name: &str, swatch: &str) -> Outcome {
        let color = tern().and_then(|tern| {
            tern.update(|registry, palette| {
                if !registry.set_color(name, swatch, palette) {
                    return None;
                }
                registry.swatch(name, palette).map(|s| s.color.clone())
            })
        });
        let color = match color {
            Ok(Some(color)) => color,
            Ok(None) => return Outcome::Error(format!("no colour {swatch}")),
            Err(err) => return Outcome::Error(format!("Could not recolour {name}: {err:#}")),
        };
        let mut state = self.state.lock().unwrap();
        for entry in Arc::make_mut(&mut state.entries) {
            if entry.id == name {
                entry.color = Some(color.clone());
            }
        }
        Outcome::Stay
    }
}

fn tern() -> Result<Tern> {
    Tern::configured().context("Tern is not set up on this machine")
}

fn run(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {program}"))?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Running sessions first, each group in the registry's order, then by name.
fn entries(config: &Config) -> Result<Vec<Entry>> {
    let tern = tern()?;
    let actions = actions(&tern);
    let mut rows: Vec<Entry> = Vec::new();
    if let Some(wt) = &config.wt {
        let listed: Vec<Listed> =
            serde_json::from_str(&run(wt, &["ls", "--json"])?).context("parsing `wt ls --json`")?;
        for session in listed {
            let mut entry = Entry::new(session.id.clone(), session.id, actions.clone());
            let repos: Vec<&str> = session.members.iter().map(|m| m.repo.as_str()).collect();
            entry.subtitle = [session.title.unwrap_or_default(), repos.join(", ")]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let branches: Vec<&str> = session
                .members
                .iter()
                .filter_map(|m| m.branch.as_deref())
                .collect();
            entry.keywords = branches.join(" ");
            rows.push(entry);
        }
        let main = run(wt, &["main"])?;
        let mut entry = Entry::new(main.clone(), main, actions.clone());
        entry.subtitle = "main checkout".into();
        rows.push(entry);
    }
    for name in tern.names() {
        if rows.iter().any(|row| row.id == name) {
            continue;
        }
        let mut entry = Entry::new(name.clone(), name.clone(), actions.clone());
        entry.subtitle = tern.root(&name).unwrap_or_default().display().to_string();
        rows.push(entry);
    }
    let mut registry = tern.registry();
    let colorless = |row: &Entry| registry.swatch(&row.id, tern.palette()).is_none();
    if rows.iter().any(colorless) {
        registry = tern.update(|registry, palette| {
            for row in &rows {
                registry.ensure(&row.id, palette);
            }
            registry.clone()
        })?;
    }
    let mut rows: Vec<(bool, Entry)> = rows
        .into_iter()
        .map(|mut entry| {
            let live = tern.is_live(&entry.id);
            entry.icon = Icon::Glyph("sessions".into());
            entry.color = registry
                .swatch(&entry.id, tern.palette())
                .map(|s| s.color.clone());
            if !live {
                entry.accessory = "stopped".into();
            }
            (!live, entry)
        })
        .collect();
    rows.sort_by_cached_key(|(stopped, e)| (*stopped, registry.place(&e.id), e.id.clone()));
    Ok(rows.into_iter().map(|(_, entry)| entry).collect())
}

fn actions(tern: &Tern) -> Arc<[Action]> {
    let mut colors = Action::new("color", "Colour", Some("Alt+C"));
    colors.menu = tern
        .palette()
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
    Arc::from(vec![
        Action::new("open", "Open", Some("Return")),
        Action::new("restart", "Restart", Some("Ctrl+R")),
        Action::new("delete", "End session", Some("Shift+Delete")),
        colors,
    ])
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
        if !valid_name(name) || self.entries().iter().any(|e| e.id == name) {
            return Vec::new();
        }
        let mut entry = Entry::new(
            format!("new:{name}"),
            format!("New session «{name}»"),
            Arc::from(vec![Action::new("open", "Create", Some("Return"))]),
        );
        entry.icon = Icon::Glyph("sessions".into());
        vec![entry]
    }

    fn activate(&mut self, id: &str, action: &str, ctx: &Ctx) -> Outcome {
        let name = id.strip_prefix("new:").unwrap_or(id);
        match action {
            "open" | "restart" => ctx.spawn(&argv(&["tern-sessions", action, name])),
            "delete" => {
                let (name, ctx) = (name.to_owned(), ctx.clone());
                let this = Sessions {
                    config: self.config.clone(),
                    state: self.state.clone(),
                };
                std::thread::spawn(move || {
                    if let Err(err) = tern().and_then(|tern| tern.delete(&name)) {
                        ctx.notify(&format!("Could not end {name}"), &format!("{err:#}"));
                    }
                    this.refresh(&ctx);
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::testing::Fixture;

    const WT: &str = r#"#!/bin/sh
case "$*" in
"ls --json") echo '[{"id":"runners","title":null,"path":"/w/runners","members":[{"repo":"app","branch":"cod-1"},{"repo":"lib","branch":null}]},
  {"id":"fresh","title":"New idea","path":"/w/fresh","members":[]}]' ;;
main) echo work-main ;;
esac
"#;

    fn fixture() -> Fixture {
        let fx = Fixture::new(&[Mode::Sessions]);
        fx.stub("wt", WT);
        fx.write(
            "config/tern-sessions/config.json",
            r##"{"tern":"/no/tern","palette":[{"name":"red","color":"#ff0000"},{"name":"blue","color":"#0000ff"}]}"##,
        );
        fx.write(
            "state/tern-sessions/sessions.json",
            r#"{"sessions":[{"name":"dotfiles","color":"blue"},{"name":"runners","color":"red"}]}"#,
        );
        fx.write("state/tern-sessions/dotfiles/root", "/home/me/dotfiles\n");
        fx.write("state/tern-sessions/runners/root", "/w/runners\n");
        fx
    }

    /// Stands in for a session's daemon.
    fn live(fx: &Fixture, name: &str) -> std::os::unix::net::UnixListener {
        let socket = format!("state/tern-sessions/{name}/daemon.sock");
        std::os::unix::net::UnixListener::bind(fx.root().join(socket)).unwrap()
    }

    fn opened(fx: &Fixture) -> Sessions {
        let mut source = Sessions::new(Config {
            wt: Some("wt".into()),
        });
        source.open(&fx.ctx);
        assert!(fx
            .handles
            .wait_updated(Mode::Sessions, Duration::from_secs(10)));
        assert_eq!(source.status(), None);
        source
    }

    #[test]
    fn lists_wts_sessions_and_the_others_running_ones_first() {
        let fx = fixture();
        let _daemon = live(&fx, "runners");
        let source = opened(&fx);
        let entries = source.entries();
        let rows: Vec<(&str, &str, Option<&str>, &str)> = entries
            .iter()
            .map(|e| {
                let color = e.color.as_deref();
                (e.id.as_str(), e.subtitle.as_str(), color, &*e.accessory)
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("runners", "app, lib", Some("#ff0000"), ""),
                ("dotfiles", "/home/me/dotfiles", Some("#0000ff"), "stopped"),
                ("fresh", "New idea", Some("#ff0000"), "stopped"),
                ("work-main", "main checkout", Some("#0000ff"), "stopped"),
            ]
        );
        assert_eq!(entries[0].keywords, "cod-1");
    }

    #[test]
    fn lists_terns_sessions_where_there_is_no_wt() {
        let fx = fixture();
        let mut source = Sessions::new(Config::default());
        source.open(&fx.ctx);
        assert!(fx
            .handles
            .wait_updated(Mode::Sessions, Duration::from_secs(10)));
        let entries = source.entries();
        let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["dotfiles", "runners"]);
    }

    #[test]
    fn open_restart_and_create_go_through_niri() {
        let fx = fixture();
        fx.stub("tern-sessions", "#!/bin/sh\n");
        let mut source = opened(&fx);
        for (id, action) in [
            ("runners", "open"),
            ("runners", "restart"),
            ("new:idea", "open"),
        ] {
            assert_eq!(source.activate(id, action, &fx.ctx), Outcome::Close);
        }
        assert_eq!(
            fx.spawned(),
            [
                "tern-sessions open runners",
                "tern-sessions restart runners",
                "tern-sessions open idea",
            ]
        );
    }

    #[test]
    fn a_new_session_row_only_for_an_unlisted_valid_name() {
        let fx = fixture();
        let source = opened(&fx);
        let extra = source.extra(" idea ");
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].id, "new:idea");
        for taken_or_invalid in ["runners", "two words", "a/b", ""] {
            assert!(source.extra(taken_or_invalid).is_empty());
        }
    }

    #[test]
    fn ending_a_session_forgets_an_ad_hoc_one_and_keeps_wts() {
        let fx = fixture();
        let mut source = opened(&fx);
        for name in ["dotfiles", "runners"] {
            assert_eq!(source.activate(name, "delete", &fx.ctx), Outcome::Stay);
            assert!(fx
                .handles
                .wait_updated(Mode::Sessions, Duration::from_secs(10)));
        }
        let entries = source.entries();
        let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["runners", "fresh", "work-main"]);
    }

    #[test]
    fn the_colour_submenu_lists_the_palette_and_sets_the_picked_one() {
        let fx = fixture();
        let mut source = opened(&fx);
        let menu = source.entries()[0].actions.last().unwrap().menu.clone();
        let labels: Vec<&str> = menu.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, ["Red", "Blue"]);

        assert_eq!(
            source.activate("runners", "color:blue", &fx.ctx),
            Outcome::Stay
        );
        let entries = source.entries();
        let row = entries.iter().find(|e| e.id == "runners").unwrap();
        assert_eq!(row.color.as_deref(), Some("#0000ff"));
        let registry = tern().unwrap().registry();
        assert_eq!(
            registry.get("runners").and_then(|e| e.color.as_deref()),
            Some("blue")
        );
        assert!(matches!(
            source.activate("runners", "color:mauve", &fx.ctx),
            Outcome::Error(_)
        ));
    }
}
