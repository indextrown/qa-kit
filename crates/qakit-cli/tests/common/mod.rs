//! 골든 비교 공통 장치 (2단계 golden_base, 3단계 golden_device).
//!
//! 케이스마다 임시 폴더(작업공간 사본 · 홈 · TMPDIR · 가짜 도구 상태)를 만들고 qakit을 돌려 결과 JSON을
//! `tests/golden/<묶음>/<이름>.json`과 비교해요. 골든은 처음에 파이썬 qakit으로 기록했고(D-3), 10단계에서 파이썬을
//! 지운 뒤로는 `QAKIT_GOLDEN_RECORD=1`이면 지금 Rust 결과로 다시 써요(일부러 바꾼 출력만).

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

pub fn kit_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

pub fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// 케이스 하나를 돌릴 임시 폴더. 작업공간 사본은 `<임시>/work/<예시 이름>`에 둬요.
pub struct Sandbox {
    pub root: PathBuf,
    pub cwd: PathBuf,
    /// 가짜 도구(`tests/fake-bin/fake_tool` → `qakit-fake-tool`)가 상태와 부른 명령을 남기는 곳
    pub fake: PathBuf,
}

impl Sandbox {
    pub fn new(group: &str, name: &str, case: &Value) -> Self {
        // 프로세스 번호는 자리수를 고정해요. 경로 길이가 바뀌면 글자 수로 자른 출력(MCP 기록 요약 300자)이 달라져요.
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "qakit-golden-{:010}-{group}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        for sub in ["work", "home", "tmp", "fake"] {
            fs::create_dir_all(root.join(sub)).unwrap();
        }
        let mut cwd = root.join("work");
        if let Some(ws) = case["ws"].as_str() {
            let target = root.join("work").join(ws);
            copy_dir(&kit_dir().join("tests/cases/workspaces").join(ws), &target);
            cwd = target;
        }
        if let Some(sub) = case["cwd"].as_str() {
            cwd = cwd.join(sub);
            fs::create_dir_all(&cwd).unwrap();
        }
        // 케이스가 적은 파일: 임시 폴더 기준 경로 → 내용
        if let Some(files) = case["files"].as_object() {
            for (rel, text) in files {
                let path = root.join(rel);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, text.as_str().unwrap()).unwrap();
            }
        }
        let fake = root.join("fake");
        if !case["fake"].is_null() {
            fs::write(
                fake.join("state.json"),
                serde_json::to_string_pretty(&case["fake"]).unwrap(),
            )
            .unwrap();
        }
        let sandbox = Sandbox { root, cwd, fake };
        if case["android"].as_bool() == Some(true) {
            sandbox.make_android_sdk();
        }
        sandbox
    }

    /// 가짜 Android SDK(`<임시>/sdk`)와 JDK(`<임시>/jdk`). 도구는 모두 가짜 도구로 이어요.
    fn make_android_sdk(&self) {
        let tool = kit_dir().join("tests/fake-bin/fake_tool");
        for rel in [
            "sdk/platform-tools/adb",
            "sdk/emulator/emulator",
            "sdk/cmdline-tools/latest/bin/sdkmanager",
            "sdk/cmdline-tools/latest/bin/avdmanager",
        ] {
            let path = self.root.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(&tool, &path).unwrap();
        }
        fs::create_dir_all(self.root.join("jdk/bin")).unwrap();
        fs::write(self.root.join("jdk/bin/java"), "").unwrap();
    }

    pub fn command(&self, program: &Path, case: &Value) -> Command {
        let kit = kit_dir();
        let mut path = vec![
            kit.join("tests/fake-bin/device").display().to_string(),
            kit.join("tests/fake-bin").display().to_string(),
        ];
        if case["slim"].as_bool() == Some(true) {
            path.push(kit.join("tests/fake-bin/slim").display().to_string());
        }
        path.push("/usr/bin".into());
        path.push("/bin".into());
        let mut command = Command::new(program);
        command
            .current_dir(&self.cwd)
            .env_clear()
            .env("PATH", path.join(":"))
            .env("HOME", self.root.join("home"))
            .env("TMPDIR", self.root.join("tmp"))
            .env("QAKIT_FAKE_DIR", &self.fake)
            .env("LANG", "en_US.UTF-8");
        // `tests/fake-bin/fake_tool`(sh)이 부를 Rust 가짜 도구
        command.env("QAKIT_FAKE_TOOL", env!("CARGO_BIN_EXE_qakit-fake-tool"));
        if case["android"].as_bool() == Some(true) {
            command
                .env("ANDROID_HOME", self.root.join("sdk"))
                .env("JAVA_HOME", self.root.join("jdk"));
        }
        if let Some(env) = case["env"].as_object() {
            for (key, value) in env {
                command.env(key, value.as_str().unwrap());
            }
        }
        command
    }

    /// 임시 경로 · 도구 폴더 · 버전 · 걸린 시간처럼 실행마다 다른 값을 고정 글자로 바꿔요.
    pub fn normalize(&self, text: &str) -> String {
        let kit = kit_dir();
        let version = fs::read_to_string(kit.join("VERSION"))
            .unwrap()
            .trim()
            .to_string();
        let mut out = text.replace(&self.root.display().to_string(), "<TMP>");
        out = out.replace(&kit.display().to_string(), "<KIT>");
        out = out.replace(&format!("qakit {version}"), "qakit <VERSION>");
        // mkstemp · mkdtemp가 만든 임시 파일 이름(`<TMP>/tmp/tmpab12cd.json`)은 실행마다 달라요.
        let marker = "<TMP>/tmp/";
        let mut fixed = String::new();
        let mut rest = out.as_str();
        while let Some(at) = rest.find(marker) {
            fixed.push_str(&rest[..at + marker.len()]);
            rest = &rest[at + marker.len()..];
            let end = rest
                .find(|c: char| c.is_whitespace() || c == '"' || c == '\'' || c == '/')
                .unwrap_or(rest.len());
            fixed.push_str("<FILE>");
            rest = &rest[end..];
        }
        fixed.push_str(rest);
        out = fixed;
        let mut lines = Vec::new();
        for line in out.split('\n') {
            if let Some(start) = line.find("(전체 ") {
                lines.push(format!("{}(전체 N초)", &line[..start]));
            } else {
                lines.push(line.to_string());
            }
        }
        lines.join("\n")
    }

    /// 가짜 도구가 받은 명령 목록(부른 순서). 동시에 부르는 명령(doctor)은 케이스의 `sort_calls`로 정렬해요.
    pub fn calls(&self, case: &Value) -> Value {
        let Ok(text) = fs::read_to_string(self.fake.join("calls.log")) else {
            return json!([]);
        };
        let mut calls: Vec<Value> = text
            .lines()
            .map(|line| serde_json::from_str::<Value>(&self.normalize(line)).unwrap_or(json!(line)))
            .collect();
        if case["sort_calls"].as_bool() == Some(true) {
            calls.sort_by_key(|c| c.to_string());
        }
        Value::Array(calls)
    }

    pub fn cleanup(&self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn args_of(case: &Value) -> Vec<String> {
    case["args"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|a| a.as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// `tests/cases/<묶음>.json`의 케이스를 모두 돌려 골든과 비교해요. `run_case`는 케이스 → 결과 JSON이에요.
pub fn check_group(group: &str, run_case: impl Fn(&Value, bool) -> Value) {
    let kit = kit_dir();
    let record = std::env::var_os("QAKIT_GOLDEN_RECORD").is_some();
    let only = std::env::var("QAKIT_GOLDEN_ONLY").ok();
    let cases: Value = serde_json::from_str(
        &fs::read_to_string(kit.join(format!("tests/cases/{group}.json"))).unwrap(),
    )
    .unwrap();
    let golden_dir = kit.join(format!("tests/golden/{group}"));
    fs::create_dir_all(&golden_dir).unwrap();

    let mut failures = Vec::new();
    let mut count = 0;
    for case in cases["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        if only.as_deref().is_some_and(|o| !name.contains(o)) {
            continue;
        }
        let path = golden_dir.join(format!("{name}.json"));
        let actual = run_case(case, record);
        count += 1;
        if record {
            fs::write(&path, serde_json::to_string_pretty(&actual).unwrap() + "\n").unwrap();
            continue;
        }
        let expected: Value = match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).unwrap(),
            Err(_) => {
                failures.push(format!("{name}: 골든 없음 (scripts/record-golden.sh)"));
                continue;
            }
        };
        // parse 실패 케이스는 종료 코드만 봐요. 오류 문구는 cli 케이스가 봐요.
        let same = if case["kind"] == "parse" && expected["code"] != 0 {
            expected["code"] == actual["code"]
        } else {
            expected == actual
        };
        if !same {
            failures.push(format!(
                "{name}:\n  기대 {}\n  실제 {}",
                serde_json::to_string(&expected).unwrap(),
                serde_json::to_string(&actual).unwrap()
            ));
        }
    }
    if record {
        eprintln!("골든 {count}개를 다시 썼어요: {}", golden_dir.display());
        return;
    }
    assert!(
        failures.is_empty(),
        "골든과 다른 케이스 {}/{count}개:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
