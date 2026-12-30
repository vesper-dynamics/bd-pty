# bd-pty Architecture & Handoff

## Ownership Boundary

- `src/unix_pty.rs`: narrow audited `unsafe` module for `posix_openpt`,
  `grantpt`, `unlockpt`, `ptsname`, `setsid`, `TIOCSCTTY`, `TIOCSWINSZ`,
  `tcgetpgrp`, and `killpg`.
- `src/shell.rs`: `ShellProfile` resolution without modifying user shell configs.
- `src/lib.rs` (`#![deny(unsafe_code)]`): safe `PtySession`, `PtyWriter`,
  `PtyReader`, `PtySize`, `SessionConfig`, `ExitStatus`.

## Teardown Guarantee

`PtySession::terminate()` and `Drop` signal only the session's own child
process group (`-pid`), never unrelated processes, and reap the child cleanly.
