# Working on bd-pty

Own Unix PTYs and their child processes. No GUI dependency.

Follow the [shared rules](../baby-dragon/AGENTS.md). [HANDOFF.md](HANDOFF.md) says what is true now.

**Start in** [src/lib.rs](src/lib.rs) and [tests/pty.rs](tests/pty.rs).

**Rules here**

- All unsafe code stays in the audited `src/unix_pty.rs`.
- Teardown signals only the session's own child process group, then reaps it.
- Resolve shell profiles without modifying the user's shell configuration.
