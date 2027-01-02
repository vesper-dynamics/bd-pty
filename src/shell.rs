//! Shell profile resolution without modifying user configuration or forcing any shell.
use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
};

/// Selectable shell or explicit command to run inside a PTY session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ShellProfile {
    /// Launch the user's configured login shell (`$SHELL`, falling back to `/bin/sh`).
    #[default]
    Default,
    /// Launch `fish` from PATH or standard Unix locations.
    Fish,
    /// Launch `bash` from PATH or standard Unix locations.
    Bash,
    /// Launch `zsh` from PATH or standard Unix locations.
    Zsh,
    /// Launch Baby Dragon's optional `weft` shell from PATH or standard Unix locations.
    Weft,
    /// Launch an explicit literal program and argument vector (no implicit shell).
    Command {
        /// Executable path or name on `PATH`.
        program: OsString,
        /// Literal argument vector passed directly to `execvp`.
        args: Vec<OsString>,
    },
}

/// Resolved executable path and literal argv for a [`ShellProfile`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedCommand {
    /// Executable path or command name.
    pub(crate) program: PathBuf,
    /// Literal arguments passed to the child process.
    pub(crate) args: Vec<OsString>,
    /// Human-readable label for UI display.
    pub(crate) label: String,
}

impl ShellProfile {
    /// Human-readable name for settings and profile menus.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Default => "Default shell",
            Self::Fish => "Fish",
            Self::Bash => "Bash",
            Self::Zsh => "Zsh",
            Self::Weft => "Weft",
            Self::Command { .. } => "Custom command",
        }
    }

    /// Resolve this profile to a concrete executable and literal argument list.
    pub(crate) fn resolve(&self) -> ResolvedCommand {
        match self {
            Self::Default => {
                let shell = env::var_os("SHELL")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute() && p.is_file())
                    .unwrap_or_else(|| PathBuf::from("/bin/sh"));
                let label = shell
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "sh".into());
                ResolvedCommand {
                    program: shell,
                    args: Vec::new(),
                    label,
                }
            }
            Self::Fish => resolve_named("fish", &["/usr/bin/fish", "/bin/fish"]),
            Self::Bash => resolve_named("bash", &["/usr/bin/bash", "/bin/bash"]),
            Self::Zsh => resolve_named("zsh", &["/usr/bin/zsh", "/bin/zsh"]),
            Self::Weft => resolve_named("weft", &["/usr/bin/weft", "/usr/local/bin/weft"]),
            Self::Command { program, args } => {
                let path = PathBuf::from(program);
                let label = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| program.to_string_lossy().into_owned());
                ResolvedCommand {
                    program: path,
                    args: args.clone(),
                    label,
                }
            }
        }
    }
}

fn resolve_named(name: &str, fallbacks: &[&str]) -> ResolvedCommand {
    if let Some(found) = find_on_path(name) {
        return ResolvedCommand {
            program: found,
            args: Vec::new(),
            label: name.to_owned(),
        };
    }
    for candidate in fallbacks {
        let path = Path::new(candidate);
        if path.is_file() {
            return ResolvedCommand {
                program: path.to_path_buf(),
                args: Vec::new(),
                label: name.to_owned(),
            };
        }
    }
    ResolvedCommand {
        program: PathBuf::from(name),
        args: Vec::new(),
        label: name.to_owned(),
    }
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    let paths = env::var_os("PATH")?;
    for dir in env::split_paths(&paths) {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}
