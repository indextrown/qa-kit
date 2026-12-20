//! 6단계 `jobs`: 시나리오 실행 출력 채널 · 멈춤 · 초안 재생과 게시 · `qakit do` 출력 (가짜 qakit 바이너리).

use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use qakit_core::base::{self, Workspace};
use qakit_core::jobs::{JobEvent, Jobs, RunRequest};
use qakit_core::py::Json;

fn workspace() -> (PathBuf, Workspace) {
    let root = base::mkdtemp().unwrap().canonicalize().unwrap();
    std::fs::write(
        root.join("qakit.yml"),
        "name: demo\napp:\n  bundleId: com.example.demo\nsimulator: iPhone 17\nsecrets: ./secrets.txt\nsync: off\n",
    )
    .unwrap();
    std::fs::write(root.join("secrets.txt"), "PASSWORD=hunter2secret\n").unwrap();
    std::fs::create_dir_all(root.join("scenarios")).unwrap();
    let ws = Workspace::load(&root, None).unwrap();
    (root, ws)
}

/// 받은 인자를 `args.txt`에 남기고 `body`를 도는 가짜 qakit.
fn fake_qakit(root: &Path, body: &str) -> PathBuf {
    let p = root.join("fake-qakit");
    std::fs::write(
        &p,
        format!(
            "#!/bin/sh\necho \"$@\" >> \"{}/args.txt\"\n{body}\n",
            root.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

fn wait_end(rx: &Receiver<JobEvent>) -> (Vec<String>, i32) {
    let mut lines = Vec::new();
    loop {
        match rx
            .recv_timeout(Duration::from_secs(10))
            .expect("실행이 끝나지 않음")
        {
            JobEvent::RunLine(l) => lines.push(l),
            JobEvent::RunEnded(code) => return (lines, code),
            JobEvent::Ai => {}
        }
    }
}

fn req(scenarios: &[&str]) -> RunRequest {
    RunRequest::from_json(
        &Json::loads(&format!(
            r#"{{"scenarios": {scenarios:?}, "options": {{"stop": "first"}}}}"#
        ))
        .unwrap(),
    )
}

#[test]
fn run_streams_lines_and_masks_secrets() {
    let (root, ws) = workspace();
    let prog = fake_qakit(
        &root,
        "echo '시작'\necho '비번 hunter2secret' >&2\necho '끝'\nexit 0",
    );
    let jobs = Jobs::new(&ws, Some("UDID".into()), prog);
    let rx = jobs.subscribe();
    let args = jobs.start_run(&req(&["login", "bad name!"]), None).unwrap();
    assert_eq!(
        args.as_list().unwrap()[..3]
            .iter()
            .map(Json::py_str)
            .collect::<Vec<_>>(),
        ["qakit run", "login", "--serve"]
    );
    assert!(args
        .as_list()
        .unwrap()
        .iter()
        .any(|a| a.py_str() == "--fail-fast"));
    let (mut lines, code) = wait_end(&rx);
    assert_eq!(code, 0);
    lines.sort();
    assert_eq!(lines, ["끝", "비번 •••", "시작"]);
    let st = jobs.run_state(1);
    assert_eq!(st.get("running"), Some(&Json::Bool(false)));
    assert_eq!(st.get("total"), Some(&Json::int(3)));
    assert_eq!(st.get("lines").unwrap().as_list().unwrap().len(), 2);
    assert_eq!(st.get("code"), Some(&Json::int(0)));
    let called = std::fs::read_to_string(root.join("args.txt")).unwrap();
    assert!(
        called.starts_with(&format!(
            "-w {} run login --serve --fail-fast",
            root.display()
        )),
        "{called}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn stop_interrupts_and_guards_do() {
    let (root, ws) = workspace();
    let prog = fake_qakit(
        &root,
        "case \"$3\" in do) echo out; echo err >&2; exit 3;; esac\nexec sleep 30",
    );
    let jobs = Jobs::new(&ws, Some("UDID".into()), prog);
    let rx = jobs.subscribe();
    jobs.start_run(&req(&["login"]), None).unwrap();
    assert_eq!(
        jobs.start_run(&req(&["login"]), None),
        Err("이미 실행 중입니다 (멈춘 뒤 다시)".into())
    );
    assert_eq!(
        jobs.run_do(&["tap: x".into()], Duration::from_secs(5)),
        Err("시나리오 실행 중에는 조작할 수 없습니다".into())
    );
    assert!(jobs.busy(false).get("run").is_some_and(Json::truthy));
    assert!(jobs.stop_run());
    let (_, code) = wait_end(&rx);
    assert_eq!(code, -libc::SIGINT);
    assert!(!jobs.stop_run());
    let out = jobs
        .run_do(&["tap: x".into()], Duration::from_secs(5))
        .unwrap();
    assert_eq!(out.get("code"), Some(&Json::int(3)));
    assert_eq!(out.get_str("output"), Some("out\nerr\n"));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn draft_verify_then_publish() {
    let (root, ws) = workspace();
    let draft = qakit_core::ui_data::draft_path(&ws, "d1");
    std::fs::create_dir_all(draft.parent().unwrap()).unwrap();
    std::fs::write(&draft, "steps:\n  - launch\n").unwrap();
    let prog = fake_qakit(&root, "exit 0");
    let jobs = Jobs::new(&ws, Some("UDID".into()), prog);
    assert_eq!(
        jobs.publish_draft("d1", false),
        Err("먼저 이 초안을 재생해서 통과해야 저장할 수 있습니다".into())
    );
    let rx = jobs.subscribe();
    jobs.verify_draft("d1").unwrap();
    assert_eq!(wait_end(&rx).1, 0);
    assert_eq!(jobs.run_state(0).get_str("draft"), Some("d1"));
    std::fs::write(&draft, "steps:\n  - launch\n  - tap: x\n").unwrap();
    assert_eq!(
        jobs.publish_draft("d1", false),
        Err("재생한 뒤 초안이 바뀌었습니다 — 다시 재생하세요".into())
    );
    std::fs::write(&draft, "steps:\n  - launch\n").unwrap();
    std::fs::write(root.join("scenarios/d1.qa.yml"), "old\n").unwrap();
    assert!(jobs
        .publish_draft("d1", false)
        .unwrap_err()
        .starts_with("이미 있습니다: scenarios/d1.qa.yml"));
    let saved = jobs.publish_draft("d1", true).unwrap();
    assert_eq!(saved.get_str("saved"), Some("scenarios/d1.qa.yml"));
    assert_eq!(
        std::fs::read_to_string(root.join("scenarios/d1.qa.yml")).unwrap(),
        "steps:\n  - launch\n"
    );
    assert!(!draft.exists());
    let _ = std::fs::remove_dir_all(&root);
}
