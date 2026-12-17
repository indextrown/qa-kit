//! `qakit ui` (7단계, R13 · Q6): 브라우저 서버 대신 QA Kit 앱 창으로 열어요.
//!
//! 파이썬 `qakit ui`는 HTTP 서버를 켜서 골든으로 비교할 수 없어요. 앱이 없을 때의 안내 · 종료 코드와
//! 앱에 넘기는 것(`open` 인자, 열기 요청 파일)을 봐요.

use std::path::{Path, PathBuf};
use std::process::Command;

fn sandbox(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("qakit-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("home")).unwrap();
    std::fs::create_dir_all(dir.join("ws")).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/cases/workspaces/minimal/qakit.yml"),
        dir.join("ws/qakit.yml"),
    )
    .unwrap();
    // release 빌드도 열 수 있게 release bundle ID를 적어요.
    let yml = std::fs::read_to_string(dir.join("ws/qakit.yml"))
        .unwrap()
        .replace(
            "  bundleId: com.example.demo\n",
            "  bundleId: com.example.demo\n  release:\n    bundleId: com.example.demo.release\n",
        );
    std::fs::write(dir.join("ws/qakit.yml"), yml).unwrap();
    dir
}

fn qakit(dir: &Path, app: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_qakit"))
        .args(args)
        .current_dir(dir.join("ws"))
        .env("HOME", dir.join("home"))
        .env("QAKIT_APP", app)
        .env("QAKIT_FALLBACK_FORBID", "1")
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", dir.join("bin").display()),
        )
        .output()
        .unwrap()
}

#[test]
fn without_app_prints_install_guide_and_exits_1() {
    let dir = sandbox("noapp");
    let out = qakit(&dir, &dir.join("없는 앱.app"), &["ui"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "stderr: {err}");
    assert!(err.contains("QA Kit 앱이 없습니다."), "{err}");
    assert!(
        err.contains("https://github.com/indextrown/qa-kit/releases/latest"),
        "{err}"
    );
    assert!(!dir.join("home/.qakit/app-open").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn opens_app_with_workspace_and_hands_over_global_options() {
    let dir = sandbox("open");
    let app = dir.join("QA Kit.app");
    std::fs::create_dir_all(app.join("Contents")).unwrap();
    // 가짜 open: 받은 인자를 한 줄씩 남겨요.
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    let open = dir.join("bin/open");
    std::fs::write(
        &open,
        format!(
            "#!/bin/sh\nfor a in \"$@\"; do echo \"$a\"; done > '{}'\n",
            dir.join("open-args.txt").display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();

    let out = qakit(&dir, &app, &["--build", "release", "ui", "--no-slim"]);
    let err = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "stderr: {err}");
    let root = dir.join("ws").canonicalize().unwrap();
    assert_eq!(
        stdout.trim(),
        format!("QA Kit 앱에서 엽니다: {}", root.display())
    );

    let args = std::fs::read_to_string(dir.join("open-args.txt")).unwrap();
    assert_eq!(
        args.lines().collect::<Vec<_>>(),
        vec![
            "-a",
            &app.display().to_string(),
            &root.display().to_string()
        ]
    );

    let reqs: Vec<_> = std::fs::read_dir(dir.join("home/.qakit/app-open"))
        .unwrap()
        .flatten()
        .collect();
    assert_eq!(reqs.len(), 1);
    let req: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(reqs[0].path()).unwrap()).unwrap();
    assert_eq!(req["root"], root.display().to_string());
    assert_eq!(req["build"], "release");
    assert_eq!(req["slim"], false);
    assert_eq!(req["device"], serde_json::Value::Null);

    // --port · --no-open은 받지만 쓰지 않는다고 알려요.
    let out = qakit(&dir, &app, &["ui", "--no-open"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("--port · --no-open은 쓰지 않습니다")
            || String::from_utf8_lossy(&out.stderr).contains("--port · --no-open은 쓰지 않습니다")
    );
    let _ = std::fs::remove_dir_all(&dir);
}
