//! guipane: run a GUI app inside a terminal pane.
//!
//! Under a niri that can embed windows (see embed.rs), niri draws the app over the pane itself.
//! Otherwise the app runs in its own headless cage, sized to the pane in pixels: its frames are
//! captured and drawn into the pane with the kitty graphics protocol, and the pane's keys and
//! mouse are replayed to it, so in zellij it is a pane like any other.

mod embed;
mod keys;
mod kitty;
mod term;
mod wl;
mod zellij_keys;

use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use rustix::event::{poll, PollFd, PollFlags, Timespec};

use crate::keys::Keymap;
use crate::kitty::{Frame, Tiles, DELETE_ALL};
use crate::term::{Decoder, Input, RawMode};

const USAGE: &str = "usage: guipane [--cage] [--no-keyboard] [--scale S] [--fps N] [--] COMMAND [ARGS...]

Runs COMMAND, a Wayland (or X11) GUI app, inside this zellij pane: drawn by niri over the pane
when niri can embed windows, else in a headless cage drawn with kitty graphics.
--cage   use the cage even when niri can embed
--no-keyboard  embedded: the app never gets the keyboard, only the pointer (a preview)
--scale  cage: output scale of the app (default: $GUIPANE_SCALE, else the focused niri output's, else 1)
--fps    cage: most frames a second drawn into the pane (default 30)";

struct Options {
    cage: bool,
    no_keyboard: bool,
    scale: Option<f64>,
    fps: u32,
    command: Vec<OsString>,
}

fn parse(args: Vec<OsString>) -> Result<Options, String> {
    let mut options = Options {
        cage: false,
        no_keyboard: false,
        scale: None,
        fps: 30,
        command: Vec::new(),
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let value = |args: &mut std::vec::IntoIter<OsString>| {
            args.next()
                .and_then(|v| v.into_string().ok())
                .ok_or_else(|| format!("{} needs a value", arg.to_string_lossy()))
        };
        match arg.to_str() {
            Some("--scale") => {
                let v = value(&mut args)?;
                options.scale = Some(v.parse().map_err(|_| format!("bad scale {v}"))?);
            }
            Some("--fps") => {
                let v = value(&mut args)?;
                options.fps = v
                    .parse()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or(format!("bad fps {v}"))?;
            }
            Some("--cage") => options.cage = true,
            Some("--no-keyboard") => options.no_keyboard = true,
            Some("-h" | "--help") => return Err(USAGE.into()),
            Some("--") => {
                options.command.extend(args);
                break;
            }
            _ => {
                options.command.push(arg);
                options.command.extend(args);
                break;
            }
        }
    }
    if options.command.is_empty() {
        return Err(USAGE.into());
    }
    Ok(options)
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.first().and_then(|a| a.to_str()) == Some("__exec") {
        exec_child(&args[1..]);
    }
    match parse(args).and_then(run) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Inside cage: tells the parent which display cage made, then becomes the app.
fn exec_child(args: &[OsString]) -> ! {
    let report = Path::new(&args[0]);
    let display = std::env::var_os("WAYLAND_DISPLAY").unwrap_or_default();
    let tmp = report.with_extension("tmp");
    if std::fs::write(&tmp, display.as_encoded_bytes())
        .and_then(|_| std::fs::rename(&tmp, report))
        .is_err()
    {
        std::process::exit(1);
    }
    let error = Command::new(&args[1]).args(&args[2..]).exec();
    eprintln!("guipane: {}: {error}", args[1].to_string_lossy());
    std::process::exit(127);
}

fn auto_scale() -> f64 {
    if let Some(scale) = std::env::var("GUIPANE_SCALE")
        .ok()
        .and_then(|s| s.parse().ok())
    {
        return scale;
    }
    let output = Command::new("niri")
        .args(["msg", "-j", "focused-output"])
        .stderr(Stdio::null())
        .output();
    output
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|json| {
            let at = json.find("\"scale\":")? + "\"scale\":".len();
            let rest = &json[at..];
            let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
            rest[..end].parse().ok()
        })
        .unwrap_or(1.0)
}

struct Work {
    dir: PathBuf,
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Cage(Child);

impl Drop for Cage {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            let _ = rustix::process::kill_process(
                rustix::process::Pid::from_child(&self.0),
                rustix::process::Signal::TERM,
            );
            let _ = self.0.wait();
        }
    }
}

fn run(options: Options) -> Result<ExitCode, String> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .ok_or("XDG_RUNTIME_DIR is not set")?;
    let work = Work {
        dir: runtime.join(format!("guipane-{}", std::process::id())),
    };
    std::fs::create_dir_all(&work.dir).map_err(|e| e.to_string())?;
    let report = work.dir.join("display");
    let log_path = work.dir.join("log");
    let log = std::fs::File::create(&log_path).map_err(|e| e.to_string())?;
    let debug = std::env::var_os("GUIPANE_DEBUG").is_some();
    if !options.cage && embed::available() {
        return embed::run(&options.command, options.no_keyboard, log, debug);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let scale = options.scale.unwrap_or_else(auto_scale);

    let child = Command::new("cage")
        .arg("--")
        .arg(&exe)
        .arg("__exec")
        .arg(&report)
        .args(&options.command)
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .env_remove("DISPLAY")
        .env_remove("NIRI_SOCKET")
        .env_remove("SWAYSOCK")
        .env("WLR_BACKENDS", "headless")
        .env("WLR_LIBINPUT_NO_DEVICES", "1")
        .env("WLR_HEADLESS_OUTPUTS", "1")
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(|e| e.to_string())?)
        .stderr(log.try_clone().map_err(|e| e.to_string())?)
        .spawn()
        .map_err(|e| format!("cage: {e}"))?;
    let mut cage = Cage(child);

    let started = Instant::now();
    let display = loop {
        if let Ok(display) = std::fs::read_to_string(&report) {
            break display;
        }
        if let Ok(Some(status)) = cage.0.try_wait() {
            let log = std::fs::read_to_string(&log_path).unwrap_or_default();
            return Err(format!(
                "cage exited ({status}) before starting the app:\n{log}"
            ));
        }
        if started.elapsed() > Duration::from_secs(10) {
            return Err("cage did not start the app within 10s".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    };

    let mut keymap = Keymap::us();
    let mut wayland = wl::Wayland::connect(&runtime.join(display.trim()), &keymap)?;
    let qh = wayland.queue.handle();

    let (signals, signal_writer) = UnixStream::pair().map_err(|e| e.to_string())?;
    signals.set_nonblocking(true).map_err(|e| e.to_string())?;
    for signal in [
        signal_hook::consts::SIGWINCH,
        signal_hook::consts::SIGCHLD,
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGHUP,
    ] {
        let writer = signal_writer.try_clone().map_err(|e| e.to_string())?;
        signal_hook::low_level::pipe::register(signal, writer).map_err(|e| e.to_string())?;
    }
    let quit = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGHUP] {
        signal_hook::flag::register(signal, quit.clone()).map_err(|e| e.to_string())?;
    }

    // From here on the pane is ours: errors go to the log.
    let raw = RawMode::enter();
    let _ = rustix::stdio::dup2_stderr(log.as_fd());

    let mut tiles = Tiles::new(term::size());
    let px = tiles.size().px();
    wayland.state.want_size(px.0, px.1, scale, &qh);
    let mut repaint_all = true;
    let interval = Duration::from_secs(1) / options.fps;
    let mut last_draw = Instant::now() - interval;
    let mut retry_at: Option<Instant> = None;
    let mut decoder = Decoder::default();
    let mut inputs = Vec::new();
    let mut stdin_buf = vec![0u8; 65536];
    let mut stats = (0usize, 0usize, Instant::now());
    let mut stdout = std::io::stdout().lock();
    let stdin = rustix::stdio::stdin();

    let status = 'main: loop {
        let now = Instant::now();
        let mut timeout: Option<Duration> = None;
        // The next frame is captured while the last one waits out the interval.
        if wayland.state.captured.is_some() {
            timeout = Some((last_draw + interval).saturating_duration_since(now));
        } else if !wayland.state.capturing() {
            match retry_at {
                Some(at) if now < at => timeout = Some(at - now),
                _ => {
                    retry_at = None;
                    wayland.state.capture(&qh);
                }
            }
        }
        wayland.conn.flush().map_err(|e| e.to_string())?;
        let guard = loop {
            match wayland.queue.prepare_read() {
                Some(guard) => break guard,
                None => {
                    wayland
                        .queue
                        .dispatch_pending(&mut wayland.state)
                        .map_err(|e| e.to_string())?;
                }
            }
        };
        let (stdin_ready, wayland_ready, signal_ready) = {
            let mut fds = [
                PollFd::new(&stdin, PollFlags::IN),
                PollFd::from_borrowed_fd(guard.connection_fd(), PollFlags::IN),
                PollFd::new(&signals, PollFlags::IN),
            ];
            let timespec = timeout.map(|t| Timespec {
                tv_sec: t.as_secs() as i64,
                tv_nsec: t.subsec_nanos() as i64,
            });
            match poll(&mut fds, timespec.as_ref()) {
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(e) => return Err(e.to_string()),
            }
            let ready = |fd: &PollFd| !fd.revents().is_empty();
            (ready(&fds[0]), ready(&fds[1]), ready(&fds[2]))
        };
        if wayland_ready {
            if let Err(e) = guard.read() {
                if !matches!(&e, wayland_client::backend::WaylandError::Io(io) if io.kind() == std::io::ErrorKind::WouldBlock)
                {
                    // The compositor went away: the app has exited.
                    break 'main cage.0.wait().ok();
                }
            }
        } else {
            drop(guard);
        }
        wayland
            .queue
            .dispatch_pending(&mut wayland.state)
            .map_err(|e| e.to_string())?;

        if wayland.state.capture_failed {
            wayland.state.capture_failed = false;
            wayland.state.buffer = None;
            // The failed frame's damage is lost with it.
            repaint_all = true;
            retry_at = Some(Instant::now() + Duration::from_millis(50));
        }
        let mut captured = if Instant::now() >= last_draw + interval {
            wayland.state.captured.take()
        } else {
            None
        };
        // A frame from before the output took the pane's size would leave the tiles it
        // does not cover black: wait for one of the right size, unless the size was refused.
        if let (Some(_), Some(buffer)) = (&captured, &wayland.state.buffer) {
            if (buffer.width, buffer.height) != tiles.size().px() && !wayland.state.size_refused {
                captured = None;
                repaint_all = true;
            }
        }
        if let Some(captured) = captured {
            let buffer = wayland
                .state
                .buffer
                .as_ref()
                .expect("a captured frame has a buffer");
            let frame = Frame {
                data: buffer.data(),
                width: buffer.width,
                height: buffer.height,
                stride: buffer.stride,
                bgr: matches!(
                    buffer.format,
                    wayland_client::protocol::wl_shm::Format::Xrgb8888
                        | wayland_client::protocol::wl_shm::Format::Argb8888
                ),
                y_invert: captured.y_invert,
            };
            let dirty = if repaint_all {
                tiles.all()
            } else {
                let mut dirty = vec![false; tiles.all().len()];
                for rect in &captured.damage {
                    let mut rect = *rect;
                    if captured.y_invert {
                        rect.y = buffer.height.saturating_sub(rect.y + rect.h);
                    }
                    tiles.mark(&mut dirty, rect);
                }
                dirty
            };
            if debug {
                eprintln!(
                    "guipane: frame {}x{} pane {:?} repaint_all {repaint_all} damage {:?}",
                    buffer.width,
                    buffer.height,
                    tiles.size().px(),
                    captured.damage
                );
            }
            repaint_all = false;
            let bytes = tiles.draw(&frame, &dirty);
            if debug {
                stats.0 += 1;
                stats.1 += dirty.iter().filter(|d| **d).count();
                if stats.2.elapsed() >= Duration::from_secs(2) {
                    let secs = stats.2.elapsed().as_secs_f64();
                    eprintln!(
                        "guipane: {:.1} frames/s, {:.0} tiles/s of {}",
                        stats.0 as f64 / secs,
                        stats.1 as f64 / secs,
                        dirty.len()
                    );
                    stats = (0, 0, Instant::now());
                }
            }
            if stdout
                .write_all(bytes)
                .and_then(|_| stdout.flush())
                .is_err()
            {
                break 'main None;
            }
            last_draw = Instant::now();
        }

        if stdin_ready {
            match rustix::io::read(stdin, &mut stdin_buf) {
                Ok(0) => break 'main None,
                Ok(n) => {
                    if debug {
                        eprintln!(
                            "guipane: read {:?}",
                            String::from_utf8_lossy(&stdin_buf[..n])
                        );
                    }
                    decoder.feed(&stdin_buf[..n], &mut inputs)
                }
                Err(rustix::io::Errno::INTR | rustix::io::Errno::AGAIN) => {}
                Err(_) => break 'main None,
            }
            let size = tiles.size();
            for input in inputs.drain(..) {
                if debug {
                    eprintln!("guipane: input {input:?}");
                }
                let mut type_key = |key, mods| {
                    if keymap.learn(key) {
                        let _ = wayland.state.set_keymap(&keymap.text);
                    }
                    if let Some(stroke) = keymap.stroke(key, mods) {
                        wayland.state.key(&stroke);
                    }
                };
                match input {
                    Input::Key(key, mods) => type_key(key, mods),
                    Input::Paste(text) => {
                        for c in text.chars() {
                            let key = match c {
                                '\n' | '\r' => term::Key::Enter,
                                '\t' => term::Key::Tab,
                                c => term::Key::Char(c),
                            };
                            type_key(key, term::Mods::default());
                        }
                    }
                    Input::Mouse(kind, col, row, _) => {
                        let x = col as u32 * size.cell_w + size.cell_w / 2;
                        let y = row as u32 * size.cell_h + size.cell_h / 2;
                        wayland.state.pointer(kind, x, y, size.px());
                    }
                }
            }
        }

        if signal_ready {
            let mut drain = [0u8; 64];
            while matches!((&signals).read(&mut drain), Ok(n) if n > 0) {}
            if quit.load(std::sync::atomic::Ordering::Relaxed) {
                break 'main None;
            }
            if let Ok(Some(status)) = cage.0.try_wait() {
                break 'main Some(status);
            }
            let size = term::size();
            if size != tiles.size() {
                tiles = Tiles::new(size);
                let px = size.px();
                wayland.state.want_size(px.0, px.1, scale, &qh);
                let _ = stdout.write_all(DELETE_ALL);
                let _ = stdout.flush();
                repaint_all = true;
                last_draw = Instant::now() - interval;
            }
        }
    };
    drop(raw);
    drop(wayland);
    drop(cage);
    kitty::sweep();
    Ok(match status.and_then(|s| s.code()) {
        Some(0) | None => ExitCode::SUCCESS,
        Some(code) => ExitCode::from(code as u8),
    })
}
