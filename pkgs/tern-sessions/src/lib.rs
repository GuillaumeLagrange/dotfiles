//! Named Tern sessions, each a Tern of its own: its own daemon, settings directory and
//! window.
//!
//! Tern ends a window's sessions when the window closes while another of the same daemon
//! stays open. With a daemon per session every window is its daemon's last, so closing one
//! only detaches: the programs run on, and the session opens again as it was, after a
//! reboot included.
//!
//!   $XDG_CONFIG_HOME/tern-sessions/config.json   {"tern", "palette"}, from home-manager;
//!                                                without it this machine does not use Tern
//!   $XDG_CONFIG_HOME/tern/                       settings.json, plugins and themes, shared
//!   $XDG_STATE_HOME/tern-sessions/sessions.json  the sessions' colours and order
//!   $XDG_STATE_HOME/tern-sessions/niri.kdl       the window rules that follow from them
//!   $XDG_STATE_HOME/tern-sessions/<name>/        TERN_CONFIG_DIR of the session
//!     root          the directory it works in; a directory without it is no session
//!     daemon.sock   TERN_DAEMON_SOCKET. Tern saves the session beside its socket, so it is
//!                   not in $XDG_RUNTIME_DIR, which a reboot empties

mod looks;

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;

pub use looks::{Entry, Registry, Swatch};

pub const APP_ID: &str = "so.stencil.tern";

/// What says which pane this is, of Tern or zellij: another session must not see it.
const PANE_VARS: [&str; 8] = [
    "TERN_PANE",
    "TERN_PANE_SOCKET",
    "TERN_WINDOW_KEY",
    "TERN_WINDOW_SOCKET",
    "TERN_WINDOW_PANE",
    "ZELLIJ",
    "ZELLIJ_SESSION_NAME",
    "ZELLIJ_PANE_ID",
];

const POLL: Duration = Duration::from_millis(50);

#[derive(Deserialize)]
struct Config {
    tern: PathBuf,
    palette: Vec<Swatch>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    /// Empty for one never named.
    pub name: String,
    pub blocks: Vec<u64>,
}

pub struct Tern {
    exe: PathBuf,
    palette: Vec<Swatch>,
    shared: PathBuf,
    state: PathBuf,
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(fallback))
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub fn valid_name(name: &str) -> bool {
    // The socket's path has to fit in a sockaddr_un.
    !name.is_empty()
        && !name.starts_with(['-', '.'])
        && name.len() <= 48
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

impl Tern {
    /// None on a machine that does not use Tern.
    pub fn configured() -> Option<Self> {
        let config = xdg("XDG_CONFIG_HOME", ".config");
        let text = fs::read_to_string(config.join("tern-sessions/config.json")).ok()?;
        let Config { tern, palette } = serde_json::from_str(&text).ok()?;
        Some(Self {
            exe: tern,
            palette,
            shared: config.join("tern"),
            state: xdg("XDG_STATE_HOME", ".local/state").join("tern-sessions"),
        })
    }

    pub fn palette(&self) -> &[Swatch] {
        &self.palette
    }

    fn dir(&self, name: &str) -> PathBuf {
        self.state.join(name)
    }

    fn socket(&self, name: &str) -> PathBuf {
        self.dir(name).join("daemon.sock")
    }

    /// The directory a session works in; None when there is no such session.
    pub fn root(&self, name: &str) -> Option<PathBuf> {
        let root = fs::read_to_string(self.dir(name).join("root")).ok()?;
        Some(PathBuf::from(root.trim_end_matches('\n')))
    }

    /// Every session, in no particular order.
    pub fn names(&self) -> Vec<String> {
        let Ok(dirs) = fs::read_dir(&self.state) else {
            return Vec::new();
        };
        dirs.flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| self.root(name).is_some())
            .collect()
    }

    /// The session this process runs in.
    pub fn current(&self) -> Option<String> {
        std::env::var_os("TERN_PANE")?;
        let dir = PathBuf::from(std::env::var_os("TERN_CONFIG_DIR")?);
        let name = dir.strip_prefix(&self.state).ok()?.to_str()?.to_owned();
        self.root(&name).map(|_| name)
    }

    pub fn is_live(&self, name: &str) -> bool {
        UnixStream::connect(self.socket(name)).is_ok()
    }

    /// `tern` for the Tern whose directory is `dir`, from `$HOME`: started anywhere else, a
    /// window opens a tab there.
    fn command(&self, dir: &Path) -> Command {
        let mut cmd = Command::new(&self.exe);
        cmd.env("TERN_CONFIG_DIR", dir)
            .env("TERN_DAEMON_SOCKET", dir.join("daemon.sock"))
            .current_dir(home())
            .stdin(Stdio::null());
        for var in PANE_VARS {
            cmd.env_remove(var);
        }
        cmd
    }

    fn run(&self, name: &str, args: &[&str]) -> Result<serde_json::Value> {
        let out = self
            .command(&self.dir(name))
            .args(args)
            .output()
            .with_context(|| format!("running {}", self.exe.display()))?;
        ensure!(
            out.status.success(),
            "tern {} in `{name}`: {}",
            args[0],
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(serde_json::from_slice(&out.stdout).unwrap_or(serde_json::Value::Null))
    }

    /// Starts the session's daemon unless it runs, creating the session in `root` if it is
    /// new. Tabs saved from an earlier run come back with it; a new session has none.
    pub fn start(&self, name: &str, root: &Path) -> Result<()> {
        ensure!(valid_name(name), "`{name}` is not a usable session name");
        let dir = self.dir(name);
        self.prepare(&dir)?;
        fs::write(dir.join("root"), format!("{}\n", root.display()))?;
        self.update(|registry, palette| registry.ensure(name, palette))?;
        if self.is_live(name) {
            return Ok(());
        }
        let mut daemon = self.spawn_daemon(&dir)?;
        while !self.is_live(name) {
            // One started meanwhile holds the lock and makes this one leave.
            if let Some(status) = daemon.try_wait()? {
                ensure!(status.success(), "the daemon of `{name}` ended: {status}");
            }
            std::thread::sleep(POLL);
        }
        Ok(())
    }

    /// A settings directory on the shared settings, past Tern's first-run dialogs.
    fn prepare(&self, dir: &Path) -> Result<()> {
        fs::create_dir_all(dir.join("omp"))?;
        for shared in ["settings.json", "plugins"] {
            match std::os::unix::fs::symlink(self.shared.join(shared), dir.join(shared)) {
                Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
                _ => {}
            }
        }
        for (file, text) in [("welcomed", ""), ("omp/state.json", r#"{"offered":true}"#)] {
            if !dir.join(file).exists() {
                fs::write(dir.join(file), text)?;
            }
        }
        Ok(())
    }

    fn spawn_daemon(&self, dir: &Path) -> Result<Child> {
        let mut cmd = self.command(dir);
        cmd.arg("daemon")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // SAFETY: setsid is async-signal-safe. Without it the daemon dies with the terminal.
        unsafe {
            cmd.pre_exec(|| match setsid() {
                -1 => Err(std::io::Error::last_os_error()),
                _ => Ok(()),
            });
        }
        cmd.spawn().context("starting Tern's daemon")
    }

    pub fn tabs(&self, name: &str) -> Result<Vec<Tab>> {
        let tree = self.run(name, &["ls", "--json"])?;
        let list =
            |v: &serde_json::Value, key: &str| v[key].as_array().cloned().unwrap_or_default();
        Ok(list(&tree, "sessions")
            .iter()
            .flat_map(|session| list(session, "tabs"))
            .map(|tab| Tab {
                name: tab["name"].as_str().unwrap_or_default().to_owned(),
                blocks: list(&tab, "blocks")
                    .iter()
                    .filter_map(|block| block["id"].as_u64())
                    .collect(),
            })
            .collect())
    }

    /// Opens a tab running `command`, a shell when it is empty, and returns its block. The
    /// session needs no window for that.
    pub fn new_tab(&self, name: &str, cwd: &Path, tab: &str, command: &[&str]) -> Result<u64> {
        let tree = self.run(name, &["ls", "--json"])?;
        let session = tree["sessions"][0]["id"].as_u64().map(|id| id.to_string());
        let cwd = cwd.to_string_lossy();
        let mut args = match &session {
            Some(id) => vec!["new", "tab", id],
            None => vec!["new", "session", name],
        };
        args.extend(["--json", "--cwd", &cwd]);
        if !command.is_empty() {
            args.push("--");
            args.extend(command);
        }
        let block = self.run(name, &args)?["block"]
            .as_u64()
            .context("tern new printed no block")?;
        self.run(name, &["rename", &block.to_string(), tab])?;
        Ok(block)
    }

    /// Makes the tab holding `block` the one shown, now or when the window opens.
    pub fn focus(&self, name: &str, block: u64) -> Result<()> {
        self.run(name, &["focus", &block.to_string()]).map(drop)
    }

    pub fn close_tab(&self, name: &str, tab: &Tab) -> Result<()> {
        for block in &tab.blocks {
            self.run(name, &["close", &block.to_string()])?;
        }
        Ok(())
    }

    /// Focuses the session's window, or opens one.
    pub fn show(&self, name: &str) -> Result<()> {
        let mut window = self.command(&self.dir(name));
        if std::env::var_os("NIRI_SOCKET").is_none() {
            window.stdout(Stdio::null()).stderr(Stdio::null());
            window.process_group(0).spawn().context("starting Tern")?;
            return Ok(());
        }
        if let Some(id) = niri_window(name)? {
            return niri(&["action", "focus-window", "--id", &id.to_string()]).map(drop);
        }
        let dir = self.dir(name);
        // As niri's child, which outlives the caller, with the session's environment.
        niri(&[
            "action",
            "spawn",
            "--",
            "env",
            "-C",
            &home().to_string_lossy(),
            &format!("TERN_CONFIG_DIR={}", dir.display()),
            &format!("TERN_DAEMON_SOCKET={}", dir.join("daemon.sock").display()),
            &self.exe.to_string_lossy(),
        ])?;
        // Tern has one app id and names the session in the title, too late for a window rule
        // to open it full width.
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Some(id) = niri_window(name)? {
                return niri(&[
                    "action",
                    "set-window-width",
                    "--id",
                    &id.to_string(),
                    "100%",
                ])
                .map(drop);
            }
            std::thread::sleep(POLL);
        }
        Ok(())
    }

    /// Ends the session's programs and forgets it, its colour aside. The files it worked on
    /// stay.
    pub fn delete(&self, name: &str) -> Result<()> {
        if std::env::var_os("NIRI_SOCKET").is_some() {
            while let Some(id) = niri_window(name)? {
                niri(&["action", "close-window", "--id", &id.to_string()])?;
                std::thread::sleep(POLL);
            }
        }
        // First: stopping the daemon ends this process when it runs in the session.
        match fs::remove_file(self.dir(name).join("root")) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
            removed => removed?,
        }
        if self.is_live(name) {
            self.run(name, &["daemon", "stop"])?;
            while self.is_live(name) {
                std::thread::sleep(POLL);
            }
        }
        fs::remove_dir_all(self.dir(name))?;
        Ok(())
    }

    /// A window with no session, gone with everything in it once closed: a plain terminal.
    /// Returns when it closes.
    pub fn terminal(&self, cwd: &Path, command: &[String]) -> Result<()> {
        let runtime = xdg("XDG_RUNTIME_DIR", ".cache").join("tern-terminals");
        let dir = runtime.join(std::process::id().to_string());
        // A pid used before, by a terminal killed before it could clean up.
        let _ = fs::remove_dir_all(&dir);
        self.prepare(&dir)?;
        std::os::unix::fs::symlink(self.shared.join("themes"), dir.join("themes"))?;
        let mut window = self.command(&dir);
        window.env("TERN_THROWAWAY", "1").current_dir(cwd);
        if command.is_empty() {
            window.arg(cwd);
        } else {
            window.arg("-e").args(command);
        }
        let status = window.status().context("starting Tern");
        let _ = self.command(&dir).args(["daemon", "stop"]).output();
        while UnixStream::connect(dir.join("daemon.sock")).is_ok() {
            std::thread::sleep(POLL);
        }
        fs::remove_dir_all(&dir)?;
        let status = status?;
        ensure!(status.success(), "tern exited with {status}");
        Ok(())
    }

    pub fn registry(&self) -> Registry {
        fs::read_to_string(self.state.join("sessions.json"))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Changes the registry under a lock, then brings what follows from it up to date.
    pub fn update<R>(&self, change: impl FnOnce(&mut Registry, &[Swatch]) -> R) -> Result<R> {
        fs::create_dir_all(&self.state)?;
        let lock = File::create(self.state.join("lock"))?;
        lock.lock()?;
        let mut registry = self.registry();
        let out = change(&mut registry, &self.palette);
        write_if_changed(
            &self.state.join("sessions.json"),
            &serde_json::to_string_pretty(&registry)?,
        )?;
        write_if_changed(
            &self.state.join("niri.kdl"),
            &looks::niri_rules(&registry, &self.palette),
        )?;
        for entry in &registry.sessions {
            let dir = self.dir(&entry.name);
            if dir.is_dir() {
                self.write_theme(&dir, registry.swatch(&entry.name, &self.palette))?;
            }
        }
        Ok(out)
    }

    /// The shared themes with the session's colour as the accent; Tern reloads them live.
    fn write_theme(&self, dir: &Path, swatch: Option<&Swatch>) -> Result<()> {
        let Ok(themes) = fs::read_dir(self.shared.join("themes")) else {
            return Ok(());
        };
        for theme in themes.flatten() {
            let mut css = fs::read_to_string(theme.path())?;
            if let Some(swatch) = swatch {
                css.push_str(&format!("\n:root {{\n\t--accent: {};\n}}\n", swatch.color));
            }
            write_if_changed(&dir.join("themes").join(theme.file_name()), &css)?;
        }
        Ok(())
    }
}

/// In place, not renamed over: the bar and niri watch these files by path.
fn write_if_changed(path: &Path, text: &str) -> Result<()> {
    if fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    File::create(path)?.write_all(text.as_bytes())?;
    Ok(())
}

fn niri(args: &[&str]) -> Result<Vec<u8>> {
    let out = Command::new("niri")
        .args(["msg", "--json"])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .context("running niri")?;
    if !out.status.success() {
        bail!("niri: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(out.stdout)
}

/// The window showing a session, by the title the `dotfiles` plugin gives it.
fn niri_window(name: &str) -> Result<Option<u64>> {
    #[derive(Deserialize)]
    struct Window {
        id: u64,
        title: Option<String>,
        app_id: Option<String>,
    }
    let windows: Vec<Window> = serde_json::from_slice(&niri(&["windows"])?)?;
    Ok(windows
        .into_iter()
        .filter(|w| w.app_id.as_deref() == Some(APP_ID))
        .find(|w| {
            let title = w.title.as_deref().unwrap_or_default();
            title
                .strip_prefix(name)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(" | "))
        })
        .map(|w| w.id))
}

extern "C" {
    fn setsid() -> i32;
}
