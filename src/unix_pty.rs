//! Narrow audited Unix PTY allocation, controlling-terminal setup, winsize,
//! foreground process-group inspection, and process-group signaling.
#![allow(unsafe_code)]

use crate::PtySize;
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fd::{AsRawFd, OwnedFd},
    fs::{Mode, OFlags, fcntl_getfl, fcntl_setfl, open},
    io::Errno,
    pipe::{PipeFlags, pipe_with},
    process::{Pid, WaitOptions, waitpid},
    pty::{OpenptFlags, grantpt, ioctl_tiocgptpeer, openpt, ptsname, unlockpt},
    termios::{
        LocalModes, QueueSelector, SpecialCodeIndex, Winsize, tcflush, tcgetattr, tcgetpgrp,
        tcsetwinsize,
    },
};
use std::{
    fs::File,
    io,
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

/// Allocate a paired PTY controller (`master`) and peer (`slave`) file descriptor
/// with `O_CLOEXEC` and apply the initial window size before spawning any child.
pub(crate) fn open_pty_pair(size: PtySize) -> io::Result<(OwnedFd, OwnedFd)> {
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)
        .map_err(io::Error::from)?;
    grantpt(&master).map_err(io::Error::from)?;
    unlockpt(&master).map_err(io::Error::from)?;
    let slave_name = ptsname(&master, Vec::new()).map_err(io::Error::from)?;
    let slave_path = PathBuf::from(
        slave_name
            .to_str()
            .map_err(|_| io::Error::other("Non-UTF-8 PTY peer path"))?,
    );
    let slave = open(
        &slave_path,
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    set_winsize(&master, size)?;
    // Shared by every duplicate. The child has a description of its own.
    fcntl_setfl(&master, fcntl_getfl(&master)? | OFlags::NONBLOCK)?;
    Ok((master, slave))
}

/// Apply terminal cell and pixel dimensions to the PTY controller.
pub(crate) fn set_winsize(master: &OwnedFd, size: PtySize) -> io::Result<()> {
    let ws = Winsize {
        ws_row: size.rows.max(1),
        ws_col: size.cols.max(1),
        ws_xpixel: size.pixel_width,
        ws_ypixel: size.pixel_height,
    };
    tcsetwinsize(master, ws).map_err(io::Error::from)
}

/// Query the foreground process group ID currently attached to the PTY.
pub(crate) fn foreground_pgrp(master: &OwnedFd) -> Option<i32> {
    tcgetpgrp(master).ok().map(|pid| pid.as_raw_nonzero().get())
}

/// Send a POSIX signal to the session's own process group only (negative PGID).
pub(crate) fn signal_process_group(pgid: i32, sig: i32) {
    if pgid <= 1 {
        return;
    }
    // SAFETY: `kill(-pgid, sig)` targets only the child session's own process group.
    unsafe {
        let _ = libc::kill(-pgid, sig);
    }
}

/// Collect the exit status of an abandoned child, whenever it exits.
pub(crate) fn reap_in_background(pid: u32) {
    let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return;
    };
    // Without a thread the child stays a zombie until this process exits.
    let _ = thread::Builder::new()
        .name("bd-pty-reaper".into())
        .spawn(
            move || {
                while matches!(waitpid(Some(pid), WaitOptions::empty()), Err(Errno::INTR)) {}
            },
        );
}

/// Spawn `cmd` wired to `slave` as its controlling terminal in a fresh session (`setsid`).
pub(crate) fn spawn_in_pty(mut cmd: Command, slave: OwnedFd) -> io::Result<Child> {
    let stdin_fd = slave.try_clone()?;
    let stdout_fd = slave.try_clone()?;
    let stderr_fd = slave.try_clone()?;
    let ctl_fd = slave.as_raw_fd();

    cmd.stdin(Stdio::from(File::from(stdin_fd)))
        .stdout(Stdio::from(File::from(stdout_fd)))
        .stderr(Stdio::from(File::from(stderr_fd)));

    // SAFETY: Runs in the forked child before `exec`. Calls only async-signal-safe
    // POSIX syscalls (`setsid`, `ioctl(TIOCSCTTY)`, `signal(SIGPIPE, SIG_DFL)`).
    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            if libc::ioctl(ctl_fd, libc::TIOCSCTTY as _, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            let _ = libc::signal(libc::SIGPIPE, libc::SIG_DFL);
            Ok(())
        });
    }

    let child = cmd.spawn()?;
    drop(slave);
    Ok(child)
}

/// A pair that reports the end of a session: the first becomes ready once the
/// second is closed. Neither reaches the child.
pub(crate) fn close_signal() -> io::Result<(OwnedFd, OwnedFd)> {
    Ok(pipe_with(PipeFlags::CLOEXEC)?)
}

/// Read output, waiting for it until the session or the child side is closed.
pub(crate) fn read_open(master: &OwnedFd, closed: &OwnedFd, buf: &mut [u8]) -> io::Result<usize> {
    loop {
        if !wait(master, PollFlags::IN, closed, None)? {
            return Ok(0);
        }
        match rustix::io::read(master, &mut *buf) {
            Err(Errno::AGAIN | Errno::INTR) => {}
            // Linux PTY masters return EIO when the last slave fd closes (clean EOF).
            Err(Errno::IO) => return Ok(0),
            result => return Ok(result?),
        }
    }
}

/// Write without waiting. Zero means that the terminal takes nothing now.
pub(crate) fn write_some(master: &OwnedFd, bytes: &[u8]) -> io::Result<usize> {
    match rustix::io::write(master, bytes) {
        Err(Errno::AGAIN | Errno::INTR) => Ok(0),
        result => Ok(result?),
    }
}

/// Wait until the terminal may take input or `limit` passed. False once the
/// session has ended.
pub(crate) fn wait_writable(master: &OwnedFd, closed: &OwnedFd, limit: Duration) -> bool {
    wait(master, PollFlags::OUT, closed, Some(limit)).unwrap_or(false)
}

fn wait(
    master: &OwnedFd,
    flags: PollFlags,
    closed: &OwnedFd,
    limit: Option<Duration>,
) -> io::Result<bool> {
    let limit = limit.map(|limit| Timespec {
        tv_sec: limit.as_secs().try_into().unwrap_or(i64::MAX),
        tv_nsec: limit.subsec_nanos().into(),
    });
    let mut fds = [
        PollFd::new(closed, PollFlags::IN),
        PollFd::new(master, flags),
    ];
    match poll(&mut fds, limit.as_ref()) {
        Err(Errno::INTR) => Ok(true),
        result => {
            result?;
            Ok(fds[0].revents().is_empty())
        }
    }
}

/// Whether the terminal turns this byte into a signal now, and if so whether the
/// kernel then discards unread input.
pub(crate) fn signal_key(master: &OwnedFd, byte: u8) -> Option<bool> {
    let modes = tcgetattr(master).ok()?;
    let keys = [
        SpecialCodeIndex::VINTR,
        SpecialCodeIndex::VQUIT,
        SpecialCodeIndex::VSUSP,
    ];
    // Zero marks a key that is turned off.
    let signals = modes.local_modes.contains(LocalModes::ISIG)
        && byte != 0
        && keys.iter().any(|key| modes.special_codes[*key] == byte);
    signals.then(|| !modes.local_modes.contains(LocalModes::NOFLSH))
}

/// Discard input the child has not read.
///
/// Only the child's side reaches the line buffer. While that is full, the kernel
/// does not even look at a Ctrl+C behind it.
pub(crate) fn discard_input(master: &OwnedFd) -> io::Result<()> {
    let flags = OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC;
    let child = ioctl_tiocgptpeer(master, flags)?;
    Ok(tcflush(&child, QueueSelector::IFlush)?)
}
