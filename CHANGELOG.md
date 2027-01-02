# Changes

## 0.7.0 · Unreleased

Writing never waits for the program. There are no compatibility aliases.

| 0.6.0 | 0.7.0 |
| --- | --- |
| `PtyWriter::write_all`, `PtySession::write_all` | `write`, which queues and returns at once |
| `io::Result` from writes | `Result<_, Error>`, with `Error::InputFull` beyond 16 MiB |

Fixed:

- A large paste to a program that was not reading blocked the caller, and Ctrl+C could not reach the program. Ctrl+C, Ctrl+Z and Ctrl+\ now discard unread input first, as the terminal's own settings ask.
- A reader never ended while a background job held the terminal open. It now ends when its session is dropped.
- A stopped child was not ended with its session.
- Children inherited variables that describe the terminal the host was started from.

## 0.6.0 · Unreleased

Typed errors, standard traits and a child that is always reaped. There are no compatibility aliases.

| 0.5.0 | 0.6.0 |
| --- | --- |
| `SessionConfig` | `PtyConfig` |
| `SessionConfig::cwd` | `PtyConfig::working_directory` |
| `env: Vec<(String, String)>` | `env: Vec<(OsString, OsString)>` |
| `PtyReader::read` | `std::io::Read` for `PtyReader` |
| `io::Result` from `spawn`, `resize` and `try_wait` | `Result<_, Error>` |
| `ShellProfile::resolve`, `ResolvedCommand` | internal |

Fixed: dropping a live session left a zombie process until the host exited. A
failure while preparing handles could leak a started child. `signal_group` could
signal a reused process group after the child had exited.
