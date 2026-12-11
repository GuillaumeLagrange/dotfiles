//! sway-like numbered workspaces: `niri-workspaces` and the bar's cells. niri
//! starts with one unnamed workspace; numbers exist only once gone to, or once
//! the watcher names what an output shows.

use quickshell_tests::Session;
use serde_json::{json, Value};

/// One PR to review, so the reviews pill the session waits for shows.
fn reviews() -> Value {
    let pr = json!({
        "kind": "pr", "place": "alone", "number": 1, "title": "t", "repo": "app",
        "url": "https://github.com/acme/app/pull/1", "branch": "b",
        "state": "Open", "draft": false, "updated_at": 1_700_000_000, "listed": true,
        "additions": 1, "deletions": 1, "author": "alice", "avatar": null,
        "decision": null, "checks": "Success"
    });
    let empty = json!({ "count": 0, "stale": 0, "rows": [], "all": [] });
    json!({
        "snapshot": "",
        "fetched_at": 1_700_000_000,
        "requested": { "count": 1, "stale": 0, "rows": [pr], "all": [pr] },
        "reviewed": empty,
        "mine": empty,
    })
}

fn workspaces(s: &Session) -> Vec<Value> {
    let mut ws: Vec<Value> = s.niri(&["workspaces"]).as_array().unwrap().clone();
    ws.sort_by_key(|w| w["idx"].as_u64());
    ws
}

/// The named workspaces in niri's order.
fn numbers(s: &Session) -> Vec<String> {
    workspaces(s)
        .iter()
        .filter_map(|w| w["name"].as_str().map(str::to_owned))
        .collect()
}

fn focused(s: &Session) -> Option<String> {
    let ws = workspaces(s);
    let focused = ws.iter().find(|w| w["is_focused"] == true)?;
    focused["name"].as_str().map(str::to_owned)
}

fn cell_names(s: &Session) -> Vec<String> {
    s.workspace_cells()
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap().to_owned())
        .collect()
}

/// The cells once the Row has placed them: new cells first report the Row's
/// origin, and a click there lands on the wrong one.
fn placed_cells(s: &Session) -> Value {
    let mut cells = Value::Null;
    s.wait_until("the cells to be laid out", || {
        cells = s.workspace_cells();
        let xs: Vec<f64> = cells
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["x"].as_f64().unwrap())
            .collect();
        xs.windows(2).all(|w| w[0] < w[1])
    });
    cells
}

/// Clicks `name`'s cell until niri focuses that workspace: a strip that shows
/// or grows as a window maps moves the cells after it, so a click aimed before
/// can land beside the cell. Clicking the focused number again does nothing.
fn click_cell(s: &Session, name: &str) {
    s.wait_until(&format!("{name} to take focus"), || {
        let cells = placed_cells(s);
        let cell = cells
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == name)
            .unwrap_or_else(|| panic!("no cell {name} in {cells}"));
        let f = |k: &str| cell[k].as_f64().unwrap();
        s.point_at(f("x") + f("w") / 2.0, f("y") + f("h") / 2.0);
        s.click();
        focused_within(s, name)
    });
}

/// Whether `name` takes focus within a second.
fn focused_within(s: &Session, name: &str) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < std::time::Duration::from_secs(1) {
        if focused(s).as_deref() == Some(name) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

/// Goes to `n`, as Mod+n does, and opens a window there.
fn fill(s: &mut Session, n: &str) {
    s.run("niri-workspaces", &["focus", n]);
    s.open_window();
}

#[test]
fn going_to_a_number_creates_it() {
    let Some(s) = Session::start(&reviews()) else {
        return;
    };
    assert_eq!(numbers(&s), Vec::<String>::new());

    s.run("niri-workspaces", &["focus", "5"]);
    assert_eq!(numbers(&s), ["5"]);
    assert_eq!(focused(&s).as_deref(), Some("5"));
    s.wait_until("the bar to show it", || cell_names(&s) == ["5"]);
}

#[test]
fn a_number_left_empty_goes_away() {
    let Some(mut s) = Session::start(&reviews()) else {
        return;
    };
    s.run("niri-workspaces", &["focus", "5"]);
    fill(&mut s, "2");
    assert_eq!(numbers(&s), ["2"], "5 was left empty");

    s.run("niri-workspaces", &["focus", "7"]);
    s.run("niri-workspaces", &["focus", "2"]);
    assert_eq!(numbers(&s), ["2"], "7 was left empty, 2 has a window");
    // Only 2 and the empty workspace niri keeps at the end remain.
    assert_eq!(workspaces(&s).len(), 2);
}

#[test]
fn numbers_are_kept_in_order() {
    let Some(mut s) = Session::start(&reviews()) else {
        return;
    };
    fill(&mut s, "5");
    fill(&mut s, "12");
    fill(&mut s, "2");
    assert_eq!(numbers(&s), ["2", "5", "12"]);
    s.wait_until("the bar to follow", || cell_names(&s) == ["2", "5", "12"]);
}

#[test]
fn moving_a_column_creates_the_number_and_follows_it() {
    let Some(mut s) = Session::start(&reviews()) else {
        return;
    };
    fill(&mut s, "1");
    s.open_window();

    s.run("niri-workspaces", &["move", "3"]);
    assert_eq!(numbers(&s), ["1", "3"], "1 still has a column");
    assert_eq!(focused(&s).as_deref(), Some("3"));

    s.run("niri-workspaces", &["focus", "1"]);
    s.run("niri-workspaces", &["move", "3"]);
    assert_eq!(numbers(&s), ["3"], "1 was emptied");
    assert_eq!(focused(&s).as_deref(), Some("3"));
}

#[test]
fn the_watcher_drops_an_empty_number_left_by_other_means() {
    let Some(mut s) = Session::start(&reviews()) else {
        return;
    };
    s.spawn("niri-workspaces", &["watch"]);
    fill(&mut s, "1");
    s.run("niri-workspaces", &["focus", "4"]);
    // Mod+K: niri's own action, which knows nothing of numbers.
    s.run("niri", &["msg", "action", "focus-workspace-up"]);
    s.wait_until("the watcher to drop 4", || numbers(&s) == ["1"]);
}

#[test]
fn the_watcher_numbers_what_each_output_shows() {
    let Some(mut s) = Session::start_with_outputs(&reviews(), 2) else {
        return;
    };
    s.spawn("niri-workspaces", &["watch"]);
    s.wait_until("both outputs to show a number", || {
        let mut names = numbers(&s);
        names.sort();
        names == ["1", "2"]
    });

    // The output left with nothing gets the lowest free number.
    fill(&mut s, "1");
    s.run("niri", &["msg", "action", "move-workspace-to-monitor-next"]);
    s.wait_until("each output to show a number again", || {
        let ws = workspaces(&s);
        let mut names = numbers(&s);
        names.sort();
        names == ["1", "2"]
            && ws
                .iter()
                .filter(|w| w["is_active"] == true)
                .all(|w| w["name"].is_string())
    });
}

#[test]
fn going_to_a_number_from_a_screen_showing_only_an_empty_number() {
    let Some(mut s) = Session::start_with_outputs(&reviews(), 2) else {
        return;
    };
    s.spawn("niri-workspaces", &["watch"]);
    s.wait_until("both outputs to show a number", || {
        let mut names = numbers(&s);
        names.sort();
        names == ["1", "2"]
    });
    // niri keeps no empty workspace after the 2 the second screen shows.
    s.run("niri", &["msg", "action", "focus-monitor-next"]);
    s.run("niri-workspaces", &["focus", "4"]);
    assert_eq!(focused(&s).as_deref(), Some("4"));
}

#[test]
fn an_empty_number_shown_on_another_output_stays() {
    let Some(mut s) = Session::start_with_outputs(&reviews(), 2) else {
        return;
    };
    s.run("niri", &["msg", "action", "focus-monitor-next"]);
    fill(&mut s, "2");
    s.run("niri-workspaces", &["focus", "6"]);
    s.run("niri", &["msg", "action", "focus-monitor-next"]);
    s.run("niri-workspaces", &["focus", "3"]);

    // 2 replaces 6 on its output, while 3 stays on screen on the other one.
    s.run("niri-workspaces", &["focus", "2"]);
    let mut names = numbers(&s);
    names.sort();
    assert_eq!(names, ["2", "3"], "6 was left empty, 3 is still shown");
    let three = workspaces(&s)
        .into_iter()
        .find(|w| w["name"] == "3")
        .unwrap();
    assert_eq!(three["is_active"], true);
}

#[test]
fn the_watcher_sends_assigned_apps_to_their_number() {
    let Some(mut s) = Session::start(&reviews()) else {
        return;
    };
    s.spawn(
        "niri-workspaces",
        &["watch", r"--assign=^org\.quickshell$=5"],
    );
    // Windows open before the watcher started are not new to it.
    s.wait_until("the watcher to start", || {
        std::fs::read_to_string(s.path("niri-workspaces.log")).is_ok_and(|l| l.contains("watching"))
    });

    s.open_window();
    s.wait_until("the window to land on 5", || {
        let ws = workspaces(&s);
        let window = &s.niri(&["windows"])[0];
        ws.iter()
            .any(|w| w["id"] == window["workspace_id"] && w["name"] == "5")
    });
    // The watcher named the workspace shown at its start 1, where the window
    // opened before it moved it.
    s.wait_until("only 1 and 5 to be left", || numbers(&s) == ["1", "5"]);
    assert_eq!(focused(&s).as_deref(), Some("1"), "focus stays on 1");
}

/// The name of the workspace window `id` is on.
fn workspace_of(s: &Session, id: u64) -> Option<String> {
    let window = s
        .niri(&["windows"])
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == id)
        .cloned()?;
    let ws = workspaces(s);
    let ws = ws.iter().find(|w| w["id"] == window["workspace_id"])?;
    ws["name"].as_str().map(str::to_owned)
}

fn newest_window(s: &Session) -> u64 {
    s.niri(&["windows"])
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["id"].as_u64().unwrap())
        .max()
        .unwrap()
}

#[test]
fn sticky_floating_windows_follow_the_focused_workspace() {
    let Some(mut s) = Session::start(&reviews()) else {
        return;
    };
    fill(&mut s, "1");
    let tiled = newest_window(&s);
    s.open_window();
    let sticky = newest_window(&s);
    s.run(
        "niri",
        &[
            "msg",
            "action",
            "toggle-window-floating",
            "--id",
            &sticky.to_string(),
        ],
    );
    s.spawn(
        "niri-workspaces",
        &["watch", r"--sticky=^org\.quickshell$="],
    );
    s.wait_until("the watcher to start", || {
        std::fs::read_to_string(s.path("niri-workspaces.log")).is_ok_and(|l| l.contains("watching"))
    });

    s.run("niri-workspaces", &["focus", "3"]);
    s.wait_until("the floating window to follow to 3", || {
        workspace_of(&s, sticky).as_deref() == Some("3")
    });
    assert_eq!(
        workspace_of(&s, tiled).as_deref(),
        Some("1"),
        "a tiled one stays"
    );

    s.open_window();
    let other = newest_window(&s);
    s.run("niri-workspaces", &["focus", "1"]);
    s.wait_until("the floating window to follow back to 1", || {
        workspace_of(&s, sticky).as_deref() == Some("1")
    });
    assert_eq!(workspace_of(&s, other).as_deref(), Some("3"));
    let window = s.niri(&["focused-window"]);
    assert_eq!(window["id"], tiled, "following does not take focus");

    // Mod+.: a sticky window is in the scratchpad.
    let show = ["show", r"--sticky=^org\.quickshell$="];
    s.run("niri-workspaces", &show);
    assert_eq!(workspace_of(&s, sticky).as_deref(), Some("stash"));
    s.run("niri-workspaces", &["focus", "3"]);
    s.wait_until("the bar to leave the stash out", || {
        cell_names(&s) == ["1", "3"]
    });
    assert_eq!(
        workspace_of(&s, sticky).as_deref(),
        Some("stash"),
        "hidden, it stays"
    );

    // Mod+J from the last number lands on the stash, which the watcher leaves.
    s.run("niri", &["msg", "action", "focus-workspace-down"]);
    s.wait_until("focus to go back to 3", || {
        focused(&s).as_deref() == Some("3")
    });

    s.run("niri-workspaces", &show);
    assert_eq!(workspace_of(&s, sticky).as_deref(), Some("3"));
    let window = s.niri(&["focused-window"]);
    assert_eq!(window["id"], other, "a sticky one comes back without focus");
    s.wait_until("the stash to go", || numbers(&s) == ["1", "3"]);
}

fn window_size(s: &Session, id: u64) -> (u64, u64) {
    let windows = s.niri(&["windows"]);
    let window = windows
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == id)
        .unwrap();
    let size = &window["layout"]["window_size"];
    (size[0].as_u64().unwrap(), size[1].as_u64().unwrap())
}

/// The window's distance to the right and bottom edges of its output.
fn to_bottom_right(s: &Session, id: u64) -> (f64, f64) {
    let windows = s.niri(&["windows"]);
    let window = windows
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == id)
        .unwrap();
    let output = workspaces(s)
        .into_iter()
        .find(|ws| ws["id"] == window["workspace_id"])
        .unwrap()["output"]
        .clone();
    let screen = s.niri(&["outputs"])[output.as_str().unwrap()]["logical"].clone();
    let f = |v: &Value| v.as_f64().unwrap();
    let layout = &window["layout"];
    let pos = &layout["tile_pos_in_workspace_view"];
    let size = &layout["tile_size"];
    (
        f(&screen["width"]) - f(&pos[0]) - f(&size[0]),
        f(&screen["height"]) - f(&pos[1]) - f(&size[1]),
    )
}

fn output_of(s: &Session, id: u64) -> Option<String> {
    let windows = s.niri(&["windows"]);
    let window = windows.as_array().unwrap().iter().find(|w| w["id"] == id)?;
    let ws = workspaces(s);
    let ws = ws.iter().find(|w| w["id"] == window["workspace_id"])?;
    ws["output"].as_str().map(str::to_owned)
}

const STICKY: &str = r"--sticky=^org\.quickshell$=";

/// Two screens, the second half the size of the first in logical pixels, and a
/// sticky window near the first's bottom right corner on 1, watched. Returns
/// the window and the second screen.
fn two_screens_and_a_sticky_window(s: &mut Session) -> (u64, String) {
    let outputs = s.niri(&["outputs"]);
    let second = outputs.as_object().unwrap().keys().max().unwrap().clone();
    s.run("niri", &["msg", "output", &second, "scale", "2"]);
    fill(s, "1");
    s.open_window();
    let id = newest_window(s);
    let id_s = id.to_string();
    s.run(
        "niri",
        &["msg", "action", "toggle-window-floating", "--id", &id_s],
    );
    s.run(
        "niri",
        &[
            "msg",
            "action",
            "move-floating-window",
            "--id",
            &id_s,
            "-x",
            "1500",
            "-y",
            "800",
        ],
    );
    s.spawn("niri-workspaces", &["watch", STICKY]);
    s.wait_until("the watcher to start", || {
        std::fs::read_to_string(s.path("niri-workspaces.log")).is_ok_and(|l| l.contains("watching"))
    });
    (id, second)
}

/// Waits for the window on `output`, as far from its bottom right corner as `before`.
fn wait_for_corner(s: &Session, id: u64, output: &str, before: (f64, f64)) {
    s.wait_until("it to keep its corner on the other screen", || {
        let after = to_bottom_right(s, id);
        output_of(s, id).as_deref() == Some(output)
            && (after.0 - before.0).abs() < 1.0
            && (after.1 - before.1).abs() < 1.0
    });
}

#[test]
fn sticky_floating_windows_stay_on_their_screen() {
    let Some(mut s) = Session::start_with_outputs(&reviews(), 2) else {
        return;
    };
    let (id, _) = two_screens_and_a_sticky_window(&mut s);

    // Switches on the other screen leave it where it is. A window on 2 there,
    // so niri keeps an empty workspace after it for 4; Mod+K back to 2: the
    // watcher follows on the event, before it drops the 4 left empty.
    s.run("niri", &["msg", "action", "focus-monitor-next"]);
    s.open_window();
    s.run("niri-workspaces", &["focus", "4"]);
    s.run("niri", &["msg", "action", "focus-workspace-up"]);
    s.wait_until("the watcher to drop 4", || {
        !numbers(&s).contains(&"4".to_owned())
    });
    assert_eq!(workspace_of(&s, id).as_deref(), Some("1"));

    // A switch on its own screen takes it along.
    s.run("niri", &["msg", "action", "focus-monitor-previous"]);
    s.run("niri-workspaces", &["focus", "3"]);
    s.wait_until("it to follow to 3", || {
        workspace_of(&s, id).as_deref() == Some("3")
    });
}

#[test]
fn the_scratchpad_brings_a_window_shown_on_another_screen_to_the_same_corner() {
    let Some(mut s) = Session::start_with_outputs(&reviews(), 2) else {
        return;
    };
    let (id, second) = two_screens_and_a_sticky_window(&mut s);
    let before = to_bottom_right(&s, id);

    s.run("niri", &["msg", "action", "focus-monitor-next"]);
    s.run("niri-workspaces", &["show", STICKY]);
    wait_for_corner(&s, id, &second, before);
}

#[test]
fn the_scratchpad_brings_a_window_hidden_on_another_screen_to_the_same_corner() {
    let Some(mut s) = Session::start_with_outputs(&reviews(), 2) else {
        return;
    };
    let (id, second) = two_screens_and_a_sticky_window(&mut s);
    let before = to_bottom_right(&s, id);

    s.run("niri-workspaces", &["show", STICKY]);
    assert_eq!(workspace_of(&s, id).as_deref(), Some("stash"));
    s.run("niri", &["msg", "action", "focus-monitor-next"]);
    s.run("niri-workspaces", &["show", STICKY]);
    wait_for_corner(&s, id, &second, before);
}

#[test]
fn a_sticky_window_stays_on_its_screen_when_its_workspace_moves() {
    let Some(mut s) = Session::start_with_outputs(&reviews(), 2) else {
        return;
    };
    let (id, _) = two_screens_and_a_sticky_window(&mut s);
    let first = output_of(&s, id).unwrap();
    let before = to_bottom_right(&s, id);

    s.run("niri", &["msg", "action", "move-workspace-to-monitor-next"]);
    wait_for_corner(&s, id, &first, before);
    assert_ne!(
        workspace_of(&s, id).as_deref(),
        Some("1"),
        "1 moved without it"
    );
}

#[test]
fn sticky_floating_windows_keep_their_first_ratio_and_corner_when_resized() {
    let Some(mut s) = Session::start(&reviews()) else {
        return;
    };
    s.open_window();
    let id = newest_window(&s);
    s.run(
        "niri",
        &[
            "msg",
            "action",
            "toggle-window-floating",
            "--id",
            &id.to_string(),
        ],
    );
    let resize = |s: &Session, what: &str, px: &str| {
        s.run(
            "niri",
            &["msg", "action", what, "--id", &id.to_string(), px],
        );
    };
    // 4:3 when the watcher first sees it, in the bottom right quarter.
    resize(&s, "set-window-width", "400");
    resize(&s, "set-window-height", "300");
    s.wait_until("the window to be 400x300", || {
        window_size(&s, id) == (400, 300)
    });
    let outputs = s.niri(&["outputs"]);
    let screen = &outputs.as_object().unwrap().values().next().unwrap()["logical"];
    let (w, h) = (
        screen["width"].as_u64().unwrap(),
        screen["height"].as_u64().unwrap(),
    );
    s.run(
        "niri",
        &[
            "msg",
            "action",
            "move-floating-window",
            "--id",
            &id.to_string(),
            "-x",
            &(w - 700).to_string(),
            "-y",
            &(h - 400).to_string(),
        ],
    );
    s.spawn("niri-workspaces", &["watch", STICKY]);
    s.wait_until("the watcher to start", || {
        std::fs::read_to_string(s.path("niri-workspaces.log")).is_ok_and(|l| l.contains("watching"))
    });
    let corner = to_bottom_right(&s, id);
    let kept = |s: &Session| {
        let now = to_bottom_right(s, id);
        (now.0 - corner.0).abs() < 1.0 && (now.1 - corner.1).abs() < 1.0
    };

    resize(&s, "set-window-width", "320");
    s.wait_until("the height to follow the width, its corner kept", || {
        window_size(&s, id) == (320, 240) && kept(&s)
    });
    resize(&s, "set-window-height", "360");
    s.wait_until("the width to follow the height, its corner kept", || {
        window_size(&s, id) == (480, 360) && kept(&s)
    });

    // Mod+R: a preset width, the height following, the corner kept.
    s.run(
        "niri",
        &["msg", "action", "focus-window", "--id", &id.to_string()],
    );
    s.run("niri", &["msg", "action", "switch-preset-column-width"]);
    s.wait_until("a preset width at 4:3, its corner kept", || {
        let (width, height) = window_size(&s, id);
        width != 480 && (height as f64 - width as f64 * 3.0 / 4.0).abs() <= 1.0 && kept(&s)
    });
}

#[test]
fn the_scratchpad_hides_a_window_and_shows_it_where_you_are() {
    let Some(mut s) = Session::start(&reviews()) else {
        return;
    };
    fill(&mut s, "1");
    s.open_window();
    let scratched = newest_window(&s);

    // Mod+Shift+.: floated and hidden.
    s.run("niri-workspaces", &["scratch"]);
    assert_eq!(workspace_of(&s, scratched).as_deref(), Some("stash"));
    let window = s
        .niri(&["windows"])
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == scratched)
        .cloned()
        .unwrap();
    assert_eq!(window["is_floating"], true);

    // Mod+. shows it on the focused workspace, focused, and hides it again.
    s.run("niri-workspaces", &["focus", "4"]);
    s.run("niri-workspaces", &["show"]);
    assert_eq!(workspace_of(&s, scratched).as_deref(), Some("4"));
    assert_eq!(s.niri(&["focused-window"])["id"], scratched);
    s.run("niri-workspaces", &["show"]);
    assert_eq!(workspace_of(&s, scratched).as_deref(), Some("stash"));
}

#[test]
fn clicking_a_cell_goes_to_that_number() {
    let Some(mut s) = Session::start(&reviews()) else {
        return;
    };
    fill(&mut s, "5");
    fill(&mut s, "3");
    s.wait_until("the bar's cells", || cell_names(&s) == ["3", "5"]);

    click_cell(&s, "5");
    click_cell(&s, "3");
}

#[test]
fn every_workspace_shows_its_strip_and_a_click_on_it_goes_there() {
    let Some(mut s) = Session::start(&reviews()) else {
        return;
    };
    fill(&mut s, "5");
    fill(&mut s, "3");
    s.run("niri-workspaces", &["focus", "7"]);
    s.wait_until("the bar's cells", || cell_names(&s) == ["3", "5", "7"]);

    let mut cells = Value::Null;
    s.wait_until("the strips of 3 and 5", || {
        cells = placed_cells(&s);
        cells[0]["strip"].is_object() && cells[1]["strip"].is_object()
    });
    assert!(cells[2]["strip"].is_null(), "7 is empty: {cells}");
    for cell in cells.as_array().unwrap() {
        let f = |k: &str| cell[k].as_f64().unwrap();
        if let Some(strip) = cell["strip"].as_object() {
            assert!(
                strip["x"].as_f64().unwrap() >= f("x") + f("w"),
                "the strip sits right of its cell: {cells}"
            );
        }
    }

    // The window is half a screen wide, so its block is the left half of the
    // frame, which starts past the strip's 5px of padding. Aimed again until it
    // lands, as in `click_cell`.
    s.wait_until("5 to take focus", || {
        let strip = &placed_cells(&s)[1]["strip"];
        let f = |k: &str| strip[k].as_f64().unwrap();
        s.point_at(f("x") + 10.0, f("y") + f("h") / 2.0);
        s.click();
        focused_within(&s, "5")
    });
}
