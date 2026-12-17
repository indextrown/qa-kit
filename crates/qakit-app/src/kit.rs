//! 앱 안의 도구 폴더와 자식 명령 환경 (Swift `Kit.swift`).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// 도구 폴더: 저장소에서 켜면 저장소, 앱 번들이면 `Contents/Resources/kit` (D-16).
pub fn dir() -> &'static Path {
    qakit_core::base::kit_dir()
}

/// 자식으로 띄울 qakit (R9: 앱은 번들 안 `kit/bin/qakit`).
pub fn qakit() -> PathBuf {
    dir().join("bin").join("qakit")
}

pub fn has_qakit() -> bool {
    qakit().is_file()
}

pub fn version() -> String {
    qakit_core::build::kit_version()
}

/// 지금 켜진 앱 번들 (`…/QA Kit.app`). 저장소에서 `cargo run`으로 켜면 없어요.
pub fn app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    exe.ancestors()
        .find(|d| d.extension().is_some_and(|e| e == "app"))
        .map(Path::to_path_buf)
}

/// Finder · Dock에서 켜면 PATH가 `/usr/bin:/bin` 정도라 xcodegen · adb · claude · simslim을 못 찾아요(R33).
/// 사용자 로그인 셸의 PATH를 한 번 읽어 쓰고, Homebrew · `~/.local/bin`을 더해요. 셸이 5초 안에 답하지 않으면 지금 PATH를 써요.
/// 스레드가 생기기 전(main 맨 앞)에 불러요.
pub fn apply_login_env() {
    let home = qakit_core::base::home_dir();
    let mut path = login_shell_path()
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_else(|| "/usr/bin:/bin:/usr/sbin:/sbin".into());
    for extra in [
        "/opt/homebrew/bin".to_string(),
        "/usr/local/bin".to_string(),
        home.join(".local/bin").display().to_string(),
    ] {
        if !path.split(':').any(|p| p == extra) {
            path.push(':');
            path.push_str(&extra);
        }
    }
    // SAFETY: main 맨 앞, 다른 스레드가 생기기 전에 한 번만 불러요.
    unsafe {
        std::env::set_var("PATH", path);
        if std::env::var_os("LANG").is_none() {
            std::env::set_var("LANG", "en_US.UTF-8");
        }
        // 이식 중에는 옮기지 않은 명령이 파이썬으로 넘어가요(10단계에서 지워요).
        std::env::set_var("PYTHONIOENCODING", "utf-8");
        std::env::set_var("PYTHONUNBUFFERED", "1");
    }
}

fn login_shell_path() -> Option<String> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    const MARKER: &str = "__QAKIT_PATH__";
    let mut child = Command::new(shell)
        .args(["-ilc", &format!("printf '\\n{MARKER}%s\\n' \"$PATH\"")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    // 셸이 띄운 다른 프로그램이 출력을 붙잡고 있을 수도 있어 읽기도 시간 제한 안에서만 기다려요.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut stdout, &mut text);
        let _ = tx.send(text);
    });
    let started = Instant::now();
    let text = rx.recv_timeout(Duration::from_secs(5)).ok();
    if text.is_none() || started.elapsed() >= Duration::from_secs(5) {
        let _ = child.kill();
    }
    let _ = child.wait();
    let text = text?;
    let line = text.lines().rev().find(|l| l.starts_with(MARKER))?;
    let path = &line[MARKER.len()..];
    (!path.is_empty()).then(|| path.to_string())
}

/// qakit을 자식으로 돌려 stdout · stderr · 종료 코드를 받아요 (설정의 환경 점검 · 연결).
pub fn capture(args: &[&str]) -> (String, String, i32) {
    let out = Command::new(qakit())
        .args(args)
        .current_dir(qakit_core::base::home_dir())
        .stdin(Stdio::null())
        .output();
    match out {
        Ok(o) => (
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
            o.status.code().unwrap_or(-1),
        ),
        Err(e) => (String::new(), e.to_string(), -1),
    }
}
