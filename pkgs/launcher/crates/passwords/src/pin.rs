//! The PIN asked before anything is listed. It lives in the Secret Service, read and written
//! through libsecret's secret-tool, and is only held in memory while the picker is locked and a
//! panel is on it. Once unlocked, the picker stays so while a panel is on it and for
//! `lock_after_seconds` after the last one left.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use launcher_core::{Ctx, Mode, Outcome, Status};
use serde::Deserialize;

/// The Secret Service attributes the PIN is stored under.
const ATTRIBUTES: [&str; 4] = ["service", "launcher", "kind", "passwords-pin"];
const LABEL: &str = "Launcher passwords PIN";
const MIN_LEN: usize = 4;
/// From this many wrong PINs in a row, one try per `RETRY_DELAY`.
const MAX_TRIES: u32 = 5;
const RETRY_DELAY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Deserialize)]
pub struct PinConfig {
    pub secret_tool: String,
    pub lock_after_seconds: u64,
}

enum Pin {
    Unread,
    Reading,
    /// None in the keyring: the next PIN typed twice becomes it.
    Unset,
    Chosen(String),
    Saving,
    Stored(String),
    ReadFailed(String),
}

struct State {
    pin: Pin,
    /// When the picker was unlocked, or last left while unlocked.
    unlocked: Option<SystemTime>,
    /// A panel is on the mode.
    open: bool,
    failures: u32,
    retry_at: Option<SystemTime>,
    /// What the last try got wrong.
    error: Option<String>,
}

pub(crate) struct Gate {
    config: PinConfig,
    state: Arc<Mutex<State>>,
}

impl State {
    fn is_unlocked(&self, lock_after: Duration) -> bool {
        self.unlocked
            .is_some_and(|at| self.open || at.elapsed().is_ok_and(|idle| idle < lock_after))
    }
}

impl Gate {
    pub(crate) fn new(config: PinConfig) -> Gate {
        Gate {
            config,
            state: Arc::new(Mutex::new(State {
                pin: Pin::Unread,
                unlocked: None,
                open: false,
                failures: 0,
                retry_at: None,
                error: None,
            })),
        }
    }

    fn lock_after(&self) -> Duration {
        Duration::from_secs(self.config.lock_after_seconds)
    }

    /// A panel opened on the mode: past the idle time it locks, and a locked picker reads the
    /// PIN, which may have changed since.
    pub(crate) fn open(&self, ctx: &Ctx) {
        let mut st = self.state.lock().unwrap();
        if !st.is_unlocked(self.lock_after()) {
            st.unlocked = None;
        }
        st.open = true;
        if st.unlocked.is_some() || matches!(st.pin, Pin::Reading | Pin::Saving) {
            return;
        }
        st.pin = Pin::Reading;
        st.error = None;
        let (secret_tool, state, ctx) = (
            self.config.secret_tool.clone(),
            self.state.clone(),
            ctx.clone(),
        );
        std::thread::spawn(move || {
            let read = lookup(&secret_tool);
            let mut st = state.lock().unwrap();
            if matches!(st.pin, Pin::Reading) {
                st.pin = match read {
                    Ok(Some(pin)) => Pin::Stored(pin),
                    Ok(None) => Pin::Unset,
                    Err(err) => Pin::ReadFailed(err),
                };
            }
            drop(st);
            ctx.updated(Mode::Passwords);
        });
    }

    /// The last panel left: the idle time starts, and a locked picker forgets the PIN.
    pub(crate) fn close(&self) {
        let mut st = self.state.lock().unwrap();
        st.open = false;
        if st.unlocked.is_some() {
            st.unlocked = Some(SystemTime::now());
        }
        if !matches!(st.pin, Pin::Saving) {
            st.pin = Pin::Unread;
        }
        st.error = None;
    }

    pub(crate) fn locked(&self) -> bool {
        !self.state.lock().unwrap().is_unlocked(self.lock_after())
    }

    pub(crate) fn prompt(&self) -> Option<String> {
        let st = self.state.lock().unwrap();
        if st.is_unlocked(self.lock_after()) {
            return None;
        }
        Some(
            match st.pin {
                Pin::Unset => "Choose a PIN",
                Pin::Chosen(_) => "Type the PIN again",
                _ => "PIN",
            }
            .to_owned(),
        )
    }

    /// What a locked picker says.
    pub(crate) fn status(&self) -> Option<Status> {
        let st = self.state.lock().unwrap();
        if let Some(err) = &st.error {
            return Some(Status::error(err.clone()));
        }
        match &st.pin {
            Pin::Reading => Some(Status::loading("Reading the PIN from the keyring\u{2026}")),
            Pin::Saving => Some(Status::loading("Saving the PIN to the keyring\u{2026}")),
            Pin::ReadFailed(err) => Some(Status::error(format!(
                "Reading the PIN from the keyring failed: {err}"
            ))),
            Pin::Unset => Some(Status::info(format!(
                "No PIN yet: choose one to lock the passwords ({MIN_LEN} characters or more)"
            ))),
            _ => None,
        }
    }

    pub(crate) fn unlock(&self, secret: &str, ctx: &Ctx) -> Outcome {
        let mut guard = self.state.lock().unwrap();
        let st = &mut *guard;
        if st.is_unlocked(self.lock_after()) {
            return Outcome::Stay;
        }
        st.error = None;
        let now = SystemTime::now();
        match &st.pin {
            Pin::Stored(pin) => {
                if let Some(wait) = st
                    .retry_at
                    .and_then(|at| at.duration_since(now).ok())
                    .filter(|w| !w.is_zero())
                {
                    st.error = Some(format!(
                        "Too many wrong PINs: try again in {} s",
                        wait.as_secs() + 1
                    ));
                } else if secret == pin {
                    st.unlocked = Some(now);
                    st.pin = Pin::Unread;
                    st.failures = 0;
                    st.retry_at = None;
                } else {
                    st.failures += 1;
                    if st.failures >= MAX_TRIES {
                        st.retry_at = Some(now + RETRY_DELAY);
                    }
                    st.error = Some("Wrong PIN".to_owned());
                }
            }
            Pin::Unset if secret.chars().count() < MIN_LEN => {
                st.error = Some(format!("A PIN has {MIN_LEN} characters or more"));
            }
            Pin::Unset => st.pin = Pin::Chosen(secret.to_owned()),
            Pin::Chosen(first) if first != secret => {
                st.pin = Pin::Unset;
                st.error = Some("The PINs differ: choose one again".to_owned());
            }
            Pin::Chosen(_) => {
                st.pin = Pin::Saving;
                let (secret_tool, secret, state, ctx) = (
                    self.config.secret_tool.clone(),
                    secret.to_owned(),
                    self.state.clone(),
                    ctx.clone(),
                );
                std::thread::spawn(move || {
                    let saved = store(&secret_tool, &secret);
                    let mut st = state.lock().unwrap();
                    match saved {
                        Ok(()) => {
                            st.pin = Pin::Unread;
                            st.unlocked = Some(SystemTime::now());
                        }
                        Err(err) => {
                            st.pin = Pin::Unset;
                            st.error = Some(format!("Saving the PIN failed: {err}"));
                        }
                    }
                    drop(st);
                    ctx.updated(Mode::Passwords);
                });
            }
            Pin::Unread | Pin::Reading => {
                st.error = Some("The PIN is still being read from the keyring".to_owned());
            }
            Pin::Saving | Pin::ReadFailed(_) => {}
        }
        Outcome::Stay
    }
}

/// The stored PIN: secret-tool exits 1 with nothing on stderr when there is none.
fn lookup(secret_tool: &str) -> Result<Option<String>, String> {
    let out = Command::new(secret_tool)
        .arg("lookup")
        .args(ATTRIBUTES)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("running {secret_tool}: {err}"))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stderr = stderr.trim();
    match (out.status.success(), stderr.is_empty()) {
        (true, _) => String::from_utf8(out.stdout)
            .map(Some)
            .map_err(|_| "the stored PIN is not UTF-8".to_owned()),
        (false, true) => Ok(None),
        (false, false) => Err(stderr.lines().next().unwrap_or(stderr).to_owned()),
    }
}

/// Stores the PIN, handed on stdin so it never shows in a command line.
fn store(secret_tool: &str, pin: &str) -> Result<(), String> {
    let mut child = Command::new(secret_tool)
        .arg("store")
        .arg(format!("--label={LABEL}"))
        .args(ATTRIBUTES)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("running {secret_tool}: {err}"))?;
    let written = child.stdin.take().unwrap().write_all(pin.as_bytes());
    let out = child
        .wait_with_output()
        .map_err(|err| format!("running {secret_tool}: {err}"))?;
    if out.status.success() && written.is_ok() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    Err(stderr
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map_or_else(
            || format!("{secret_tool} failed ({})", out.status),
            str::to_owned,
        ))
}
