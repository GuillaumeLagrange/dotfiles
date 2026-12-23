use std::process::{Command, Stdio};

use anyhow::{Context, Result};

use wt_core::config::Config;
use wt_core::gibus;
use wt_core::registry::Registry;
use wt_core::session::{self, Session};

use crate::cmd;

/// Throw a session's gibus session away and get a new one: its members' tabs,
/// and nothing else of what was open.
pub fn run(cfg: &Config, id: Option<&str>) -> Result<()> {
    let (reg, _) = Registry::open(cfg)?;
    let session = target(&reg, id)?;

    // From inside, this process goes with the session's other panes: one that is
    // in none of them does it.
    if gibus::current().as_deref() == Some(session.id.as_str()) {
        let wt = std::env::current_exe().context("finding wt")?;
        Command::new("setsid")
            .arg("-f")
            .arg(wt)
            .args(["recreate", &session.id])
            .env_remove("GIBUS_PANE")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .context("failed to run setsid")?;
        return Ok(());
    }

    gibus::kill(&session.id)?;
    cmd::attach::run(cfg, Some(&session.id))
}

/// The session to rebuild: named, else the one the cwd is in, else the one this
/// pane belongs to — a pane whose cwd has wandered out of the session still knows
/// which one it is in, and that name is the registry key.
fn target(reg: &Registry, id: Option<&str>) -> Result<Session> {
    if id.is_none() {
        if let Some(session) = session::current(reg)? {
            return Ok(session);
        }
        if let Some(name) = gibus::current() {
            if reg.get(&name).is_some() {
                return Session::from_registry(reg, &name);
            }
        }
    }
    cmd::target_session(reg, id)
}
