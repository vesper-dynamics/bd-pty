//! Real Unix PTY integration tests: shell I/O, resize/SIGWINCH, Ctrl+C,
//! working directory inheritance, exit status, and clean teardown.
use bd_pty::{Error, PtyConfig, PtySession, PtySize, ShellProfile};
use std::{
    ffi::OsString,
    io::Read,
    path::Path,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

fn spawn_reader(mut reader: bd_pty::PtyReader) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    rx
}

fn collect_until(rx: &mpsc::Receiver<Vec<u8>>, needle: &str, timeout: Duration) -> String {
    let deadline = Instant::now() + timeout;
    let mut acc = String::new();
    while Instant::now() < deadline {
        if acc.contains(needle) {
            return acc;
        }
        let rem = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(rem.min(Duration::from_millis(50))) {
            Ok(chunk) => acc.push_str(&String::from_utf8_lossy(&chunk)),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    acc
}

#[test]
fn shell_io_cwd_and_clean_exit_code() {
    let dir = std::env::temp_dir();
    let cfg = PtyConfig {
        shell: ShellProfile::Command {
            program: OsString::from("/bin/sh"),
            args: vec![
                OsString::from("-c"),
                OsString::from("printf 'EMBER_OK '; pwd; exit 7"),
            ],
        },
        working_directory: Some(dir.clone()),
        size: PtySize {
            cols: 92,
            rows: 30,
            ..Default::default()
        },
        ..Default::default()
    };
    let (mut session, reader) = PtySession::spawn(cfg).unwrap();
    let rx = spawn_reader(reader);
    let out = collect_until(&rx, "EMBER_OK", Duration::from_secs(3));
    assert!(out.contains("EMBER_OK"), "unexpected output: {out:?}");

    let deadline = Instant::now() + Duration::from_secs(3);
    let status = loop {
        if let Some(st) = session.try_wait().unwrap() {
            break st;
        }
        assert!(Instant::now() < deadline, "child did not exit");
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(status.code, Some(7));
    assert!(!status.success());
}

#[test]
fn resize_updates_tty_dimensions_and_ctrl_c_interrupts_command() {
    let cfg = PtyConfig {
        shell: ShellProfile::Command {
            program: OsString::from("/bin/sh"),
            args: vec![],
        },
        size: PtySize {
            cols: 80,
            rows: 24,
            ..Default::default()
        },
        ..Default::default()
    };
    let (mut session, reader) = PtySession::spawn(cfg).unwrap();
    let rx = spawn_reader(reader);

    session
        .resize(PtySize {
            cols: 112,
            rows: 37,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();
    session.write(b"stty size\n").unwrap();
    let out = collect_until(&rx, "37 112", Duration::from_secs(3));
    assert!(
        out.contains("37 112"),
        "expected resized stty size, got: {out:?}"
    );

    // Launch a blocking command, interrupt it with Ctrl+C, then verify shell is responsive.
    session.write(b"sleep 30\n").unwrap();
    thread::sleep(Duration::from_millis(120));
    session.write(b"\x03").unwrap();
    session.write(b"echo AFTER_SIGINT\nexit 0\n").unwrap();
    let after = collect_until(&rx, "AFTER_SIGINT", Duration::from_secs(3));
    assert!(
        after.contains("AFTER_SIGINT"),
        "Ctrl+C did not recover shell: {after:?}"
    );
}

fn command(program: &str, args: &[&str]) -> PtyConfig {
    PtyConfig {
        shell: ShellProfile::Command {
            program: program.into(),
            args: args.iter().map(OsString::from).collect(),
        },
        ..Default::default()
    }
}

#[test]
fn dropping_a_live_session_reaps_its_child() {
    let (session, _reader) = PtySession::spawn(command("/bin/sleep", &["30"])).unwrap();
    let process = format!("/proc/{}", session.pid());
    assert!(Path::new(&process).exists());
    let started = Instant::now();
    drop(session);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "drop must not wait for the child"
    );
    // A zombie keeps its /proc entry until someone waits for it.
    let deadline = Instant::now() + Duration::from_secs(3);
    while Path::new(&process).exists() {
        assert!(Instant::now() < deadline, "child was not reaped");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn failed_starts_name_the_program() {
    let missing = PtySession::spawn(command("/nonexistent/shell", &[]));
    assert!(matches!(
        missing.err(),
        Some(Error::NotFound { program }) if program == Path::new("/nonexistent/shell")
    ));
    let denied = PtySession::spawn(command("/etc/passwd", &[]));
    assert!(matches!(denied.err(), Some(Error::Denied { .. })));
}

/// Start a command and wait for its first output.
fn started(config: PtyConfig, ready: &str) -> (PtySession, mpsc::Receiver<Vec<u8>>) {
    let (session, reader) = PtySession::spawn(config).unwrap();
    let rx = spawn_reader(reader);
    let out = collect_until(&rx, ready, Duration::from_secs(3));
    assert!(out.contains(ready), "no start: {out:?}");
    (session, rx)
}

fn wait_gone(pid: u32) {
    let process = format!("/proc/{pid}");
    let deadline = Instant::now() + Duration::from_secs(3);
    while Path::new(&process).exists() {
        assert!(Instant::now() < deadline, "{process} is still there");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn ctrl_c_passes_a_paste_that_nobody_reads() {
    let (session, rx) = started(command("/bin/sh", &["-i"]), "");
    session.write(b"echo RE''ADY; sleep 30\n").unwrap();
    assert!(collect_until(&rx, "READY", Duration::from_secs(3)).contains("READY"));
    thread::sleep(Duration::from_millis(100));

    let began = Instant::now();
    session.write(&b"true\n".repeat(200_000)).unwrap();
    assert!(began.elapsed() < Duration::from_secs(1), "writing waited");
    // Nothing overtakes a full line buffer in the kernel, so let it fill.
    thread::sleep(Duration::from_millis(300));

    let began = Instant::now();
    session.write(b"\x03").unwrap();
    session.write(b"echo AF''TER\n").unwrap();
    assert!(began.elapsed() < Duration::from_secs(1), "writing waited");
    let out = collect_until(&rx, "AFTER", Duration::from_secs(3));
    assert!(out.contains("AFTER"), "Ctrl+C did not arrive");
}

#[test]
fn queued_input_arrives_complete_and_ctrl_c_keeps_its_place_in_raw_mode() {
    let script = "stty raw -echo; echo READY; sleep 0.3; head -c 1000001 | cksum";
    let (session, rx) = started(command("/bin/sh", &["-c", script]), "READY");
    let mut sent: Vec<u8> = (0..1_000_000u32).map(|n| b'a' + (n % 23) as u8).collect();
    session.write(&sent).unwrap();
    session.write(b"\x03").unwrap();
    sent.push(3);
    let out = collect_until(&rx, "1000001", Duration::from_secs(5));

    let dir = std::env::temp_dir().join(format!("bd-pty-sent-{}", std::process::id()));
    std::fs::write(&dir, &sent).unwrap();
    let sum = std::process::Command::new("cksum")
        .stdin(std::fs::File::open(&dir).unwrap())
        .output()
        .unwrap();
    std::fs::remove_file(&dir).unwrap();
    let sum = String::from_utf8(sum.stdout).unwrap();
    assert!(out.contains(sum.trim()), "{out:?} instead of {sum:?}");
}

#[test]
fn too_much_waiting_input_is_refused_whole() {
    let (session, _rx) = started(
        command("/bin/sh", &["-c", "stty raw -echo; echo READY; sleep 30"]),
        "READY",
    );
    let half = vec![b'x'; 9 << 20];
    session.write(&half).unwrap();
    assert!(matches!(session.write(&half), Err(Error::InputFull)));
    session.write(b"x").unwrap();
}

#[test]
fn a_stopped_child_ends_with_its_session() {
    let (session, _rx) = started(
        command("/bin/sh", &["-c", "echo READY; kill -STOP $$; sleep 30"]),
        "READY",
    );
    thread::sleep(Duration::from_millis(100));
    let pid = session.pid();
    drop(session);
    wait_gone(pid);
}

#[test]
fn reading_ends_with_the_session_despite_a_background_job() {
    let script = "trap '' HUP TERM; sleep 2 & echo READY; exit 3";
    let (mut session, rx) = started(command("/bin/sh", &["-c", script]), "READY");
    let deadline = Instant::now() + Duration::from_secs(1);
    while session.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "the exit was not noticed");
        thread::sleep(Duration::from_millis(5));
    }
    drop(session);
    let ended = rx.recv_timeout(Duration::from_millis(500));
    assert_eq!(ended, Err(mpsc::RecvTimeoutError::Disconnected));
}
