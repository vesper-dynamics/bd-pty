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

## Verification

```bash
./scripts/check
```

Runs `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
real PTY integration tests (`tests/pty.rs`: shell I/O, CWD inheritance,
`TIOCSWINSZ`/`stty size` resize, `Ctrl+C` interrupting `sleep`), and `cargo doc`.
