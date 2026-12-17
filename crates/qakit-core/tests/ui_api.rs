//! 6단계 화면용 core API 골든 비교.
//!
//! 케이스(`tests/cases/ui_api.json`)마다 작업공간 사본을 만들고, 파이썬 `qakit ui`의 `/api/*` 응답(`tests/golden/ui_api/`)과
//! 같은 요청을 Rust 함수로 처리한 결과를 비교해요. 앱은 HTTP를 쓰지 않아서, 경로를 함수에 잇는 표([`adapter`])는 이 테스트에만 둬요.
//! `QAKIT_GOLDEN_RECORD=1`이면 파이썬(`tests/golden/py_ui.py`)으로 골든을 다시 써요.

#[path = "../../qakit-cli/tests/common/mod.rs"]
mod common;

#[path = "ui_api/adapter.rs"]
mod adapter;

use std::fs;
use std::path::{Path, PathBuf};

use common::{check_group, kit_dir, Sandbox, PYTHON};
use serde_json::{json, Value};

/// 케이스 글의 `{TMP}` · `{HOME}`을 이 케이스의 임시 폴더로 바꿔요.
fn fill(sandbox: &Sandbox, text: &str) -> String {
    text.replace("{TMP}", &sandbox.root.display().to_string())
        .replace("{HOME}", &sandbox.root.join("home").display().to_string())
}

fn fill_value(sandbox: &Sandbox, value: &Value) -> Value {
    serde_json::from_str(&fill(sandbox, &value.to_string())).unwrap()
}

/// `defaults`(맥 앱 최근 작업공간)는 진짜 사용자 설정을 읽어서, 늘 실패하는 가짜를 PATH 앞에 둬요.
fn fake_defaults(sandbox: &Sandbox) -> PathBuf {
    let bin = sandbox.root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let path = bin.join("defaults");
    fs::write(&path, "#!/bin/sh\nexit 1\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

fn record(sandbox: &Sandbox, case: &Value, bin: &Path) -> Vec<Value> {
    let requests = fill_value(sandbox, &case["requests"]);
    let req_file = sandbox.root.join("requests.json");
    fs::write(&req_file, requests.to_string()).unwrap();
    let mut command = sandbox.command(Path::new(PYTHON), case);
    let path = format!("{}:{}", bin.display(), env_path(sandbox, case));
    command
        .env("PATH", path)
        .arg(kit_dir().join("tests/golden/py_ui.py"))
        .arg(&sandbox.cwd)
        .arg(&req_file);
    let out = command.output().unwrap();
    assert!(
        out.status.success(),
        "py_ui.py 실패: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice::<Value>(&out.stdout)
        .unwrap()
        .as_array()
        .unwrap()
        .clone()
}

fn env_path(sandbox: &Sandbox, case: &Value) -> String {
    let command = sandbox.command(Path::new(PYTHON), case);
    command
        .get_envs()
        .find(|(k, _)| *k == "PATH")
        .and_then(|(_, v)| v)
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap()
}

/// Rust 쪽은 같은 프로세스에서 돌아서, 파이썬 서버가 받는 환경을 이 프로세스에 그대로 깔아요.
fn set_env(sandbox: &Sandbox, case: &Value, bin: &Path) {
    let command = sandbox.command(Path::new(PYTHON), case);
    let keep: Vec<(String, String)> = command
        .get_envs()
        .filter_map(|(k, v)| {
            Some((
                k.to_string_lossy().into_owned(),
                v?.to_string_lossy().into_owned(),
            ))
        })
        .collect();
    let old: Vec<String> = std::env::vars().map(|(k, _)| k).collect();
    // SAFETY: 이 테스트는 케이스를 한 스레드에서 차례로 돌려요.
    unsafe {
        for k in old {
            std::env::remove_var(k);
        }
        for (k, v) in keep {
            std::env::set_var(k, v);
        }
        std::env::set_var(
            "PATH",
            format!("{}:{}", bin.display(), env_path(sandbox, case)),
        );
    }
    std::env::set_current_dir(&sandbox.cwd).unwrap();
}

/// 실행마다 달라지는 값: 오늘 시각(작업공간 기억 · 시작 시각)을 바꿔요.
fn normalize(sandbox: &Sandbox, value: &Value) -> Value {
    let text = sandbox.normalize(&value.to_string());
    let (y, mo, d, ..) = qakit_core::base::local_now();
    let today = format!("{y:04}-{mo:02}-{d:02}");
    let re = regex::Regex::new(&format!(
        r"{today}(T\d\d:\d\d:\d\d|_\d\d-\d\d-\d\d| \d\d:\d\d)"
    ))
    .unwrap();
    let text = re.replace_all(&text, "<NOW>").into_owned();
    serde_json::from_str(&text).unwrap()
}

/// 테스트를 시작할 때의 환경. 케이스가 바꾼 환경(TMPDIR 등)을 다음 케이스 전에 되돌려요.
fn restore_env() {
    static ORIGINAL: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    let original = ORIGINAL.get_or_init(|| std::env::vars().collect());
    let now: Vec<String> = std::env::vars().map(|(k, _)| k).collect();
    // SAFETY: 케이스를 한 스레드에서 차례로 돌려요.
    unsafe {
        for k in now {
            std::env::remove_var(k);
        }
        for (k, v) in original {
            std::env::set_var(k, v);
        }
    }
}

fn run_case(case: &Value, record_mode: bool) -> Value {
    restore_env();
    let name = case["name"].as_str().unwrap();
    let sandbox = Sandbox::new("ui_api", name, case);
    // 케이스 파일 속 `{TMP}`를 채워요.
    if let Some(files) = case["files"].as_object() {
        for (rel, text) in files {
            let text = text.as_str().unwrap();
            if text.contains("{TMP}") || text.contains("{HOME}") {
                fs::write(sandbox.root.join(rel), fill(&sandbox, text)).unwrap();
            }
        }
    }
    let bin = fake_defaults(&sandbox);
    let responses = if record_mode {
        record(&sandbox, case, &bin)
    } else {
        set_env(&sandbox, case, &bin);
        let requests = fill_value(&sandbox, &case["requests"]);
        adapter::run(&sandbox.cwd, requests.as_array().unwrap())
    };
    let mut files = serde_json::Map::new();
    for rel in case["read"].as_array().into_iter().flatten() {
        let rel = rel.as_str().unwrap();
        let path = if rel.starts_with('{') {
            PathBuf::from(fill(&sandbox, rel))
        } else {
            sandbox.cwd.join(rel)
        };
        files.insert(
            rel.to_string(),
            fs::read_to_string(&path)
                .map(Value::String)
                .unwrap_or(Value::Null),
        );
    }
    let out = json!({"responses": responses, "files": files});
    let out = normalize(&sandbox, &out);
    std::env::set_current_dir(kit_dir()).unwrap();
    sandbox.cleanup();
    out
}

#[test]
fn ui_api_matches_python() {
    check_group("ui_api", run_case);
}
