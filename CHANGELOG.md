# Changes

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
