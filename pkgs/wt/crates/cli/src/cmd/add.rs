use anyhow::Result;

use wt_core::config::Config;
use wt_core::registry::Registry;
use wt_core::session::RepoState;
use wt_core::{gibus, mirror, workspace};

use crate::cmd;

/// Swap a repo's symlink for a detached worktree, in place.
pub fn run(cfg: &Config, repo: &str, session_id: Option<&str>) -> Result<()> {
    let (reg, _) = Registry::open(cfg)?;
    let session = cmd::target_session(&reg, session_id)?;
    // Before the mirror is touched: nothing below should run for a name the
    // workspace has no repo for.
    workspace::repo_path(cfg, repo)?;

    match session.repo_state(repo) {
        RepoState::Worktree => anyhow::bail!("`{repo}` is already a member of {}", session.id),
        RepoState::Linked | RepoState::Absent => {}
    }

    mirror::unlink_repo(&session.path, repo)?;
    // Put the symlink back rather than leaving a hole in the mirror.
    cmd::new::check_out(cfg, &session.path, repo).inspect_err(|_| {
        let _ = mirror::relink_repo(cfg, &session.path, repo);
    })?;

    println!("{repo} joined {}", session.id);

    // Best effort: one that is not running gets its tabs as it is opened, and a tab
    // is not worth failing an `add` that has already produced the worktree.
    if gibus::is_live(&session.id).unwrap_or(false) {
        if let Err(err) = gibus::open_tab(&session, repo, &cfg.repos) {
            eprintln!("wt: {err:#}");
        }
    }
    Ok(())
}
