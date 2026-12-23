use anyhow::Result;

use wt_core::config::Config;
use wt_core::gibus;
use wt_core::registry::Registry;
use wt_core::session::Session;

use crate::cmd;

/// Have a session run with a tab for each member, without showing it: for tools
/// that open its window themselves.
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
    for repo in gibus::prepare(&session, &cfg.repos)? {
        println!("{repo}");
    }
    Ok(())
}
