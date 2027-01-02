//! Narrow audited Unix PTY allocation, controlling-terminal setup, winsize,
//! foreground process-group inspection, and process-group signaling.
#![allow(unsafe_code)]

use crate::PtySize;
use rustix::{
    fd::{AsFd, AsRawFd, OwnedFd},
    fs::{Mode, OFlags, open},
    process::{Pid, WaitOptions, waitpid},
    pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt},
    termios::{Winsize, tcgetpgrp, tcsetwinsize},
};
use std::{
    fs::File,
    io,
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread,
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
        .spawn(move || {
            while matches!(
                waitpid(Some(pid), WaitOptions::empty()),
                Err(rustix::io::Errno::INTR)
            ) {}
        });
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

/// Duplicate a PTY controller fd into an independent `File` handle for concurrent reader/writer threads.
pub(crate) fn clone_master_file(master: &OwnedFd) -> io::Result<File> {
    Ok(File::from(master.as_fd().try_clone_to_owned()?))
}
