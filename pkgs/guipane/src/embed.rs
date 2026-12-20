//! Embed mode: the app is a regular Wayland client of niri, which draws it inside the terminal
//! window over this pane (niri's `EmbedWindow` request, pkgs/niri/embed-window.patch). Nothing is
//! copied: niri composites the app's own buffers. guipane keeps the pane occupied and tells niri
//! where the pane is, whether it shows, and whether it has the keyboard.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::Duration;

use rustix::event::{poll, PollFd, PollFlags, Timespec};
use serde_json::{json, Value};

use crate::keys::Keymap;
use crate::term::{self, Input, Size};
use crate::wl::Typist;

const POLL: Duration = Duration::from_millis(200);

fn niri(request: &Value) -> Result<Value, String> {
    let path = std::env::var_os("NIRI_SOCKET").ok_or("NIRI_SOCKET is not set")?;
    let mut stream = UnixStream::connect(&path).map_err(|e| format!("niri socket: {e}"))?;
    let mut line = request.to_string();
    line.push('\n');
    stream
        .write_all(line.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut reply = String::new();
    BufReader::new(stream)
        .read_line(&mut reply)
        .map_err(|e| e.to_string())?;
    let reply: Value = serde_json::from_str(&reply).map_err(|e| e.to_string())?;
    match reply.get("Ok") {
        Some(ok) => Ok(ok.clone()),
        None => Err(reply
            .get("Err")
            .and_then(Value::as_str)
            .unwrap_or("niri refused the request")
            .to_owned()),
    }
}

/// Whether niri can embed windows: it knows the request and rejects only the made-up window.
pub fn available() -> bool {
    std::env::var_os("NIRI_SOCKET").is_some()
        && matches!(
            niri(&embed_request(
                Some(0),
                None,
                &Placement {
                    parent: 0,
                    rect: Rect::default(),
                    visible: false,
                    focus: false,
                },
                None,
                &[],
                false
            )),
            Err(e) if e.starts_with("no window with id")
        )
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn embed_request(
    id: Option<u64>,
    pid: Option<u32>,
    at: &Placement,
    focus: Option<bool>,
    parent_keys: &[String],
    no_keyboard: bool,
) -> Value {
    let rect = at.rect;
    json!({"EmbedWindow": {
        "id": id,
        "pid": pid,
        "parent": at.parent,
        "rect": {"x": rect.x, "y": rect.y, "width": rect.w, "height": rect.h},
        "visible": at.visible,
        "focus": focus,
        "parent_keys": parent_keys,
        "no_keyboard": no_keyboard,
    }})
}

/// Where the pane is, in the terminal window, and whether it shows and is focused.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    parent: u64,
    rect: Rect,
    visible: bool,
    focus: bool,
}

fn zellij_json(args: &[&str]) -> Option<Value> {
    let output = Command::new("zellij")
        .arg("action")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    serde_json::from_slice(&output.stdout).ok()
}

/// The terminal window showing this zellij session: zellij titles it after the session.
fn parent_window(windows: &[Value], session: &str) -> Option<Value> {
    let shows_session = |w: &&Value| {
        w["title"]
            .as_str()
            .is_some_and(|t| t == session || t.starts_with(&format!("{session} | ")))
    };
    let mut candidates = windows.iter().filter(shows_session);
    let first = candidates.next()?;
    Some(
        std::iter::once(first)
            .chain(candidates)
            .find(|w| w["is_focused"].as_bool() == Some(true))
            .unwrap_or(first)
            .clone(),
    )
}

fn output_scale(window: &Value) -> Option<f64> {
    let workspaces = niri(&json!("Workspaces")).ok()?;
    let output = workspaces["Workspaces"]
        .as_array()?
        .iter()
        .find(|ws| ws["id"] == window["workspace_id"])?["output"]
        .as_str()?
        .to_owned();
    let outputs = niri(&json!("Outputs")).ok()?;
    outputs["Outputs"][&output]["logical"]["scale"].as_f64()
}

fn placement(pane_id: u64, session: &str, size: Size) -> Option<Placement> {
    let panes = zellij_json(&["list-panes", "-a", "-j"])?;
    let pane = panes
        .as_array()?
        .iter()
        .find(|p| p["is_plugin"] == false && p["id"] == pane_id)?;
    let tabs = zellij_json(&["list-tabs", "-a", "-j"])?;
    let tab = tabs
        .as_array()?
        .iter()
        .find(|t| t["tab_id"] == pane["tab_id"])?;

    let windows = niri(&json!("Windows")).ok()?;
    let parent = parent_window(windows["Windows"].as_array()?, session)?;
    let scale = output_scale(&parent).unwrap_or(1.);
    compute(pane, tab, &parent, scale, size)
}

/// Works out the pane's rectangle in the terminal window from zellij's layout, in cells, and
/// the terminal's cell size. kitty centers its cell grid in the window.
fn compute(pane: &Value, tab: &Value, parent: &Value, scale: f64, size: Size) -> Option<Placement> {
    let win_w = parent["layout"]["window_size"][0].as_f64()?;
    let win_h = parent["layout"]["window_size"][1].as_f64()?;

    let cell_w = size.cell_w as f64 / scale;
    let cell_h = size.cell_h as f64 / scale;
    let cols = tab["display_area_columns"].as_f64()?;
    let rows = tab["display_area_rows"].as_f64()?;
    let origin_x = ((win_w - cols * cell_w) / 2.).max(0.);
    let origin_y = ((win_h - rows * cell_h) / 2.).max(0.);
    let cells = |key: &str| pane[key].as_f64();

    let hidden = pane["is_suppressed"] == true
        || pane["is_collapsed"] == true
        || (tab["is_fullscreen_active"] == true && pane["is_fullscreen"] != true)
        || (tab["are_floating_panes_visible"] == true && pane["is_floating"] != true);
    Some(Placement {
        parent: parent["id"].as_u64()?,
        rect: Rect {
            x: origin_x + cells("pane_content_x")? * cell_w,
            y: origin_y + cells("pane_content_y")? * cell_h,
            w: cells("pane_content_columns")? * cell_w,
            h: cells("pane_content_rows")? * cell_h,
        },
        visible: tab["active"] == true && !hidden,
        focus: pane["is_focused"] == true,
    })
}

/// What to ask of niri's keyboard, from how zellij's focus of the pane changed: the app gets the
/// keyboard when zellij focuses its pane (moving there, its tab coming back), and gives it back
/// when zellij focuses another. Anything else (a resize, a move) leaves the keyboard alone.
fn focus_change(before: Option<&Placement>, now: &Placement) -> Option<bool> {
    let Some(before) = before else {
        return Some(now.focus && now.visible);
    };
    if !now.visible {
        None
    } else if now.focus && (!before.focus || !before.visible || before.parent != now.parent) {
        Some(true)
    } else if !now.focus && before.focus {
        Some(false)
    } else {
        None
    }
}

struct App(Child);

impl Drop for App {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            let _ = rustix::process::kill_process(
                rustix::process::Pid::from_child(&self.0),
                rustix::process::Signal::TERM,
            );
            let _ = self.0.wait();
        }
    }
}

/// Types keys into the app through a virtual keyboard.
struct Replay {
    keymap: Keymap,
    typist: Option<Typist>,
}

impl Replay {
    fn type_inputs(&mut self, inputs: Vec<Input>) {
        if self.typist.is_none() {
            match Typist::connect(&self.keymap) {
                Ok(typist) => self.typist = Some(typist),
                Err(e) => {
                    eprintln!("guipane: virtual keyboard: {e}");
                    return;
                }
            }
        }
        let typist = self.typist.as_ref().unwrap();
        let mut type_key = |key, mods| {
            if self.keymap.learn(key) {
                let _ = typist.set_keymap(&self.keymap.text);
            }
            if let Some(stroke) = self.keymap.stroke(key, mods) {
                typist.key(&stroke);
            }
        };
        for input in inputs {
            match input {
                Input::Key(key, mods) => type_key(key, mods),
                Input::Paste(text) => {
                    for c in text.chars() {
                        let key = match c {
                            '\n' | '\r' => term::Key::Enter,
                            '\t' => term::Key::Tab,
                            c => term::Key::Char(c),
                        };
                        type_key(key, term::Mods::default());
                    }
                }
                Input::Mouse(..) => {}
            }
        }
        typist.flush();
    }
}

pub fn run(
    command: &[std::ffi::OsString],
    no_keyboard: bool,
    log: std::fs::File,
    debug: bool,
) -> Result<ExitCode, String> {
    let pane_id: u64 = std::env::var("ZELLIJ_PANE_ID")
        .ok()
        .and_then(|id| id.parse().ok())
        .ok_or("embedding needs a zellij pane (ZELLIJ_PANE_ID is not set)")?;
    let session =
        std::env::var("ZELLIJ_SESSION_NAME").map_err(|_| "ZELLIJ_SESSION_NAME is not set")?;
    let parent_keys = crate::zellij_keys::locked_keys();

    let child = Command::new(&command[0])
        .args(&command[1..])
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log.try_clone().map_err(|e| e.to_string())?)
        .spawn()
        .map_err(|e| format!("{}: {e}", command[0].to_string_lossy()))?;
    let pid = child.id();
    let mut app = App(child);

    let (signals, signal_writer) = UnixStream::pair().map_err(|e| e.to_string())?;
    signals.set_nonblocking(true).map_err(|e| e.to_string())?;
    for signal in [
        signal_hook::consts::SIGWINCH,
        signal_hook::consts::SIGCHLD,
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGHUP,
    ] {
        let writer = signal_writer.try_clone().map_err(|e| e.to_string())?;
        signal_hook::low_level::pipe::register(signal, writer).map_err(|e| e.to_string())?;
    }
    let quit = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGHUP] {
        signal_hook::flag::register(signal, quit.clone()).map_err(|e| e.to_string())?;
    }

    // zellij writes the pane the keys it does not bind while it focuses the pane, in locked mode,
    // and the app does not have the keyboard: they are typed into the app once it has it.
    let raw = term::RawMode::enter_plain();
    let _ = rustix::stdio::dup2_stderr(rustix::fd::AsFd::as_fd(&log));
    if debug {
        eprintln!("guipane: keys for zellij: {parent_keys:?}");
    }
    let stdin = rustix::stdio::stdin();
    let mut buf = [0u8; 4096];
    let mut decoder = term::Decoder::default();
    let mut typed: Vec<Input> = Vec::new();
    let mut replay = Replay {
        keymap: Keymap::us(),
        typist: None,
    };
    let mut before: Option<Placement> = None;
    let mut asked_zellij_focus = false;

    let status = loop {
        if quit.load(std::sync::atomic::Ordering::Relaxed) {
            break None;
        }
        if let Ok(Some(status)) = app.0.try_wait() {
            break Some(status);
        }

        if let Some(now) = placement(pane_id, &session, term::size()) {
            let mut focus = focus_change(before.as_ref(), &now);
            if no_keyboard {
                typed.clear();
            } else if !typed.is_empty() && now.visible {
                focus = Some(true);
            }
            let request = embed_request(None, Some(pid), &now, focus, &parent_keys, no_keyboard);
            match niri(&request) {
                Ok(reply) => {
                    if debug && (before != Some(now) || focus.is_some()) {
                        eprintln!("guipane: embedded {now:?}, focus {focus:?}: {reply}");
                    }
                    before = Some(now);
                    let has_keyboard = reply["Embedded"]["has_keyboard"] == true;
                    if has_keyboard && !typed.is_empty() {
                        replay.type_inputs(std::mem::take(&mut typed));
                    }
                    // A click gave the app the keyboard: zellij follows.
                    if has_keyboard && !now.focus {
                        if !asked_zellij_focus {
                            let _ = Command::new("zellij")
                                .args(["action", "focus-pane-id", &format!("terminal_{pane_id}")])
                                .stdin(Stdio::null())
                                .stdout(Stdio::null())
                                .stderr(Stdio::null())
                                .status();
                            asked_zellij_focus = true;
                        }
                    } else {
                        asked_zellij_focus = false;
                    }
                }
                Err(e) => eprintln!("guipane: embed: {e}"),
            }
        }

        let mut fds = [
            PollFd::new(&stdin, PollFlags::IN),
            PollFd::new(&signals, PollFlags::IN),
        ];
        let timeout = Timespec {
            tv_sec: 0,
            tv_nsec: POLL.as_nanos() as i64,
        };
        match poll(&mut fds, Some(&timeout)) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(e.to_string()),
        }
        if !fds[0].revents().is_empty() {
            match rustix::io::read(stdin, &mut buf) {
                Ok(0) | Err(rustix::io::Errno::IO | rustix::io::Errno::BADF) => break None,
                // Focus reports decode to nothing: the next placement picks the change up.
                Ok(n) => {
                    decoder.feed(&buf[..n], &mut typed);
                    if debug && !typed.is_empty() {
                        eprintln!("guipane: typed before the app had the keyboard: {typed:?}");
                    }
                }
                Err(_) => {}
            }
        }
        if !fds[1].revents().is_empty() {
            let mut drain = [0u8; 64];
            while matches!((&signals).read(&mut drain), Ok(n) if n > 0) {}
        }
    };
    drop(raw);
    drop(app);
    Ok(match status.and_then(|s| s.code()) {
        Some(0) | None => ExitCode::SUCCESS,
        Some(code) => ExitCode::from(code as u8),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Shapes of zellij 0.46's list-panes / list-tabs and niri's Windows, trimmed.
    fn pane(json: Value) -> Value {
        let mut pane = json!({
            "id": 1, "is_plugin": false, "is_focused": true, "is_fullscreen": false,
            "is_floating": false, "is_suppressed": false, "is_collapsed": false, "tab_id": 0,
            "pane_content_x": 111, "pane_content_y": 1,
            "pane_content_columns": 110, "pane_content_rows": 74,
        });
        pane.as_object_mut()
            .unwrap()
            .extend(json.as_object().unwrap().clone());
        pane
    }

    fn tab(json: Value) -> Value {
        let mut tab = json!({
            "tab_id": 0, "active": true, "is_fullscreen_active": false,
            "are_floating_panes_visible": false,
            "display_area_columns": 221, "display_area_rows": 76,
        });
        tab.as_object_mut()
            .unwrap()
            .extend(json.as_object().unwrap().clone());
        tab
    }

    fn kitty() -> Value {
        json!({"id": 2, "title": "nest", "layout": {"window_size": [1800, 1200]}})
    }

    // kitty's 13 × 25 px cells at scale 1.6, as in a 2880 × 1920 laptop screen.
    const SIZE: Size = Size {
        cols: 110,
        rows: 74,
        cell_w: 13,
        cell_h: 25,
    };

    #[test]
    fn pane_rectangle_in_the_centered_cell_grid() {
        let placement = compute(&pane(json!({})), &tab(json!({})), &kitty(), 1.6, SIZE).unwrap();
        // 221 columns of 8.125 leave 4.375 px around the grid, 76 rows of 15.625 leave 12.5.
        assert_eq!(
            placement,
            Placement {
                parent: 2,
                rect: Rect {
                    x: 2.1875 + 111. * 8.125,
                    y: 6.25 + 15.625,
                    w: 110. * 8.125,
                    h: 74. * 15.625,
                },
                visible: true,
                focus: true,
            }
        );
    }

    #[test]
    fn hidden_with_its_tab_or_behind_others() {
        let hidden = |pane_json, tab_json| {
            !compute(&pane(pane_json), &tab(tab_json), &kitty(), 1.6, SIZE)
                .unwrap()
                .visible
        };
        assert!(hidden(json!({}), json!({"active": false})));
        assert!(hidden(json!({"is_suppressed": true}), json!({})));
        assert!(hidden(json!({"is_collapsed": true}), json!({})));
        assert!(hidden(json!({}), json!({"is_fullscreen_active": true})));
        assert!(!hidden(
            json!({"is_fullscreen": true}),
            json!({"is_fullscreen_active": true})
        ));
        assert!(hidden(
            json!({}),
            json!({"are_floating_panes_visible": true})
        ));
        assert!(!hidden(
            json!({"is_floating": true}),
            json!({"are_floating_panes_visible": true})
        ));
    }

    #[test]
    fn the_keyboard_follows_zellij_focus_changes_only() {
        let at = |focus, visible| Placement {
            parent: 2,
            rect: Rect::default(),
            visible,
            focus,
        };
        let moved = |p: Placement| Placement {
            rect: Rect {
                w: 10.,
                ..Rect::default()
            },
            ..p
        };
        assert_eq!(focus_change(None, &at(true, true)), Some(true));
        assert_eq!(focus_change(None, &at(true, false)), Some(false));
        // Focused by zellij, or its tab back.
        assert_eq!(
            focus_change(Some(&at(false, true)), &at(true, true)),
            Some(true)
        );
        assert_eq!(
            focus_change(Some(&at(true, false)), &at(true, true)),
            Some(true)
        );
        assert_eq!(
            focus_change(Some(&at(true, true)), &at(false, true)),
            Some(false)
        );
        // A resize keeps the keyboard where a click or a zellij key put it.
        assert_eq!(
            focus_change(Some(&at(true, true)), &moved(at(true, true))),
            None
        );
        assert_eq!(
            focus_change(Some(&at(false, true)), &moved(at(false, true))),
            None
        );
        assert_eq!(focus_change(Some(&at(true, true)), &at(true, false)), None);
    }

    #[test]
    fn the_window_titled_after_the_session_prefers_the_focused_one() {
        let windows = [
            json!({"id": 1, "title": "other | vim", "is_focused": true}),
            json!({"id": 2, "title": "nest | guipane firefox", "is_focused": false}),
            json!({"id": 3, "title": "nest", "is_focused": true}),
            json!({"id": 4, "title": "nesting", "is_focused": false}),
        ];
        assert_eq!(parent_window(&windows, "nest").unwrap()["id"], 3);
        assert_eq!(parent_window(&windows[..2], "nest").unwrap()["id"], 2);
        assert!(parent_window(&windows[3..], "nest").is_none());
    }
}
