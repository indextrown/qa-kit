//! 기반 골든 비교 (2단계, D-3).
//!
//! `tests/cases/base.json`의 케이스를 같은 조건(임시 HOME, 가짜 git이 먼저 오는 PATH, 같은 작업공간 사본)에서 돌려
//! `tests/golden/base/<이름>.json`과 비교해요.
//! - `cli`: 명령을 그대로 실행해 종료 코드 · stdout · stderr를 봐요.
//! - `parse`: 인자를 어떻게 읽었는지(argparse Namespace와 같은 JSON)를 봐요. 명령은 실행하지 않아요.
//! - `workspace`: `qakit.yml`을 읽은 작업공간 필드를 봐요.
//!
//! `QAKIT_GOLDEN_RECORD=1`이면 지금 Rust 결과로 골든을 다시 써요(일부러 바꾼 출력만, 바뀐 골든은 diff로 확인).
//! 골든은 처음에 파이썬 qakit으로 기록했어요(D-3). 파이썬을 지운 10단계부터는 Rust가 기준이에요.

mod common;

use std::path::PathBuf;

use serde_json::{json, Value};

use common::{args_of, check_group, Sandbox};

/// 케이스를 돌려 골든과 같은 모양의 JSON을 만들어요.
fn run_case(case: &Value, _record: bool) -> Value {
    let name = case["name"].as_str().unwrap();
    let kind = case["kind"].as_str().unwrap();
    let sandbox = Sandbox::new("base", name, case);
    let rust = PathBuf::from(env!("CARGO_BIN_EXE_qakit"));

    let mut command = sandbox.command(&rust, case);
    match kind {
        "cli" => {
            command.args(args_of(case));
        }
        "parse" => {
            command
                .env("QAKIT_GOLDEN_DUMP", "parse")
                .args(args_of(case));
        }
        "workspace" => {
            command.env("QAKIT_GOLDEN_DUMP", "workspace");
            if let Some(build) = case["build"].as_str() {
                command.env("QAKIT_DUMP_BUILD", build);
            }
            if let Some(explicit) = case["explicit"].as_str() {
                command.arg(explicit);
            }
        }
        _ => panic!("모르는 케이스 종류: {kind}"),
    }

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
    check_group("base", run_case);
}
