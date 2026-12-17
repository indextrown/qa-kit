//! 기기 · 슬림 · 도구 모듈 · 안드로이드 골든 비교 (3단계).
//!
//! `tests/cases/device.json`의 케이스를 가짜 `xcrun` · `simslim` · `adb` · `emulator` · `sdkmanager` · `avdmanager`
//! (`tests/fake-bin/fake_tool.py`)가 먼저 오는 PATH에서 돌려 `tests/golden/device/<이름>.json`과 비교해요.
//! - `cli`: 명령을 그대로 실행해 종료 코드 · stdout · stderr와 가짜 도구가 받은 명령을 봐요.
//! - `call`: 함수 하나(`select` · `boot` · `scenario_load` · `gen_ids` …)를 불러 같은 것을 봐요.
//!   파이썬은 `tests/golden/py_dump.py call`, Rust는 `QAKIT_GOLDEN_DUMP=call`이에요.
//!
//! `QAKIT_GOLDEN_RECORD=1`이면 파이썬으로 골든을 다시 써요(`scripts/record-golden.sh`).

mod common;

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use common::{args_of, check_group, kit_dir, Sandbox, PYTHON};

fn run_case(case: &Value, record: bool) -> Value {
    let name = case["name"].as_str().unwrap();
    let kind = case["kind"].as_str().unwrap();
    let sandbox = Sandbox::new("device", name, case);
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
    let output = command.output().expect("실행 실패");
    let code = output.status.code().unwrap_or(-1);
    let stdout = sandbox.normalize(&String::from_utf8_lossy(&output.stdout));
    let stderr = sandbox.normalize(&String::from_utf8_lossy(&output.stderr));
    let calls = sandbox.calls(case);
    sandbox.cleanup();
    json!({ "code": code, "stdout": stdout, "stderr": stderr, "calls": calls })
}

#[test]
fn golden_device() {
    check_group("device", run_case);
}
