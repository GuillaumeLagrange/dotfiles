use anyhow::Result;

use wt_core::config::Config;
use wt_core::registry::Registry;
use wt_core::session::Session;
use wt_core::tern::{self, Tern};
use wt_core::zellij;

use crate::cmd;

/// Open the tabs a running session's members lack, as attaching does, and
/// return once they are laid out: for tools that show the session themselves. In Tern
/// the session is started first if need be.
pub fn run(cfg: &Config, id: Option<&str>) -> Result<()> {
    let reg = Registry::open_raw(cfg)?;
    let id = match id {
        Some(needle) => cmd::resolve_id(&reg, needle)?,
        None => {
            wt_core::session::current(&reg)?
                .ok_or_else(|| anyhow::anyhow!("not in a session"))?
                .id
        }
    };
    let session = Session::from_registry(&reg, &id)?;
    if let Some(tern) = Tern::configured() {
        for repo in tern::lay_out(&tern, &session, &cfg.repos)? {
            println!("{repo}");
        }
        return Ok(());
    }
    anyhow::ensure!(
        zellij::has_client(&id)?,
        "`{id}` has no client attached: zellij cannot lay a tab out without one"
    );
    for repo in zellij::ensure_tabs(&session, &cfg.repos)? {
        println!("{repo}");
    }
    Ok(())
}
