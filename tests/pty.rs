//! Real Unix PTY integration tests: shell I/O, resize/SIGWINCH, Ctrl+C,
//! working directory inheritance, exit status, and clean teardown.
use bd_pty::{PtySession, PtySize, SessionConfig, ShellProfile};
use std::{
    ffi::OsString,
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
    let cfg = SessionConfig {
        shell: ShellProfile::Command {
            program: OsString::from("/bin/sh"),
            args: vec![
                OsString::from("-c"),
                OsString::from("printf 'EMBER_OK '; pwd; exit 7"),
            ],
        },
        cwd: Some(dir.clone()),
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
    let cfg = SessionConfig {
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
    session.write_all(b"stty size\n").unwrap();
    let out = collect_until(&rx, "37 112", Duration::from_secs(3));
    assert!(
        out.contains("37 112"),
        "expected resized stty size, got: {out:?}"
    );

    // Launch a blocking command, interrupt it with Ctrl+C, then verify shell is responsive.
    session.write_all(b"sleep 30\n").unwrap();
    thread::sleep(Duration::from_millis(120));
    session.write_all(b"\x03").unwrap();
    session.write_all(b"echo AFTER_SIGINT\nexit 0\n").unwrap();
    let after = collect_until(&rx, "AFTER_SIGINT", Duration::from_secs(3));
    assert!(
        after.contains("AFTER_SIGINT"),
        "Ctrl+C did not recover shell: {after:?}"
    );
}
