//! The multiplexer side: a session's tabs and the root its panes inherit, with a real gibus.
//!
//! gibus is no package of the dotfiles yet: `GIBUS_BIN`, or the build in `~/projects/gibus`. The
//! nix check, which has neither, leaves this file out. No window opens: `gibus-open` is stubbed,
//! and what it was asked is recorded.

mod common;

use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;
use std::process::Command;

use common::{Fixture, Run};
use serde_json::Value;

struct Machine {
    f: Fixture,
    bin: PathBuf,
}

fn gibus() -> PathBuf {
    let built = || {
        let home = std::env::var_os("HOME").expect("a home");
        let target = PathBuf::from(home).join("projects/gibus/target");
        ["release/gibus", "debug/gibus"]
            .map(|bin| target.join(bin))
            .into_iter()
            .find(|bin| bin.exists())
    };
    std::env::var_os("GIBUS_BIN")
        .map(PathBuf::from)
        .or_else(built)
        .expect("no gibus: build ~/projects/gibus or set GIBUS_BIN")
}

impl Machine {
    fn new() -> Self {
        let f = Fixture::new();
        let bin = f.root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        symlink(gibus(), bin.join("gibus")).unwrap();
        let open = bin.join("gibus-open");
        let log = f.root.join("opened");
        std::fs::write(
            &open,
            format!("#!/bin/sh\necho \"$*\" >> {}\n", log.display()),
        )
        .unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { f, bin }
    }

    fn path(&self) -> String {
        let path = std::env::var("PATH").unwrap_or_default();
        format!("{}:{path}", self.bin.display())
    }

    fn wt(&self, args: &[&str]) -> Run {
        self.f.wt_with(args, &[("PATH", &self.path())])
    }

    /// `wt` as run in a pane of the session.
    fn wt_in(&self, session: &str, args: &[&str]) -> Run {
        let env = [
            ("PATH", self.path()),
            ("GIBUS_SESSION", session.into()),
            ("GIBUS_PANE", "1".into()),
        ];
        let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.f.wt_with(args, &env)
    }

    fn gibus(&self, args: &[&str]) -> String {
        let mut cmd = Command::new(self.bin.join("gibus"));
        cmd.args(args)
            .env_clear()
            .env("PATH", self.path())
            .stdin(std::process::Stdio::null());
        for var in [
            "HOME",
            "XDG_STATE_HOME",
            "XDG_CONFIG_HOME",
            "XDG_RUNTIME_DIR",
            "SHELL",
        ] {
            cmd.env(var, self.f.env_var(var));
        }
        let out = cmd.output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "gibus {args:?}: {stderr}");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn session(&self, name: &str) -> Option<Value> {
        let listed: Vec<Value> = serde_json::from_str(&self.gibus(&["list", "--json"])).unwrap();
        listed.into_iter().find(|session| session["name"] == name)
    }

    /// The last word of each tab's name, left to right: its repo.
    fn tabs(&self, session: &str) -> Vec<String> {
        let session = self.session(session).expect("it is there");
        let tabs = session["tabs"].as_array().unwrap().iter();
        tabs.map(|tab| {
            let name = tab["name"].as_str().unwrap();
            name.split_whitespace().last().unwrap().to_owned()
        })
        .collect()
    }

    fn pane(&self, session: &str, tab: &str) -> String {
        let at = self.tabs(session).iter().position(|name| name == tab);
        let session = self.session(session).unwrap();
        session["tabs"][at.expect("the tab")]["panes"][0]["id"].to_string()
    }

    /// The windows asked for, once there are as many.
    fn opened(&self, count: usize) -> Vec<String> {
        let log = self.f.root.join("opened");
        eprintln!("waiting for {count} windows");
        loop {
            let opened = std::fs::read_to_string(&log).unwrap_or_default();
            if opened.lines().count() >= count {
                return opened.lines().map(str::to_owned).collect();
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        self.gibus(&["stop"]);
    }
}

#[test]
fn a_session_opens_with_a_tab_per_member_in_its_root() {
    let m = Machine::new();
    m.f.configure(&["lib", "docs", "app"], None);
    m.wt(&["new", "proj", "--repo", "app", "--repo", "lib"])
        .ok();
    m.wt(&["proj"]).ok();
    assert_eq!(m.opened(1), ["proj"]);
    assert_eq!(
        m.tabs("proj"),
        ["lib", "app"],
        "in the order of the config, and no other"
    );
    let session = m.session("proj").unwrap();
    assert_eq!(session["tabs"][0]["shown"], true);
    let root = m.f.session("proj");
    assert_eq!(
        session["tabs"][1]["panes"][0]["cwd"],
        root.join("app").to_str().unwrap()
    );

    // The root is every pane's, one opened later and elsewhere included.
    let said = m.f.root.join("said");
    let echo = format!(
        "echo $WORKSPACE_ROOT > {0}.new; mv {0}.new {0}",
        said.display()
    );
    m.gibus(&[
        "--session",
        "proj",
        "new-tab",
        "--cwd",
        "/",
        "sh",
        "-c",
        &echo,
    ]);
    eprintln!("waiting for the pane's root");
    while !said.exists() {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(
        std::fs::read_to_string(said).unwrap().trim(),
        root.to_str().unwrap()
    );
}

#[test]
fn a_running_session_only_gains_the_tabs_it_lacks() {
    let m = Machine::new();
    m.f.configure(&["lib", "docs", "app"], None);
    m.wt(&["new", "proj", "--repo", "app", "--repo", "lib"])
        .ok();
    m.wt(&["tabs", "proj"]).ok().says("lib\napp");
    m.wt(&["tabs", "proj"]).ok().silent_about("app");
    // One the user opened, and one they renamed.
    m.gibus(&["--session", "proj", "new-tab", "--name", "scratch"]);
    let app = m.pane("proj", "app");
    m.gibus(&["--pane", &app, "rename-tab", "\u{e702} app"]);
    m.wt(&["tabs", "proj"]).ok().silent_about("app");

    m.wt(&["add", "docs", "--session", "proj"]).ok();
    let members = |m: &Machine| {
        let mut tabs = m.tabs("proj");
        tabs.retain(|tab| tab != "scratch");
        tabs
    };
    assert_eq!(members(&m), ["lib", "docs", "app"]);
    let docs = m.pane("proj", "docs");
    m.gibus(&["--pane", &docs, "close-tab"]);
    m.wt(&["sync", "proj"]).ok().says("`docs` has no tab");
    m.wt(&["sync", "proj", "--fix"]).ok();
    assert_eq!(members(&m), ["lib", "docs", "app"]);
    assert!(m.tabs("proj").contains(&"scratch".to_owned()));
}

#[test]
fn a_session_kept_from_before_a_reboot_keeps_its_tabs() {
    let m = Machine::new();
    m.wt(&["new", "proj", "--repo", "app"]).ok();
    m.wt(&["tabs", "proj"]).ok();
    m.gibus(&["--session", "proj", "new-tab", "--name", "notes"]);
    m.gibus(&["stop"]);
    assert_eq!(m.session("proj").unwrap()["saved"], true);
    m.wt(&["sync", "proj"]).ok().silent_about("has no tab");
    m.wt(&["tabs", "proj"]).ok().silent_about("app");
    assert_eq!(m.tabs("proj"), ["app", "notes"]);
}

#[test]
fn mv_refuses_a_running_session() {
    let m = Machine::new();
    m.wt(&["new", "proj", "--empty"]).ok();
    m.wt(&["tabs", "proj"]).ok();
    assert_eq!(
        m.tabs("proj").len(),
        1,
        "one without members keeps the tab it starts with"
    );
    m.wt(&["mv", "proj", "moved"])
        .failed_with("running gibus session");
    assert!(m.f.session("proj").is_dir());
    m.gibus(&["stop"]);
    m.wt(&["mv", "proj", "moved"]).ok();
    assert!(m.f.session("moved").is_dir());
    assert!(
        m.session("proj").is_none(),
        "nor is it kept under its old name"
    );
}

#[test]
fn recreate_starts_a_session_anew_from_its_own_pane_too() {
    let m = Machine::new();
    m.wt(&["new", "proj", "--repo", "app"]).ok();
    m.wt(&["proj"]).ok();
    assert_eq!(m.opened(1).len(), 1);
    m.wt_in("proj", &["proj"]).ok().says("already here");
    m.gibus(&["--session", "proj", "new-tab", "--name", "scratch"]);

    m.wt_in("proj", &["recreate"]).ok();
    assert_eq!(m.opened(2), ["proj", "proj"]);
    assert_eq!(m.tabs("proj"), ["app"]);
}
