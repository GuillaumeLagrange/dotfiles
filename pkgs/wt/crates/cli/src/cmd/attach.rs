use anyhow::Result;

use wt_core::config::Config;
use wt_core::gibus;
use wt_core::registry::Registry;
use wt_core::session::Session;

use crate::cmd;
use crate::ui::{self, Choice};

/// Get into a session: bare `wt`, the way it is meant to be used.
///
/// Attaching never touches the session directory — the worktrees, the mirror and
/// the marker are `new`'s and `sync`'s business. All this adds is the gibus
/// session, its tabs, and the root in the environment they inherit. A session keeps
/// the tabs it has, and a member without one gets it here.
pub fn run(cfg: &Config, id: Option<&str>) -> Result<()> {
    let (reg, gone) = Registry::open(cfg)?;
    for id in &gone {
        eprintln!("wt: dropped `{id}` from the registry, its directory is gone");
    }
    anyhow::ensure!(
        !reg.sessions.is_empty(),
        "no sessions yet — `wt new <branch>` makes one"
    );

    let id = match id {
        Some(needle) => cmd::resolve_id(&reg, needle)?,
        None => pick(&reg)?,
    };
    let session = Session::from_registry(&reg, &id)?;
    anyhow::ensure!(
        session.path.is_dir(),
        "{} is gone; `wt rm {id}` to forget it",
        session.path.display()
    );
    for repo in gibus::prepare(&session, &cfg.repos)? {
        println!("{id}: opened a tab for {repo}");
    }
    if gibus::current().as_deref() == Some(id.as_str()) {
        println!("{id}: already here");
        return Ok(());
    }
    gibus::show(&id)
}

fn pick(reg: &Registry) -> Result<String> {
    let choices: Vec<Choice> = reg
        .sessions
        .iter()
        .map(|(id, entry)| {
            let members = Session::from_registry(reg, id)
                .and_then(|s| s.member_names())
                .unwrap_or_default();
            let mut line = format!("{id:<16} {}", entry.title.clone().unwrap_or_default());
            if !members.is_empty() {
                line.push_str(&format!("  [{}]", members.join(" ")));
            }
            Choice::new(id.clone(), line)
        })
        .collect();
    ui::pick_one(&choices, "session>")?.ok_or_else(|| anyhow::anyhow!("nothing picked"))
}
