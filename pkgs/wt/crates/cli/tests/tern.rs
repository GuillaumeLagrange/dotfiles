//! Sessions laid out in a real Tern, as on a machine with a screen; no window is needed.
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

mod common;

use common::Fixture;
use wt_core::tern::Tern;

struct InTern {
    f: Fixture,
    tern: Tern,
}

impl InTern {
    fn new() -> Self {
        let f = Fixture::new();
        let tern = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join("tern"))
            .find(|path| path.is_file())
            .expect("tern is on PATH");
        let config = f.root.join("config");
        for dir in ["tern/plugins", "tern/themes", "tern-sessions"] {
            std::fs::create_dir_all(config.join(dir)).unwrap();
        }
        std::fs::write(config.join("tern/settings.json"), "{}").unwrap();
        std::fs::write(
            config.join("tern-sessions/config.json"),
            format!(r#"{{"tern":"{}","palette":[]}}"#, tern.display()),
        )
        .unwrap();
        // nextest runs each test in a process of its own.
        for (var, dir) in [
            ("HOME", "home"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_STATE_HOME", "state"),
        ] {
            std::env::set_var(var, f.root.join(dir));
        }
        std::env::remove_var("NIRI_SOCKET");
        let tern = Tern::configured().unwrap();
        InTern { f, tern }
    }

    fn repos(&self, session: &str) -> Vec<String> {
        let tabs = self.tern.tabs(session).unwrap();
        tabs.iter()
            .map(|tab| tab.name.split_whitespace().last().unwrap().to_owned())
            .collect()
    }
}

impl Drop for InTern {
    fn drop(&mut self) {
        for name in self.tern.names() {
            let _ = self.tern.delete(&name);
        }
    }
}

#[test]
fn a_session_gets_the_tabs_its_members_lack_in_order() {
    let t = InTern::new();
    t.f.wt(&["new", "feat", "--repo", "lib", "--repo", "app"])
        .ok();

    t.f.wt(&["tabs", "feat"]).ok();
    assert_eq!(t.repos("feat"), ["app", "lib"], "the configured order");
    assert_eq!(t.tern.root("feat"), Some(t.f.session("feat")));

    let run = t.f.wt(&["tabs", "feat"]).ok();
    assert_eq!(run.line(), "", "nothing is opened twice");

    let app = &t.tern.tabs("feat").unwrap()[0];
    t.tern.close_tab("feat", app).unwrap();
    t.f.wt(&["tabs", "feat"]).ok();
    let mut repos = t.repos("feat");
    repos.sort();
    assert_eq!(repos, ["app", "lib"], "a closed tab is opened again");
}

#[test]
fn a_member_that_joins_a_running_session_gets_a_tab() {
    let t = InTern::new();
    t.f.wt(&["new", "feat", "--repo", "app"]).ok();
    t.f.wt(&["tabs", "feat"]).ok();

    t.f.wt(&["add", "lib", "--session", "feat"]).ok();

    assert_eq!(t.repos("feat"), ["app", "lib"]);
}

#[test]
fn a_session_without_members_opens_in_its_root() {
    let t = InTern::new();
    t.f.wt(&["new", "idea", "--empty"]).ok();
    t.f.wt(&["tabs", "idea"]).ok();
    assert_eq!(t.repos("idea"), ["idea"]);
}

#[test]
fn rm_ends_the_tern_session() {
    let t = InTern::new();
    t.f.wt(&["new", "feat", "--empty"]).ok();
    t.f.wt(&["tabs", "feat"]).ok();

    t.f.wt(&["rm", "feat"]).ok();

    assert!(t.tern.names().is_empty());
    assert!(!t.f.session("feat").exists());
}

#[test]
fn mv_refuses_a_running_session() {
    let t = InTern::new();
    t.f.wt(&["new", "feat", "--empty"]).ok();
    t.f.wt(&["tabs", "feat"]).ok();

    t.f.wt(&["mv", "feat", "other"])
        .failed_with("running in Tern");
    assert!(t.f.session("feat").exists());

    t.tern.delete("feat").unwrap();
    t.f.wt(&["mv", "feat", "other"]).ok();
    assert!(t.f.session("other").exists());
}
