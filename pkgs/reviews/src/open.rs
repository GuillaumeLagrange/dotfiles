//! Opens a PR in gibus: one to review in a tab `<repo>#<number>` of the
//! `reviews` wt session, one of mine on its repo's tab of the wt session holding
//! its branch, else of the main checkout's session.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Context, Result};
use wt_core::gibus::{self, Tab};

pub enum Pick {
    Review { url: String },
    Mine { url: String, branch: String },
}

/// Opens it, and returns the exit status. Run from the bar, there is no terminal to
/// print a failure in: it becomes a notification.
pub fn run(pick: Pick) -> i32 {
    let Err(err) = open(pick) else {
        return 0;
    };
    if std::io::stderr().is_terminal() {
        eprintln!("review: {err:#}");
    } else {
        notify(&["review failed", &format!("{err:#}")]);
    }
    1
}

fn notify(args: &[&str]) {
    let _ = Command::new("notify-send")
        .args(["-a", "review"])
        .args(args)
        .stdin(Stdio::null())
        .status();
}

/// https://github.com/<owner>/<repo>/pull/<number>
fn repo_of(url: &str) -> Result<&str> {
    url.strip_prefix("https://github.com/")
        .and_then(|rest| rest.split('/').nth(1))
        .filter(|repo| !repo.is_empty())
        .ok_or_else(|| anyhow!("not a GitHub PR URL: {url}"))
}

/// A command's trimmed stdout, its stderr in the error when it fails.
fn output(cmd: &mut Command) -> Result<String> {
    let out = cmd
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("failed to run {cmd:?}"))?;
    if !out.status.success() {
        bail!(
            "{cmd:?} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn wt(args: &[&str]) -> Result<String> {
    output(Command::new("wt").args(args))
}

fn git_ok(dir: &Path, args: &[&str]) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Uncommitted work: a submodule merely at another commit than recorded is not,
/// since `git submodule update` after the checkout puts it back; edits inside one are.
fn dirty(dir: &Path) -> bool {
    !git_ok(dir, &["diff", "--quiet", "--ignore-submodules=all"])
        || !git_ok(dir, &["diff", "--cached", "--quiet"])
        || !git_ok(
            dir,
            &[
                "submodule",
                "--quiet",
                "foreach",
                "--recursive",
                "git diff --quiet && git diff --cached --quiet",
            ],
        )
}

/// Checks the branch out in the main checkout, before its tab opens so its shell
/// starts on it. Uncommitted changes leave it alone: the tab still opens, to deal
/// with them.
fn check_out(dir: &Path, repo: &str, url: &str, branch: &str) -> Result<()> {
    let current = output(
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["branch", "--show-current"]),
    )?;
    if current == branch {
        return Ok(());
    }
    let body = format!("{branch} is not checked out in {}", dir.display());
    if dirty(dir) {
        notify(&[
            "-u",
            "critical",
            &format!("{repo}: uncommitted changes"),
            &body,
        ]);
        return Ok(());
    }
    let checked_out = output(
        Command::new("gh")
            .args(["pr", "checkout", url])
            .current_dir(dir),
    )
    .and_then(|_| {
        output(
            Command::new("git")
                .args(["submodule", "--quiet", "update", "--init", "--recursive"])
                .current_dir(dir),
        )
    });
    if let Err(err) = checked_out {
        eprintln!("review: {err:#}");
        notify(&["-u", "critical", &format!("{repo}: checkout failed"), &body]);
    }
    Ok(())
}

/// The checkout runs in an interactive zsh so direnv loads the repo on cd, and the
/// pane falls back to a shell once nvim exits or a step fails. Diffy opens in a tab
/// of its own: the startup tab, an empty [No Name], is closed behind it.
const CHECKOUT: &str = r#"cd -- "$1" && git fetch --all && gh pr checkout --force "$2" && nvim -c "Diffy branch" -c "1tabclose"; exec zsh -i"#;

struct Target {
    session: String,
    root: PathBuf,
    repo: String,
    url: String,
    /// A wt session whose members' tabs `wt tabs` lays out.
    members: bool,
    kind: Kind,
}

enum Kind {
    Review { tab: String },
    Mine { dir: PathBuf },
}

fn target(pick: Pick) -> Result<Target> {
    match pick {
        Pick::Mine { url, branch } => {
            let repo = repo_of(&url)?.to_owned();
            let listed: Vec<serde_json::Value> =
                serde_json::from_str(&wt(&["ls", "--json"])?).context("parsing `wt ls --json`")?;
            let holding = listed.iter().find_map(|s| {
                s["members"]
                    .as_array()?
                    .iter()
                    .any(|m| m["repo"] == repo.as_str() && m["branch"] == branch.as_str())
                    .then(|| s["id"].as_str())?
            });
            let (session, root, members) = match holding {
                Some(id) => (id.to_owned(), wt(&["path", "--exact", id])?, true),
                None => (wt(&["main"])?, wt(&["main", "--path"])?, false),
            };
            let root = PathBuf::from(root);
            let dir = root.join(&repo);
            if !dir.is_dir() {
                bail!("no checkout of {repo} in {}", root.display());
            }
            if !members {
                check_out(&dir, &repo, &url, &branch)?;
            }
            Ok(Target {
                session,
                root,
                repo,
                url,
                members,
                kind: Kind::Mine { dir },
            })
        }
        Pick::Review { url } => {
            let repo = repo_of(&url)?.to_owned();
            let session = "reviews".to_owned();
            let root = PathBuf::from(
                wt(&["path", "--exact", &session])
                    .map_err(|_| anyhow!("no wt session {session}, create it with wt new"))?,
            );
            // A mirror symlink, or a repo the mirror lacks (cloned after the session
            // was made), becomes a worktree; wt refuses a name the workspace has no
            // repo for.
            let path = root.join(&repo);
            if path.is_symlink() || !path.exists() {
                output(Command::new("wt").args(["add", &repo]).current_dir(&root))?;
            }
            let number = url.rsplit('/').next().unwrap_or_default();
            Ok(Target {
                session,
                root,
                kind: Kind::Review {
                    tab: format!("{repo}#{number}"),
                },
                repo,
                url,
                members: false,
            })
        }
    }
}

fn open(pick: Pick) -> Result<()> {
    let t = target(pick)?;
    let session = t.session.as_str();
    // The tab a new session starts with, which goes once it has one of use.
    let startup = if t.members {
        wt(&["tabs", session])?;
        None
    } else {
        gibus::up(session, &t.root)?
    };
    match &t.kind {
        Kind::Review { tab } => open_review_tab(&t, tab)?,
        Kind::Mine { dir } => open_repo_tab(&t, dir)?,
    }
    if let Some(pane) = startup {
        gibus::act(pane, &["close-tab"])?;
    }
    gibus::show(session)
}

fn open_review_tab(t: &Target, tab: &str) -> Result<()> {
    let session = t.session.as_str();
    let tabs = gibus::tabs(session)?;
    if let Some(existing) = tabs.iter().find(|x| x.name == tab) {
        return show(existing);
    }
    let command = ["zsh", "-i", "-c", CHECKOUT, "zsh", &t.repo, &t.url];
    gibus::new_tab(session, tab, &t.root, &command)?;
    // Another PR of the repo shares its worktree: its tab is closed once the new
    // one exists, so the session never runs out of tabs, which would end it.
    let prefix = format!("{}#", t.repo);
    for stale in tabs.iter().filter(|x| x.name.starts_with(&prefix)) {
        gibus::act(stale.pane()?, &["close-tab"])?;
    }
    Ok(())
}

/// The tab of a repo, by the last word of its name as wt matches it, or a review
/// tab of the repo (<repo>#<number>) in the reviews session.
fn open_repo_tab(t: &Target, dir: &Path) -> Result<()> {
    let session = t.session.as_str();
    let prefix = format!("{}#", t.repo);
    let is_its = |tab: &&Tab| {
        gibus::tab_is_for(&tab.name, &t.repo)
            || tab
                .name
                .split_whitespace()
                .last()
                .is_some_and(|word| word.starts_with(&prefix))
    };
    if let Some(tab) = gibus::tabs(session)?.iter().find(is_its) {
        return show(tab);
    }
    gibus::new_tab(session, &gibus::tab_name(dir, &t.repo), dir, &[])?;
    Ok(())
}

fn show(tab: &Tab) -> Result<()> {
    gibus::act(tab.pane()?, &["show"])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_of_takes_the_repo_from_a_pr_url() {
        assert_eq!(
            repo_of("https://github.com/acme/app/pull/7").unwrap(),
            "app"
        );
        assert!(repo_of("https://example.com/acme/app/pull/7").is_err());
    }
}
