//! Sessions on a real Tern, in a home of their own, with no window.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use std::path::{Path, PathBuf};

use tern_sessions::Tern;

struct Fixture {
    dir: tempfile::TempDir,
    tern: Tern,
}

impl Fixture {
    /// Sets process-wide variables: nextest runs each test in a process of its own.
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("ts").tempdir().unwrap();
        for (var, rel) in [
            ("HOME", "home"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_STATE_HOME", "state"),
            ("XDG_RUNTIME_DIR", "run"),
            ("XDG_CACHE_HOME", "cache"),
        ] {
            std::fs::create_dir_all(dir.path().join(rel)).unwrap();
            std::env::set_var(var, dir.path().join(rel));
        }
        std::env::remove_var("NIRI_SOCKET");
        let config = dir.path().join("config");
        for sub in ["tern/plugins", "tern/themes", "tern-sessions"] {
            std::fs::create_dir_all(config.join(sub)).unwrap();
        }
        // The login shell, which runs a tab's command, is none in a build sandbox.
        let settings = serde_json::json!({ "shell": on_path("sh") });
        std::fs::write(config.join("tern/settings.json"), settings.to_string()).unwrap();
        std::fs::write(config.join("tern/themes/dark-session.css"), ":root {}\n").unwrap();
        let json = serde_json::json!({
            "tern": on_path("tern"),
            "palette": [{ "name": "red", "color": "#ff0000" }],
        });
        std::fs::write(config.join("tern-sessions/config.json"), json.to_string()).unwrap();
        let tern = Tern::configured().unwrap();
        Fixture { dir, tern }
    }

    fn mkdir(&self, rel: &str) -> PathBuf {
        let path = self.dir.path().join(rel);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn tab_names(&self, session: &str) -> Vec<String> {
        let tabs = self.tern.tabs(session).unwrap();
        tabs.into_iter().map(|tab| tab.name).collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for name in self.tern.names() {
            let _ = self.tern.delete(&name);
        }
    }
}

fn on_path(program: &str) -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join(program))
        .find(|path| path.is_file())
        .unwrap_or_else(|| panic!("{program} is not on PATH"))
}

/// Ends the daemon as a shutdown does, the session's files staying.
fn stop(f: &Fixture, session: &str) {
    let dir = f.dir.path().join("state/tern-sessions").join(session);
    let out = std::process::Command::new(on_path("tern"))
        .args(["daemon", "stop"])
        .env("TERN_CONFIG_DIR", &dir)
        .env("TERN_DAEMON_SOCKET", dir.join("daemon.sock"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    while f.tern.is_live(session) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn a_session_comes_back_with_its_tabs_after_its_daemon_ended() {
    let f = Fixture::new();
    let (a, b) = (f.mkdir("work/a"), f.mkdir("work/b"));
    f.tern.start("work", a.parent().unwrap()).unwrap();
    f.tern.new_tab("work", &a, "first", &[]).unwrap();
    f.tern.new_tab("work", &b, "second", &[]).unwrap();

    stop(&f, "work");
    assert!(!f.tern.is_live("work"));
    assert_eq!(
        f.tern.names(),
        ["work"],
        "a stopped session is still listed"
    );
    f.tern.start("work", a.parent().unwrap()).unwrap();

    assert_eq!(f.tab_names("work"), ["first", "second"]);
}

#[test]
fn a_tabs_command_gets_its_arguments_as_they_are() {
    let f = Fixture::new();
    let out = f.dir.path().join("out");
    // Builtins only: a pane in a build sandbox has no PATH to speak of.
    let script = format!("printf '%s\\n' \"$@\" > {}", out.display());
    f.tern.start("work", f.dir.path()).unwrap();
    let command = ["sh", "-c", &script, "sh", "two words", "it's \"$HOME\""];
    f.tern
        .new_tab("work", f.dir.path(), "run", &command)
        .unwrap();
    while std::fs::read_to_string(&out).unwrap_or_default() != "two words\nit's \"$HOME\"\n" {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn deleting_a_session_leaves_the_others_and_its_files() {
    let f = Fixture::new();
    let dir = f.mkdir("work");
    std::fs::write(dir.join("file"), "kept").unwrap();
    for name in ["one", "two"] {
        f.tern.start(name, &dir).unwrap();
        f.tern.new_tab(name, &dir, name, &[]).unwrap();
    }

    f.tern.delete("one").unwrap();

    assert_eq!(f.tern.names(), ["two"]);
    assert_eq!(f.tab_names("two"), ["two"]);
    assert!(Path::new(&dir).join("file").exists());
}

#[test]
fn a_session_is_drawn_in_its_colour() {
    let f = Fixture::new();
    f.tern.start("work", f.dir.path()).unwrap();
    let state = f.dir.path().join("state/tern-sessions");
    let theme = std::fs::read_to_string(state.join("work/themes/dark-session.css")).unwrap();
    assert!(theme.contains("--accent: #ff0000"), "{theme}");
    let niri = std::fs::read_to_string(state.join("niri.kdl")).unwrap();
    assert!(niri.contains("^work( \\\\| |$)"), "{niri}");
}

#[test]
fn a_name_that_is_no_directory_name_is_refused() {
    let f = Fixture::new();
    for name in ["", "a/b", "..", "-x", "two words"] {
        assert!(f.tern.start(name, f.dir.path()).is_err(), "{name:?}");
    }
    assert!(f.tern.names().is_empty());
}
