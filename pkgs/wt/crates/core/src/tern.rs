//! What wt asks of Tern, on a machine set up for it (`pkgs/tern-sessions`): zellij's place
//! where there is a screen. A session is laid out before any window shows it.

use anyhow::Result;

pub use tern_sessions::{Tab, Tern};

use crate::session::Session;
use crate::zellij::{rank, tab_is_for, tab_name};

/// The tab of a repo, or a review tab of it (`<repo>#<number>`).
pub fn tab_of<'a>(tabs: &'a [Tab], repo: &str) -> Option<&'a Tab> {
    let review = |tab: &&Tab| {
        let last = tab.name.split_whitespace().last().unwrap_or_default();
        last.strip_prefix(repo).is_some_and(|r| r.starts_with('#'))
    };
    tabs.iter()
        .find(|tab| tab_is_for(&tab.name, repo))
        .or_else(|| tabs.iter().find(review))
}

/// The members a session has no tab for, in the configured order.
pub fn untabbed(tern: &Tern, session: &Session, order: &[String]) -> Result<Vec<String>> {
    let tabs = tern.tabs(&session.id)?;
    let mut members = session.member_names()?;
    members.retain(|repo| !tabs.iter().any(|tab| tab_is_for(&tab.name, repo)));
    members.sort_by(|a, b| rank(order, a).cmp(&rank(order, b)));
    Ok(members)
}

pub fn open_tab(tern: &Tern, session: &Session, repo: &str) -> Result<u64> {
    let path = session.path.join(repo);
    tern.new_tab(&session.id, &path, &tab_name(&path, repo), &[])
}

/// Starts a session and opens the tabs its members lack, returning their repos. The tabs
/// already there are left alone; a session without members gets one in its root.
pub fn lay_out(tern: &Tern, session: &Session, order: &[String]) -> Result<Vec<String>> {
    tern.start(&session.id, &session.path)?;
    let fresh = tern.tabs(&session.id)?.is_empty();
    let added = untabbed(tern, session, order)?;
    let mut first = None;
    for repo in &added {
        let block = open_tab(tern, session, repo)?;
        first.get_or_insert(block);
    }
    if fresh {
        match first {
            Some(block) => tern.focus(&session.id, block)?,
            None => {
                tern.new_tab(&session.id, &session.path, &session.id, &[])?;
            }
        }
    }
    Ok(added)
}
