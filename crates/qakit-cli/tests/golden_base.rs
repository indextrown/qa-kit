//! 기반 골든 비교 (2단계, D-3).
//!
//! `tests/cases/base.json`의 케이스를 같은 조건(임시 HOME, 가짜 git이 먼저 오는 PATH, 같은 작업공간 사본)에서 돌려
//! `tests/golden/base/<이름>.json`과 비교해요.
//! - `cli`: 명령을 그대로 실행해 종료 코드 · stdout · stderr를 봐요.
//! - `parse`: 인자를 어떻게 읽었는지(argparse Namespace와 같은 JSON)를 봐요. 명령은 실행하지 않아요.
//! - `workspace`: `qakit.yml`을 읽은 작업공간 필드를 봐요.
//!
//! `QAKIT_GOLDEN_RECORD=1`이면 Rust 대신 파이썬(`/usr/bin/python3`)을 돌려 골든을 다시 써요(`scripts/record-golden.sh`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

const PYTHON: &str = "/usr/bin/python3";

fn kit_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn copy_dir(from: &Path, to: &Path) {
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
struct Sandbox {
    root: PathBuf,
    cwd: PathBuf,
}

impl Sandbox {
    fn new(name: &str, case: &Value) -> Self {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("qakit-golden-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("work")).unwrap();
        fs::create_dir_all(root.join("home")).unwrap();
        fs::create_dir_all(root.join("tmp")).unwrap();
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
        Sandbox { root, cwd }
    }

    fn command(&self, program: &Path, case: &Value) -> Command {
        let kit = kit_dir();
        let mut command = Command::new(program);
        command
            .current_dir(&self.cwd)
            .env_clear()
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", kit.join("tests/fake-bin").display()),
            )
            .env("HOME", self.root.join("home"))
            .env("TMPDIR", self.root.join("tmp"))
            .env("LANG", "en_US.UTF-8")
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONDONTWRITEBYTECODE", "1");
        if let Some(env) = case["env"].as_object() {
            for (key, value) in env {
                command.env(key, value.as_str().unwrap());
            }
        }
        command
    }

    /// 임시 경로 · 도구 폴더 · 버전 · 걸린 시간처럼 실행마다 다른 값을 고정 글자로 바꿔요.
    fn normalize(&self, text: &str) -> String {
        let kit = kit_dir();
        let version = fs::read_to_string(kit.join("VERSION"))
            .unwrap()
            .trim()
            .to_string();
        let mut out = text.replace(&self.root.display().to_string(), "<TMP>");
        out = out.replace(&kit.display().to_string(), "<KIT>");
        out = out.replace(&format!("qakit {version}"), "qakit <VERSION>");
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

    fn cleanup(&self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn args_of(case: &Value) -> Vec<String> {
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

/// 케이스를 돌려 골든과 같은 모양의 JSON을 만들어요.
fn run_case(case: &Value, record: bool) -> Value {
    let name = case["name"].as_str().unwrap();
    let kind = case["kind"].as_str().unwrap();
    let sandbox = Sandbox::new(name, case);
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
            c.args(args_of(case));
            c
        }
        ("parse", true) => {
            let mut c = sandbox.command(Path::new(PYTHON), case);
            c.arg(kit.join("tests/golden/py_dump.py"))
                .arg("parse")
                .args(args_of(case));
            c
        }
        ("parse", false) => {
            let mut c = sandbox.command(&rust, case);
            c.env("QAKIT_GOLDEN_DUMP", "parse").args(args_of(case));
            c
        }
        ("workspace", _) => {
            let mut c = if record {
                let mut c = sandbox.command(Path::new(PYTHON), case);
                c.arg(kit.join("tests/golden/py_dump.py")).arg("workspace");
                c
            } else {
                let mut c = sandbox.command(&rust, case);
                c.env("QAKIT_GOLDEN_DUMP", "workspace");
                c
            };
            if let Some(build) = case["build"].as_str() {
                c.env("QAKIT_DUMP_BUILD", build);
            }
            if let Some(explicit) = case["explicit"].as_str() {
                c.arg(explicit);
            }
            c
        }
        _ => panic!("모르는 케이스 종류: {kind}"),
    };

    let output = command.output().expect("실행 실패");
    let code = output.status.code().unwrap_or(-1);
    let stdout = sandbox.normalize(&String::from_utf8_lossy(&output.stdout));
    let stderr = sandbox.normalize(&String::from_utf8_lossy(&output.stderr));
    sandbox.cleanup();

    match kind {
        "cli" => json!({ "code": code, "stdout": stdout, "stderr": stderr }),
        "parse" => {
            let parsed = if code == 0 {
                serde_json::from_str::<Value>(stdout.trim()).unwrap_or(Value::String(stdout))
            } else {
                Value::Null
            };
            json!({ "code": code, "parsed": parsed })
        }
        _ => {
            let workspace = if code == 0 {
                serde_json::from_str::<Value>(stdout.trim()).unwrap_or(Value::String(stdout))
            } else {
                Value::Null
            };
            json!({ "code": code, "workspace": workspace, "stderr": stderr })
        }
    }
}

#[test]
fn golden_base() {
    let kit = kit_dir();
    let record = std::env::var_os("QAKIT_GOLDEN_RECORD").is_some();
    let cases: Value =
        serde_json::from_str(&fs::read_to_string(kit.join("tests/cases/base.json")).unwrap())
            .unwrap();
    let golden_dir = kit.join("tests/golden/base");
    fs::create_dir_all(&golden_dir).unwrap();

    let mut failures = Vec::new();
    let mut count = 0;
    for case in cases["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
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
