# bd-pty

Reusable Unix PTY and child-process session library for Baby Dragon.

`bd-pty` has **no GUI dependency**. It owns PTY controller/worker allocation,
`setsid`/`TIOCSCTTY` session setup, `TIOCSWINSZ`/`SIGWINCH` terminal resizing,
foreground process-group inspection (`tcgetpgrp`), clean exit-status polling,
and deliberate process-group teardown.

## Shell Profiles

- `ShellProfile::Default` — spawns `$SHELL` (falling back to `/bin/sh`)
- `ShellProfile::Fish` / `Bash` / `Zsh` / `Weft` — explicit shell profiles
- `ShellProfile::Command { program, args }` — literal argv execution (no shell)

## Sessions

`PtySession::spawn(PtyConfig)` returns the session and a `PtyReader`, which
implements `std::io::Read` and blocks, so give it its own thread. It ends when
the child closes the terminal or the session is dropped. `try_wait` polls the
exit status.

`PtyWriter` handles are cloneable and their writes do not interleave. A write
never waits: what the program has not read yet is queued, up to 16 MiB. Beyond
that the whole write is refused with `Error::InputFull`. A lone Ctrl+C, Ctrl+Z
or Ctrl+\ discards unread input first, unless the program turned this off or
reads keys itself.

Variables that describe the terminal the host was started from are not passed on.

`PtyConfig::working_directory` is used only if it exists; otherwise the child
starts in the caller's directory.

Dropping a session sends `SIGHUP`, `SIGTERM` and `SIGCONT` to its own process group and
returns at once. A background thread reaps the child when it exits. A child that
ignores both signals keeps running.

`Error` distinguishes a missing program, a program that may not be executed and
any other system failure.

## Verification

```bash
./scripts/check
```

Runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
real PTY integration tests (`tests/pty.rs`: shell I/O, CWD inheritance,
`TIOCSWINSZ`/`stty size` resize, `Ctrl+C` interrupting `sleep` and passing a
large unread paste, errors, and reaping after drop), and `cargo doc`.
