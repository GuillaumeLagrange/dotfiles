//! What wt asks of gibus: which sessions run, what tabs they have, and to show one.
//!
//! A session holds its root in a variable of its own (`gibus set-env`), which every pane it
//! starts inherits, whatever window shows it and once it is opened again after a reboot.

use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;

use crate::session::Session;

/// The variable a session's panes are meant to inherit.
pub const ROOT_VAR: &str = "WORKSPACE_ROOT";

const BIN: &str = "gibus";

/// Only the fields wt acts on.
#[derive(Debug, Clone, Deserialize)]
struct Listed {
    name: String,
    /// Kept from an earlier daemon, not opened again yet.
    #[serde(default)]
    saved: bool,
    tabs: Vec<Tab>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Tab {
    pub name: String,
    /// On screen, or the last one that was.
    pub shown: bool,
    panes: Vec<Pane>,
}

#[derive(Debug, Clone, Deserialize)]
struct Pane {
    /// None in a session not opened again yet.
    id: Option<u64>,
}

impl Tab {
    /// One of its panes, which stands for it in actions.
    pub fn pane(&self) -> Result<u64> {
        let first = self.panes.first().and_then(|pane| pane.id);
        first.ok_or_else(|| anyhow!("the tab `{}` has no pane yet", self.name))
    }
}

/// The session this process is running in, if any.
pub fn current() -> Option<String> {
    std::env::var_os("GIBUS_PANE")?;
    std::env::var("GIBUS_SESSION").ok()
}

/// A command's answer.
pub fn run(args: &[&str]) -> Result<String> {
    let out = Command::new(BIN)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("failed to run `{BIN} {}`", args.join(" ")))?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Does what a key would, in the tab `pane` is in.
pub fn act(pane: u64, action: &[&str]) -> Result<String> {
    let pane = pane.to_string();
    run(&[&["--pane", &pane], action].concat())
}

/// None on a machine without gibus, where no session runs.
fn find(name: &str) -> Result<Option<Listed>> {
    let list = Command::new(BIN)
        .args(["list", "--json"])
        .stdin(Stdio::null())
        .output();
    let out = match list {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        // Its wrapper is there, and it is not built.
        Ok(out) if out.status.code() == Some(127) => return Ok(None),
        out => out.context("failed to run gibus")?,
    };
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let listed: Vec<Listed> =
        serde_json::from_slice(&out.stdout).context("parsing `gibus list --json`")?;
    Ok(listed.into_iter().find(|session| session.name == name))
}

/// Whether a session runs. One kept from before a reboot does not until it is opened.
pub fn is_live(name: &str) -> Result<bool> {
    Ok(find(name)?.is_some_and(|session| !session.saved))
}

/// Has a session run, in its root. The pane of the tab it starts with when it is a new one, which
/// is nobody's.
pub fn up(name: &str, root: &Path) -> Result<Option<u64>> {
    let before = find(name)?;
    if before.as_ref().is_some_and(|session| !session.saved) {
        return Ok(None);
    }
    let out = Command::new(BIN)
        .args(["new", name])
        .current_dir(root)
        .env(ROOT_VAR, root)
        .stdin(Stdio::null())
        .output()
        .context("failed to run gibus")?;
    if !out.status.success() {
        bail!(
            "could not start `{name}`: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let root = root.to_string_lossy();
    run(&["--session", name, "set-env", ROOT_VAR, &root])?;
    if before.is_some() {
        return Ok(None);
    }
    tabs(name)?.first().map(Tab::pane).transpose()
}

/// Ends a session, or forgets one kept from before.
pub fn kill(name: &str) -> Result<()> {
    if find(name)?.is_some() {
        run(&["kill", name])?;
    }
    Ok(())
}

pub fn tabs(name: &str) -> Result<Vec<Tab>> {
    Ok(find(name)?.map(|session| session.tabs).unwrap_or_default())
}

/// Opens a tab after the one shown, and returns its pane.
pub fn new_tab(session: &str, tab: &str, cwd: &Path, command: &[&str]) -> Result<u64> {
    let cwd = cwd.to_string_lossy();
    let action = [
        "--session",
        session,
        "new-tab",
        "--name",
        tab,
        "--cwd",
        &cwd,
    ];
    let pane = run(&[&action, command].concat())?;
    pane.parse()
        .with_context(|| format!("gibus named no pane for `{tab}`: {pane:?}"))
}

/// Brings up the window showing a session, or a new one, and returns at once: the window is its
/// own.
pub fn show(name: &str) -> Result<()> {
    let status = Command::new("setsid")
        .args(["-f", "gibus-open", name])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("failed to run setsid")?;
    anyhow::ensure!(status.success(), "could not open a window on `{name}`");
    Ok(())
}

/// Whether a tab is a member's.
///
/// Compared on the last word of the name, since `mux-name` puts an icon before
/// the repo, and a tab renamed by hand may lack it.
pub fn tab_is_for(tab: &str, repo: &str) -> bool {
    tab.split_whitespace().last() == Some(repo)
}

/// What the shell's rename keybind would call the tab: `mux-name`'s answer, else
/// the bare repo where that helper is not installed.
pub fn tab_name(path: &Path, repo: &str) -> String {
    Command::new("mux-name")
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| repo.to_string())
}

/// Where a repo sorts among the tabs: the configured `repos` order, then the
/// unlisted ones by name.
fn rank<'a>(order: &[String], repo: &'a str) -> (usize, &'a str) {
    let index = order.iter().position(|r| r == repo);
    (index.unwrap_or(order.len()), repo)
}

/// How far a tab at `at` goes, to the right when positive, for the members' tabs to follow
/// `order`. `tabs` are the members' of each tab, those that are nobody's staying where they are.
fn way(order: &[String], tabs: &[Option<&str>], at: usize) -> isize {
    let Some(mine) = tabs[at].map(|repo| rank(order, repo)) else {
        return 0;
    };
    let others = || {
        let others = tabs.iter().enumerate().filter(move |(i, _)| *i != at);
        others.filter_map(|(i, repo)| Some((i, rank(order, (*repo)?))))
    };
    let before = others().rfind(|(_, theirs)| *theirs < mine);
    let after = others().find(|(_, theirs)| *theirs > mine);
    match (before, after) {
        (_, Some((to, _))) if to < at => to as isize - at as isize,
        (Some((to, _)), _) if to > at => to as isize - at as isize,
        _ => 0,
    }
}

/// Open a member's tab, moved among the other members' tabs to where `order`
/// puts it. Tabs that are nobody's stay where they are.
pub fn open_tab(session: &Session, repo: &str, order: &[String]) -> Result<u64> {
    let path = session.path.join(repo);
    let pane = new_tab(&session.id, &tab_name(&path, repo), &path, &[])?;

    let members = session.member_names()?;
    let tabs = tabs(&session.id)?;
    let of = |tab: &Tab| {
        let mut members = members.iter();
        members
            .find(|m| tab_is_for(&tab.name, m))
            .map(|m| m.as_str())
    };
    let repos: Vec<Option<&str>> = tabs.iter().map(of).collect();
    let at = tabs
        .iter()
        .position(|tab| tab.pane().is_ok_and(|id| id == pane))
        .ok_or_else(|| anyhow!("the new `{repo}` tab is not in `{}`", session.id))?;
    let way = way(order, &repos, at);
    let side = if way > 0 { "right" } else { "left" };
    for _ in 0..way.unsigned_abs() {
        act(pane, &["move-tab", side])?;
    }
    Ok(pane)
}

/// Has a session run with a tab for each member, in the configured order, and
/// returns the members given one.
///
/// Idempotent, and it leaves whatever tabs are already there — including however
/// the panes inside them have been split, which is not wt's business.
pub fn prepare(session: &Session, order: &[String]) -> Result<Vec<String>> {
    let startup = up(&session.id, &session.path)?;
    let mut missing = untabbed(session)?;
    missing.sort_by(|a, b| rank(order, a).cmp(&rank(order, b)));
    let mut first = None;
    for repo in &missing {
        let pane = open_tab(session, repo, order)?;
        first = first.or(Some(pane));
    }
    // The tab a new session starts with goes once the members have theirs.
    if let (Some(startup), Some(first)) = (startup, first) {
        act(startup, &["close-tab"])?;
        act(first, &["show"])?;
    }
    Ok(missing)
}

/// The members a running session has no tab for.
pub fn untabbed(session: &Session) -> Result<Vec<String>> {
    let tabs = tabs(&session.id)?;
    let mut members = session.member_names()?;
    members.retain(|repo| !tabs.iter().any(|tab| tab_is_for(&tab.name, repo)));
    Ok(members)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decorated_tab_is_still_its_members() {
        assert!(tab_is_for("platform", "platform"));
        assert!(tab_is_for("\u{e702} platform", "platform"));
        assert!(!tab_is_for("platform-docs", "platform"));
    }

    #[test]
    fn a_tab_goes_among_the_members_as_configured() {
        let order = ["lib", "docs", "app"].map(String::from);
        let way = |tabs: &[Option<&str>], at| way(&order, tabs, at);
        assert_eq!(way(&[Some("lib"), Some("app"), Some("docs")], 2), -1);
        assert_eq!(way(&[Some("lib"), Some("docs"), Some("app")], 1), 0);
        assert_eq!(way(&[Some("app"), Some("lib"), None, Some("docs")], 0), 3);
        // Unlisted ones come last, by name; nobody's do not count.
        assert_eq!(way(&[Some("zoo"), None, Some("ant")], 2), -2);
        assert_eq!(way(&[None, Some("lib")], 1), 0);
    }
}
