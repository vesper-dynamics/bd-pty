//! Variables that describe the terminal this process was started from.
use std::{env, ffi::OsString, process::Command};

/// Sizes, sessions and identities of another terminal. A child would take them
/// for its own, and for example address the wrong multiplexer.
const NAMES: [&str; 14] = [
    "COLUMNS",
    "LINES",
    "STY",
    "TERMCAP",
    "TERM_PROGRAM",
    "TERM_PROGRAM_VERSION",
    "TERM_SESSION_ID",
    "TMUX",
    "TMUX_PANE",
    "VTE_VERSION",
    "WINDOW",
    "WINDOWID",
    "WT_SESSION",
    "XTERM_VERSION",
];
const PREFIXES: [&str; 6] = [
    "ALACRITTY_",
    "FOOT_",
    "GHOSTTY_",
    "KITTY_",
    "KONSOLE_",
    "WEZTERM_",
];

fn describes_terminal(name: &str) -> bool {
    NAMES.contains(&name) || PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

/// Keep everything else the child would inherit.
pub(crate) fn forget_outer_terminal(command: &mut Command) {
    let inherited = env::vars_os().map(|(name, _)| name);
    for name in inherited.filter(|name: &OsString| name.to_str().is_some_and(describes_terminal)) {
        command.env_remove(name);
    }
}

#[test]
fn only_terminal_variables_are_forgotten() {
    for name in ["TMUX", "LINES", "KITTY_WINDOW_ID", "GHOSTTY_RESOURCES_DIR"] {
        assert!(describes_terminal(name), "{name}");
    }
    for name in [
        "PATH",
        "WINDOW_MANAGER",
        "TMUX_TMPDIR",
        "WAYLAND_DISPLAY",
        "TERM",
    ] {
        assert!(!describes_terminal(name), "{name}");
    }
}
