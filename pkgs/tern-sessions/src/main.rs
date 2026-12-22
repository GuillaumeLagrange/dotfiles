//! tern-sessions: named Tern sessions (see lib.rs).

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use anyhow::{bail, Context, Result};
use tern_sessions::Tern;

const USAGE: &str = "\
tern-sessions open [--cwd DIR] NAME      go to a session, creating it in DIR (default: $HOME)
tern-sessions restart NAME               end its programs and open it anew
tern-sessions delete NAME                end its programs and forget it; files stay
tern-sessions list                       every session: name, whether it runs, its directory
tern-sessions color NAME COLOR           recolour a session
tern-sessions tab [--cwd DIR] NAME TAB [-- COMMAND...]
                                         open a tab in a session, created if needed, unshown
tern-sessions terminal [-e COMMAND...]   a window with no session, gone once closed";

/// A trimmed line of `wt`'s, where it is installed and succeeds.
fn wt(args: &[&str]) -> Option<String> {
    let out = Command::new("wt")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let line = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (out.status.success() && !line.is_empty()).then_some(line)
}

/// wt opens its own sessions, with a tab per member.
fn open(tern: &Tern, name: &str, cwd: Option<PathBuf>) -> Result<()> {
    if wt(&["path", "--exact", name]).is_some() {
        return Err(Command::new("wt").arg(name).exec()).context("running wt");
    }
    let main = || {
        (wt(&["main"])? == name)
            .then(|| wt(&["main", "--path"]))
            .flatten()
    };
    let root = tern
        .root(name)
        .or_else(|| main().map(PathBuf::from))
        .or(cwd)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .context("HOME is not set")?;
    tern.start(name, &root)?;
    if tern.tabs(name)?.is_empty() {
        tern.new_tab(name, &root, &tab_name(&root), &[])?;
    }
    tern.show(name)
}

fn tab_name(dir: &Path) -> String {
    Command::new("mux-name")
        .arg(dir)
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .unwrap_or_else(|| dir.display().to_string())
}

fn run(args: &[String]) -> Result<()> {
    let tern = Tern::configured().context("Tern is not set up on this machine")?;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (verb, mut rest) = args.split_first().context(USAGE)?;
    let mut cwd = None;
    if let ["--cwd", dir, tail @ ..] = rest {
        cwd = Some(std::path::absolute(dir)?);
        rest = tail;
    }
    match (*verb, rest) {
        ("open", [name]) => open(&tern, name, cwd),
        ("restart", [name]) => {
            let root = tern.root(name).or(cwd);
            tern.delete(name)?;
            open(&tern, name, root)
        }
        ("delete", [name]) => tern.delete(name),
        ("list", []) => {
            let mut names = tern.names();
            names.sort();
            for name in names {
                let state = if tern.is_live(&name) {
                    "running"
                } else {
                    "stopped"
                };
                let root = tern.root(&name).unwrap_or_default();
                println!("{name}\t{state}\t{}", root.display());
            }
            Ok(())
        }
        ("color", [name, color]) => {
            if !tern.update(|r, palette| r.set_color(name, color, palette))? {
                bail!("`{color}` is not in the palette");
            }
            Ok(())
        }
        ("tab", [name, tab, tail @ ..]) => {
            let command = match tail {
                [] => tail,
                ["--", command @ ..] => command,
                _ => bail!(USAGE),
            };
            let cwd = cwd.map_or_else(std::env::current_dir, Ok)?;
            tern.start(name, &tern.root(name).unwrap_or_else(|| cwd.clone()))?;
            tern.new_tab(name, &cwd, tab, command).map(drop)
        }
        ("terminal", tail) => {
            let command = match tail {
                [] => tail,
                ["-e" | "--", command @ ..] => command,
                _ => bail!(USAGE),
            };
            let cwd = cwd.map_or_else(std::env::current_dir, Ok)?;
            let command: Vec<String> = command.iter().map(|&a| a.to_owned()).collect();
            tern.terminal(&cwd, &command)
        }
        _ => bail!(USAGE),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("tern-sessions: {err:#}");
            ExitCode::FAILURE
        }
    }
}
