//! The pane's tty, the program's pty and the signals between them.

use std::ffi::OsString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicI32, Ordering};

use crate::kitty::Cells;

pub fn size(fd: RawFd) -> (libc::winsize, Cells) {
    // SAFETY: a zeroed winsize is valid, and TIOCGWINSZ fills it.
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    // SAFETY: `ws` outlives the call.
    unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) };
    ws.ws_col = ws.ws_col.max(1);
    ws.ws_row = ws.ws_row.max(1);
    let (w, h) = if ws.ws_xpixel == 0 || ws.ws_ypixel == 0 {
        (9, 19)
    } else {
        (
            u32::from(ws.ws_xpixel / ws.ws_col).max(1),
            u32::from(ws.ws_ypixel / ws.ws_row).max(1),
        )
    };
    (
        ws,
        Cells {
            cols: ws.ws_col,
            rows: ws.ws_row,
            w,
            h,
        },
    )
}

/// The pane in raw mode until dropped.
pub struct Raw(libc::termios);

impl Raw {
    pub fn enter() -> io::Result<Raw> {
        // SAFETY: a zeroed termios is valid, and tcgetattr fills it.
        let mut saved: libc::termios = unsafe { std::mem::zeroed() };
        // SAFETY: `saved` outlives the calls.
        unsafe {
            if libc::tcgetattr(0, &mut saved) != 0 {
                return Err(io::Error::last_os_error());
            }
            let mut raw = saved;
            libc::cfmakeraw(&mut raw);
            libc::tcsetattr(0, libc::TCSANOW, &raw);
        }
        Ok(Raw(saved))
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        // SAFETY: the termios tcgetattr gave.
        unsafe { libc::tcsetattr(0, libc::TCSANOW, &self.0) };
    }
}

pub struct Pty {
    pub master: OwnedFd,
    pub child: Child,
}

pub fn spawn(command: &[OsString], ws: &libc::winsize) -> io::Result<Pty> {
    let (mut master, mut slave) = (0, 0);
    // SAFETY: the fds are written before use; the other arguments may be null.
    let (master, slave) = unsafe {
        if libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null(),
            ws,
        ) != 0
        {
            return Err(io::Error::last_os_error());
        }
        libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC);
        (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave))
    };
    let mut child = Command::new(&command[0]);
    child
        .args(&command[1..])
        // The SDKs never ask for surfaces inside zellij, which would swallow them. Only this
        // variable tells them: ZELLIJ_SESSION_NAME and ZELLIJ_PANE_ID stay.
        .env_remove("ZELLIJ")
        // omp also looks for the others, unless told to go ahead.
        .env("PI_TUI_NATIVE", "1")
        .env("TSPANE", "1")
        .stdin(slave.try_clone()?)
        .stdout(slave.try_clone()?)
        .stderr(slave);
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        child.pre_exec(|| {
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(Pty {
        master,
        child: child.spawn()?,
    })
}

pub fn set_size(fd: RawFd, ws: &libc::winsize) {
    // SAFETY: `ws` outlives the call.
    unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, ws) };
}

static WINCH: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_winch(_: libc::c_int) {
    // SAFETY: write is async-signal-safe.
    unsafe { libc::write(WINCH.load(Ordering::Relaxed), b"w".as_ptr().cast(), 1) };
}

/// A pipe that turns readable when the pane is resized.
pub fn winch() -> io::Result<OwnedFd> {
    let mut fds = [0; 2];
    // SAFETY: `fds` holds two fds; the handler only writes to the pipe.
    unsafe {
        if libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) != 0 {
            return Err(io::Error::last_os_error());
        }
        WINCH.store(fds[1], Ordering::Relaxed);
        libc::signal(
            libc::SIGWINCH,
            on_winch as extern "C" fn(libc::c_int) as libc::sighandler_t,
        );
        Ok(OwnedFd::from_raw_fd(fds[0]))
    }
}

pub fn write_all(fd: &impl AsRawFd, mut bytes: &[u8]) -> io::Result<()> {
    while !bytes.is_empty() {
        // SAFETY: `bytes` is readable for its length.
        let n = unsafe { libc::write(fd.as_raw_fd(), bytes.as_ptr().cast(), bytes.len()) };
        if n < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        bytes = &bytes[n as usize..];
    }
    Ok(())
}

/// Reads what is there; 0 at the end, a closed pty included.
pub fn read(fd: &impl AsRawFd, buf: &mut [u8]) -> usize {
    loop {
        // SAFETY: `buf` is writable for its length.
        let n = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        if n >= 0 {
            return n as usize;
        }
        if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return 0;
        }
    }
}

/// Waits for any of `fds` to be readable, at most `ms`; which are.
pub fn poll<const N: usize>(fds: [RawFd; N], ms: Option<f64>) -> [bool; N] {
    let mut polls = fds.map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    let timeout = ms.map_or(-1, |ms| ms.ceil().min(60_000.0) as i32);
    // SAFETY: `polls` holds N entries.
    let n = unsafe { libc::poll(polls.as_mut_ptr(), N as libc::nfds_t, timeout) };
    polls.map(|p| n > 0 && p.revents != 0)
}
