//! D-24: 앱이 신호로 끝날 때 `track_group`으로 올린 자식의 손자까지 끝나는지 (`children::kill_all`).
//! `kill_all`은 이 프로세스가 올린 자식을 모두 끝내서, 다른 테스트와 섞이지 않게 파일 하나에 테스트 하나만 둬요.

use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use qakit_core::base::children;

fn alive(pid: i32) -> bool {
    // SAFETY: 신호 0은 살아 있는지만 봐요.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[test]
fn kill_all_ends_grandchildren() {
    let mut child = Command::new("/bin/sh")
        .args(["-c", "sleep 30 & echo $!; wait"])
        .stdout(Stdio::piped())
        .process_group(0)
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let grandchild: i32 = line.trim().parse().unwrap();
    assert!(alive(grandchild));
    let _tracked = children::track_group(child.id());
    children::kill_all();
    let _ = child.wait();
    let end = Instant::now() + Duration::from_secs(5);
    while alive(grandchild) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!alive(grandchild), "손자 sleep이 남았어요");
}
