//! Ctrl-C · 종료 신호 때 `base::run`이 띄운 자식이 남지 않는지 봐요 (R10, D-5).
//!
//! 이 테스트 바이너리를 자식 모드로 다시 띄워 `sleep 30`을 돌리게 한 뒤 신호를 보내요.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use qakit_core::base::{self, RunOptions};

const CHILD_ENV: &str = "QAKIT_SIGNAL_CHILD";

/// 자식 모드에서만 돌아요: `sleep 30`을 띄우고 끝나기를 기다려요.
#[test]
#[ignore]
fn child_runner() {
    if std::env::var_os(CHILD_ENV).is_some() {
        let _ = base::run(&["/bin/sleep", "30"], RunOptions::unchecked());
    }
}

fn sleep_child_of(pid: u32) -> Option<u32> {
    let out = Command::new("/usr/bin/pgrep")
        .args(["-P", &pid.to_string(), "sleep"])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()?
        .trim()
        .parse()
        .ok()
}

fn alive(pid: u32) -> bool {
    // SAFETY: 신호 0은 있는지만 봐요.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let started = Instant::now();
    while started.elapsed() < limit {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}

fn check_signal(signal: i32) {
    let mut runner = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "child_runner",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_ENV, "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut sleep_pid = None;
    assert!(wait_until(Duration::from_secs(10), || {
        sleep_pid = sleep_child_of(runner.id());
        sleep_pid.is_some()
    }));
    let sleep_pid = sleep_pid.unwrap();
    // SAFETY: 방금 띄운 자식에게만 보내요.
    unsafe {
        libc::kill(runner.id() as i32, signal);
    }
    let status = runner.wait().unwrap();
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(
        status.signal(),
        Some(signal),
        "같은 신호로 끝나야 해요: {status:?}"
    );
    assert!(
        wait_until(Duration::from_secs(3), || !alive(sleep_pid)),
        "sleep {sleep_pid}이 남았어요"
    );
}

#[test]
fn ctrl_c_kills_running_child() {
    check_signal(libc::SIGINT);
}

#[test]
fn sigterm_kills_running_child() {
    check_signal(libc::SIGTERM);
}
