//! Reusable Unix PTY and child-process session library for Baby Dragon.
//!
//! Owns PTY allocation, child session/process-group lifecycle, terminal sizing
//! (`TIOCSWINSZ`), foreground-process inspection, exit status reporting, and
//! clean process-group teardown without any GUI dependency.
#![deny(unsafe_code)]

mod environment;
mod error;
mod input;
mod shell;
mod unix_pty;

pub use error::Error;
pub use input::PtyWriter;
use rustix::fd::OwnedFd;
pub use shell::ShellProfile;
use std::{
    ffi::OsString,
    io::{self, Read},
    os::unix::process::ExitStatusExt,
    path::PathBuf,
    process::{Child, Command},
    sync::Arc,
};

/// Terminal grid and pixel dimensions passed to `TIOCSWINSZ`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PtySize {
    /// Character columns (clamped to >= 1).
    pub cols: u16,
    /// Character rows (clamped to >= 1).
    pub rows: u16,
    /// Logical/pixel viewport width (optional; 0 when unknown).
    pub pixel_width: u16,
    /// Logical/pixel viewport height (optional; 0 when unknown).
    pub pixel_height: u16,
}

impl Default for PtySize {
    fn default() -> Self {
        Self {
            cols: 80,
            rows: 24,
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}

/// Configuration for spawning an isolated PTY session.
#[derive(Clone, Debug)]
pub struct PtyConfig {
    /// Shell profile or explicit literal command.
    pub shell: ShellProfile,
    /// Starting directory. The child inherits the caller's directory when this
    /// is unset or is not an existing directory.
    pub working_directory: Option<PathBuf>,
    /// Variables to set in the child, which otherwise inherits the caller's
    /// except for those that describe the caller's own terminal.
    pub env: Vec<(OsString, OsString)>,
    /// `TERM` advertised to the child (defaults to `xterm-256color`).
    pub term: String,
    /// Initial terminal dimensions.
    pub size: PtySize,
}

impl Default for PtyConfig {
    fn default() -> Self {
        Self {
            shell: ShellProfile::Default,
            working_directory: None,
            env: Vec::new(),
            term: "xterm-256color".into(),
            size: PtySize::default(),
        }
    }
}

/// Normalized child exit status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExitStatus {
    /// Exit code if the child exited normally.
    pub code: Option<i32>,
    /// Terminating signal number if killed by a signal.
    pub signal: Option<i32>,
}

impl ExitStatus {
    /// Whether the child exited cleanly with status 0.
    pub fn success(self) -> bool {
        self.code == Some(0) && self.signal.is_none()
    }
}

/// Blocking reader handle owned by a background I/O thread.
///
/// Reading returns `Ok(0)` once the child side of the PTY has closed, or the
/// [`PtySession`] was dropped. Something the child left behind cannot keep it open.
pub struct PtyReader {
    master: OwnedFd,
    closed: Arc<OwnedFd>,
}

impl Read for PtyReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        unix_pty::read_open(&self.master, &self.closed, buf)
    }
}

/// Live PTY session owning the controller fd and child process group.
///
/// Dropping it terminates the process group without blocking, and the child is
/// reaped in the background once it exits.
pub struct PtySession {
    master: OwnedFd,
    writer: PtyWriter,
    child: Child,
    pgid: i32,
    size: PtySize,
    exited: Option<ExitStatus>,
    command_label: String,
    /// Closing this ends the reader and the input thread.
    _open: OwnedFd,
}

impl PtySession {
    /// Allocate a PTY and spawn the configured shell or command in its own session.
    /// Returns the session handle alongside an independent [`PtyReader`] for a reader thread.
    pub fn spawn(config: PtyConfig) -> Result<(Self, PtyReader), Error> {
        let resolved = config.shell.resolve();
        let (master, slave) =
            unix_pty::open_pty_pair(config.size).map_err(Error::io("open a PTY"))?;

        // Duplicate every handle first, so nothing can fail once the child exists.
        let duplicate = || master.try_clone().map_err(Error::io("open a PTY"));
        let (closed, open) = unix_pty::close_signal().map_err(Error::io("open a PTY"))?;
        let closed = Arc::new(closed);
        let writer = PtyWriter::new(duplicate()?, Arc::clone(&closed));
        let reader = PtyReader {
            master: duplicate()?,
            closed,
        };

        let mut cmd = Command::new(&resolved.program);
        cmd.args(&resolved.args);
        if let Some(directory) = &config.working_directory
            && directory.is_dir()
        {
            cmd.current_dir(directory);
        }
        environment::forget_outer_terminal(&mut cmd);
        cmd.env("TERM", &config.term);
        cmd.env("COLORTERM", "truecolor");
        for (k, v) in &config.env {
            cmd.env(k, v);
        }

        let child = unix_pty::spawn_in_pty(cmd, slave).map_err(|source| {
            let program = resolved.program;
            match source.kind() {
                io::ErrorKind::NotFound => Error::NotFound { program },
                io::ErrorKind::PermissionDenied => Error::Denied { program },
                _ => Error::Io {
                    action: "start the command",
                    source,
                },
            }
        })?;
        let pgid = i32::try_from(child.id()).unwrap_or(0);

        let session = Self {
            master,
            writer,
            child,
            pgid,
            size: config.size,
            exited: None,
            command_label: resolved.label,
            _open: open,
        };
        Ok((session, reader))
    }

    /// Clone a thread-safe writer for sending input bytes to the PTY.
    pub fn writer(&self) -> PtyWriter {
        self.writer.clone()
    }

    /// Send input to the child. See [`PtyWriter::write`].
    ///
    /// # Errors
    /// See [`PtyWriter::write`].
    pub fn write(&self, bytes: &[u8]) -> Result<(), Error> {
        self.writer.write(bytes)
    }

    /// Resize the PTY and notify the foreground process group via `TIOCSWINSZ`.
    pub fn resize(&mut self, size: PtySize) -> Result<(), Error> {
        if size == self.size {
            return Ok(());
        }
        unix_pty::set_winsize(&self.master, size).map_err(Error::io("resize the PTY"))?;
        self.size = size;
        Ok(())
    }

    /// Current PTY dimensions.
    pub fn size(&self) -> PtySize {
        self.size
    }

    /// Human-readable label of the initial shell/command.
    pub fn command_label(&self) -> &str {
        &self.command_label
    }

    /// Child leader PID (also the session leader / initial PGID).
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Poll whether the child process has exited without blocking.
    pub fn try_wait(&mut self) -> Result<Option<ExitStatus>, Error> {
        if let Some(status) = self.exited {
            return Ok(Some(status));
        }
        if let Some(raw) = self
            .child
            .try_wait()
            .map_err(Error::io("read the exit status"))?
        {
            let status = ExitStatus {
                code: raw.code(),
                signal: raw.signal(),
            };
            self.exited = Some(status);
            return Ok(Some(status));
        }
        Ok(None)
    }

    /// Returns `true` if a foreground child process other than the idle shell leader
    /// is currently running in this PTY (useful for deliberate close confirmation).
    pub fn has_foreground_process(&mut self) -> bool {
        if self.try_wait().ok().flatten().is_some() {
            return false;
        }
        match unix_pty::foreground_pgrp(&self.master) {
            Some(fg) => fg > 1 && fg != self.pgid,
            None => false,
        }
    }

    /// Send a signal (`SIGHUP`, `SIGINT`, `SIGTERM`, etc.) only to this session's process group.
    /// Does nothing once the child's exit has been observed.
    pub fn signal_group(&self, sig: i32) {
        if self.exited.is_some() {
            return;
        }
        unix_pty::signal_process_group(self.pgid, sig);
    }

    /// Gracefully terminate this session's process group (`SIGHUP`, then `SIGTERM`),
    /// also if it is stopped.
    /// Never signals unrelated processes.
    pub fn terminate(&mut self) {
        if self.try_wait().ok().flatten().is_some() {
            return;
        }
        unix_pty::signal_process_group(self.pgid, libc::SIGHUP);
        unix_pty::signal_process_group(self.pgid, libc::SIGTERM);
        // A stopped process receives the others only once it continues.
        unix_pty::signal_process_group(self.pgid, libc::SIGCONT);
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        self.terminate();
        if self.exited.is_none() {
            unix_pty::reap_in_background(self.child.id());
        }
    }
}
