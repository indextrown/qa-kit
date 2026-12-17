//! 빌드 · 설정 · 결과 · 실행 · 벤치 골든 비교 (4단계).
//!
//! `tests/cases/run.json`의 케이스를 가짜 `xcodebuild` · `xcrun`(simctl · xcresulttool) · `xcodegen` · `adb` · `gradlew`
//! (`tests/fake-bin/fake_tool.py`)가 먼저 오는 PATH에서 돌려 `tests/golden/run/<이름>.json`과 비교해요.
//! 가짜 `xcodebuild test-without-building`은 결과 폴더와 덤프 파일을 만들고, `test_serve`면 상주 실행기처럼 HTTP로 답해요.
//! 케이스마다 `QAKIT_HOME`을 임시 폴더로 둬서 시나리오 실행기 빌드 결과가 도구 폴더에 남지 않아요.
//!
//! 케이스 키 (golden_device와 같은 것 말고):
//! - `read`: 실행 뒤 내용을 결과에 넣을 파일 (임시 폴더 기준 경로)
//! - `remove`: 작업공간을 복사한 뒤 지울 경로
//! - `android_runner_built`: 안드로이드 실행기 APK가 이미 빌드 · 설치된 것처럼 해시 도장을 둬요
//! - `drop_python_row`: 파이썬 결과에서 `doctor --system`의 python 행을 빼고 기록해요(D-15, R11)
//!
//! `QAKIT_GOLDEN_RECORD=1`이면 파이썬으로 골든을 다시 써요(`scripts/record-golden.sh`).

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde_json::{json, Value};

use common::{args_of, check_group, kit_dir, Sandbox, PYTHON};

/// 시각 · 걸린 시간 · 포트처럼 실행마다 다른 값을 고정 글자로 바꿔요.
fn normalize_more(text: &str) -> String {
    let rules: [(&str, &str); 11] = [
        (r"\d{4}-\d{2}-\d{2}/\d{2}-\d{2}-\d{2}_", "<DAY>/<HMS>_"),
        (r"\.video-\d+-\d+\.mp4", ".video-<N>.mp4"),
        (r"\b[0-9a-f]{40}\b", "<TOKEN>"),
        (r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}", "<AT>"),
        (
            r"results/\d{4}-\d{2}-\d{2}/\d{2}-\d{2}-\d{2}_",
            "results/<DAY>/<HMS>_",
        ),
        (r"\d{8}-\d{6}", "<TS>"),
        (r"\d+(?:\.\d+)?초", "N초"),
        (r"포트 \d+", "포트 N"),
        (r#"time="[\d.]+""#, r#"time="N""#),
        (r#""seconds": [\d.]+"#, r#""seconds": N"#),
        (r#""port": \d+"#, r#""port": N"#),
    ];
    let mut out = text.to_string();
    for (pattern, to) in rules {
        out = Regex::new(pattern)
            .unwrap()
            .replace_all(&out, to)
            .into_owned();
    }
    out
}

/// `AndroidRunner/` 소스 해시 (파이썬 `android_runner_hash`와 같은 순서 · 같은 바이트).
fn android_runner_hash() -> String {
    let base = kit_dir().join("AndroidRunner");
    let mut files = Vec::new();
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            out.push(path.clone());
            if path.is_dir() && !path.is_symlink() {
                walk(&path, out);
            }
        }
    }
    walk(&base, &mut files);
    let parts = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect()
    };
    files.sort_by_key(|p| parts(p));
    let mut h = qakit_core::hash::Sha1::new();
    for f in files {
        let rel = f.strip_prefix(&base).unwrap();
        let skip = rel
            .components()
            .any(|c| c.as_os_str() == "build" || c.as_os_str() == ".gradle");
        if f.is_file() && !skip {
            h.update(rel.to_string_lossy().as_bytes());
            h.update(&fs::read(&f).unwrap());
        }
    }
    h.hexdigest()
}

fn prepare(sandbox: &Sandbox, case: &Value) {
    for rel in case["remove"].as_array().into_iter().flatten() {
        let path = sandbox.root.join(rel.as_str().unwrap());
        if path.is_dir() {
            fs::remove_dir_all(&path).unwrap();
        } else {
            let _ = fs::remove_file(&path);
        }
    }
    if case["android_runner_built"].as_bool() == Some(true) {
        let hash = android_runner_hash();
        let build = sandbox.root.join("qhome/.build/android-runner");
        fs::create_dir_all(&build).unwrap();
        fs::write(build.join("runner.apk"), "apk").unwrap();
        fs::write(build.join("runner-test.apk"), "apk").unwrap();
        fs::write(build.join("hash"), &hash).unwrap();
        let serve = sandbox.root.join("home/.qakit/serve");
        fs::create_dir_all(&serve).unwrap();
        fs::write(serve.join("emulator-5554.android-runner"), &hash).unwrap();
    }
}

/// D-15: Rust `doctor --system`은 python 행이 없어요. 파이썬 결과를 그 모양으로 바꿔 기록해요.
fn drop_python_row(stdout: &str) -> String {
    if let Ok(mut data) = serde_json::from_str::<Value>(stdout.trim()) {
        if let Some(checks) = data["checks"].as_array_mut() {
            checks.retain(|c| c["key"] != "python");
        }
        return format!("{}\n", python_json(&data));
    }
    stdout
        .split_inclusive('\n')
        .filter(|line| !line.contains("Python 3.9 이상"))
        .collect()
}

/// `json.dumps(ensure_ascii=False)` 모양(구분자 `, ` · `: `).
fn python_json(value: &Value) -> String {
    match value {
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(python_json).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(k, v)| format!("{}: {}", Value::String(k.clone()), python_json(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => other.to_string(),
    }
}

fn run_case(case: &Value, record: bool) -> Value {
    let name = case["name"].as_str().unwrap();
    let kind = case["kind"].as_str().unwrap();
    let sandbox = Sandbox::new("run", name, case);
    prepare(&sandbox, case);
    let kit = kit_dir();
    let rust = PathBuf::from(env!("CARGO_BIN_EXE_qakit"));

    let mut command = match (kind, record) {
        ("cli", true) => {
            let mut c = sandbox.command(Path::new(PYTHON), case);
            c.arg(kit.join("bin/qakit")).args(args_of(case));
            c
        }
        ("cli", false) => {
            let mut c = sandbox.command(&rust, case);
            // 이 묶음의 명령은 모두 Rust로 옮겼어요. 파이썬으로 넘어가면 99로 끝나 골든과 달라져요.
            c.env("QAKIT_FALLBACK_FORBID", "1").args(args_of(case));
            c
        }
        ("call", true) => {
            let mut c = sandbox.command(Path::new(PYTHON), case);
            c.arg(kit.join("tests/golden/py_dump.py"))
                .arg("call")
                .args(args_of(case));
            c
        }
        ("call", false) => {
            let mut c = sandbox.command(&rust, case);
            c.env("QAKIT_GOLDEN_DUMP", "call").args(args_of(case));
            c
        }
        _ => panic!("모르는 케이스 종류: {kind}"),
    };
    command.env("QAKIT_HOME", sandbox.root.join("qhome"));
    let output = command.output().expect("실행 실패");
    let code = output.status.code().unwrap_or(-1);
    let mut stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if record && case["drop_python_row"].as_bool() == Some(true) {
        stdout = drop_python_row(&stdout);
    }
    let stdout = normalize_more(&sandbox.normalize(&stdout));
    let stderr = normalize_more(&sandbox.normalize(&String::from_utf8_lossy(&output.stderr)));
    let calls: Value =
        serde_json::from_str(&normalize_more(&sandbox.calls(case).to_string())).unwrap();
    let mut files = serde_json::Map::new();
    for rel in case["read"].as_array().into_iter().flatten() {
        let rel = rel.as_str().unwrap();
        let text = fs::read_to_string(sandbox.root.join(rel))
            .map(|t| normalize_more(&sandbox.normalize(&t)))
            .unwrap_or_else(|_| "<없음>".into());
        files.insert(rel.to_string(), Value::String(text));
    }
    sandbox.cleanup();
    let mut result = json!({ "code": code, "stdout": stdout, "stderr": stderr, "calls": calls });
    if !files.is_empty() {
        result["files"] = Value::Object(files);
    }
    result
}

#[test]
fn golden_run() {
    check_group("run", run_case);
}
