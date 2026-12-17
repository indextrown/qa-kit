//! 빌드 · 설정 · 결과 · 실행 · 벤치 골든 비교 (4단계).
//!
//! `tests/cases/run.json`의 케이스를 가짜 `xcodebuild` · `xcrun`(simctl · xcresulttool) · `xcodegen` · `adb` · `gradlew`
//! (`tests/fake-bin/fake_tool` → `qakit-fake-tool`)가 먼저 오는 PATH에서 돌려 `tests/golden/run/<이름>.json`과 비교해요.
//! 가짜 `xcodebuild test-without-building`은 결과 폴더와 덤프 파일을 만들고, `test_serve`면 상주 실행기처럼 HTTP로 답해요.
//! 케이스마다 `QAKIT_HOME`을 임시 폴더로 둬서 시나리오 실행기 빌드 결과가 도구 폴더에 남지 않아요.
//!
//! 케이스 키 (golden_device와 같은 것 말고):
//! - `read`: 실행 뒤 내용을 결과에 넣을 파일 (임시 폴더 기준 경로)
//! - `remove`: 작업공간을 복사한 뒤 지울 경로
//! - `android_runner_built`: 안드로이드 실행기 APK가 이미 빌드 · 설치된 것처럼 해시 도장을 둬요
//!
//! `QAKIT_GOLDEN_RECORD=1`이면 지금 Rust 결과로 골든을 다시 써요(일부러 바꾼 출력만, 바뀐 골든은 diff로 확인).

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde_json::{json, Value};

use common::{args_of, check_group, kit_dir, Sandbox};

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

fn run_case(case: &Value, _record: bool) -> Value {
    let name = case["name"].as_str().unwrap();
    let kind = case["kind"].as_str().unwrap();
    let sandbox = Sandbox::new("run", name, case);
    prepare(&sandbox, case);
    let rust = PathBuf::from(env!("CARGO_BIN_EXE_qakit"));

    let mut command = sandbox.command(&rust, case);
    match kind {
        "cli" => {}
        "call" => {
            command.env("QAKIT_GOLDEN_DUMP", "call");
        }
        _ => panic!("모르는 케이스 종류: {kind}"),
    }
    command.args(args_of(case));
    command.env("QAKIT_HOME", sandbox.root.join("qhome"));
    let output = command.output().expect("실행 실패");
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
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
