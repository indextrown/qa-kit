//! 기기 · 슬림 · 도구 모듈 · 안드로이드 골든 비교 (3단계).
//!
//! `tests/cases/device.json`의 케이스를 가짜 `xcrun` · `simslim` · `adb` · `emulator` · `sdkmanager` · `avdmanager`
//! (`tests/fake-bin/fake_tool` → `qakit-fake-tool`)가 먼저 오는 PATH에서 돌려 `tests/golden/device/<이름>.json`과 비교해요.
//! - `cli`: 명령을 그대로 실행해 종료 코드 · stdout · stderr와 가짜 도구가 받은 명령을 봐요.
//! - `call`: 함수 하나(`select` · `boot` · `scenario_load` · `gen_ids` …)를 불러 같은 것을 봐요.
//!   `QAKIT_GOLDEN_DUMP=call`로 qakit 함수 하나를 불러요.
//!
//! `QAKIT_GOLDEN_RECORD=1`이면 지금 Rust 결과로 골든을 다시 써요(일부러 바꾼 출력만, 바뀐 골든은 diff로 확인).

mod common;

use std::path::PathBuf;

use serde_json::{json, Value};

use common::{args_of, check_group, Sandbox};

fn run_case(case: &Value, _record: bool) -> Value {
    let name = case["name"].as_str().unwrap();
    let kind = case["kind"].as_str().unwrap();
    let sandbox = Sandbox::new("device", name, case);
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
