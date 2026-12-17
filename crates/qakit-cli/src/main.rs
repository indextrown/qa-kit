//! `qakit` 명령.
//!
//! 인자를 argparse와 같은 규칙으로 읽고, 옮긴 명령은 Rust로 돌려요. 아직 옮기지 않은 명령과 오류 · 도움말은
//! [`fallback`]이 파이썬 `bin/qakit`에 같은 인자로 넘겨요(D-2). 10단계에서 파이썬을 지우며 넘기기도 지워요.

mod args;
mod fallback;
mod spec;

use std::ffi::OsString;
use std::path::PathBuf;

use serde_json::{json, Value};

use args::{Parsed, Reject};
use qakit_core::base::{self, BuildMode, RunOptions, Workspace};
use qakit_core::{timing, yaml};

fn main() {
    let raw: Vec<OsString> = std::env::args_os().skip(1).collect();
    let Some(args) = raw
        .iter()
        .map(|a| a.to_str().map(String::from))
        .collect::<Option<Vec<String>>>()
    else {
        fallback::exec(&raw);
    };
    timing::enable_from_env();

    // 골든 비교(tests/golden)용: 인자 · 작업공간을 어떻게 읽었는지 JSON으로 내고 끝내요. 명령은 실행하지 않아요.
    let dump = std::env::var("QAKIT_GOLDEN_DUMP").unwrap_or_default();
    if dump == "workspace" {
        std::process::exit(dump_workspace(args.first().map(String::as_str)));
    }

    let tree = spec::qakit();
    match args::parse(&tree, &args) {
        Ok(Parsed::Version) => {
            print_version();
            exit(0);
        }
        Ok(Parsed::Namespace(namespace)) => {
            if dump == "parse" {
                println!("{}", Value::Object(namespace));
                exit(0);
            }
            // 2단계에는 옮긴 명령이 없어요. 명령을 옮길 때마다 여기서 Rust 함수로 보내요.
            fallback::exec(&raw);
        }
        Err(reject) => {
            if dump == "parse" {
                if std::env::var_os("QAKIT_GOLDEN_WHY").is_some() {
                    eprintln!("{reject:?}");
                }
                exit(2);
            }
            let _: Reject = reject;
            fallback::exec(&raw);
        }
    }
}

/// 끝내기 전에 `QAKIT_TIMING` 보고를 내요(파이썬 `atexit`과 같은 때).
fn exit(code: i32) -> ! {
    timing::report();
    std::process::exit(code);
}

/// `qakit --version` (`_VersionAction`): 버전과, 도구 폴더가 git 저장소면 브랜치를 붙여요.
fn print_version() {
    let kit = base::kit_dir();
    let version_file = kit.join("VERSION");
    let version = std::fs::read_to_string(&version_file)
        .map(|text| qakit_core::py::strip(&text).to_string())
        .unwrap_or_else(|_| "dev".to_string());
    let kit_text = kit.display().to_string();
    let branch = base::run(
        &["git", "-C", &kit_text, "rev-parse", "--abbrev-ref", "HEAD"],
        RunOptions::unchecked(),
    )
    .ok()
    .filter(|out| out.code == 0)
    .map(|out| qakit_core::py::strip(&out.stdout).to_string());
    match branch {
        Some(branch) if !branch.is_empty() && branch != "HEAD" => {
            base::info(&format!("qakit {version} ({branch})"))
        }
        _ => base::info(&format!("qakit {version}")),
    }
}

fn yaml_json(value: &yaml::Value) -> Value {
    match value {
        yaml::Value::Map(map) => Value::Object(
            map.0
                .iter()
                .map(|(k, v)| (k.clone(), yaml_json(v)))
                .collect(),
        ),
        yaml::Value::List(items) => Value::Array(items.iter().map(yaml_json).collect()),
        yaml::Value::Str(s) => json!(s),
        yaml::Value::Bool(b) => json!(b),
    }
}

fn path_json(path: &Option<PathBuf>) -> Value {
    path.as_ref()
        .map(|p| json!(p.display().to_string()))
        .unwrap_or(Value::Null)
}

/// `tests/golden/py_dump.py workspace`와 같은 필드를 내요.
fn dump_workspace(explicit: Option<&str>) -> i32 {
    let build = match std::env::var("QAKIT_DUMP_BUILD").as_deref() {
        Ok("release") => Some(BuildMode::Release),
        Ok("debug") => Some(BuildMode::Debug),
        _ => None,
    };
    let cwd = std::env::current_dir().unwrap_or_default();
    let ws: Workspace = match base::locate_workspace(explicit, &cwd, build) {
        Ok(ws) => ws,
        Err(fail) => {
            fail.report();
            return fail.exit_code();
        }
    };
    let opt_json = |v: &Option<yaml::Value>| v.as_ref().map(yaml_json).unwrap_or(Value::Null);
    let out = json!({
        "root": ws.root.display().to_string(),
        "config_path": ws.config_path.display().to_string(),
        "name": yaml_json(&ws.name),
        "project": path_json(&ws.project),
        "scheme": yaml_json(&ws.scheme),
        "configuration": yaml_json(&ws.configuration),
        "build_args": ws.build_args,
        "bundle_id": yaml_json(&ws.bundle_id),
        "simulator": ws.simulator,
        "platform": ws.platform,
        "module": ws.module,
        "variant": ws.variant,
        "package": ws.package,
        "emulator": ws.emulator,
        "orientation": ws.orientation,
        "keyboard": ws.keyboard,
        "language": opt_json(&ws.language),
        "locale": opt_json(&ws.locale),
        "permissions": ws.permissions.iter().map(yaml_json).collect::<Vec<_>>(),
        "secrets_path": path_json(&ws.secrets_path),
        "autoid": yaml_json(&ws.autoid),
        "precheck": opt_json(&ws.precheck),
        "swiftui": ws.swiftui,
        "sync_mode": yaml_json(&ws.sync_mode),
        "worktree_base": ws.worktree_base,
        "worktree_update": ws.worktree_update,
        "id_sources": ws.id_sources.iter().map(path_json).collect::<Vec<_>>(),
        "id_allow": ws.id_allow,
        "app_override": ws.app_override,
        "device": Value::Null,
        "slim": ws.slim,
        "slim_explicit": ws.slim_explicit,
        "stock_simulator": ws.stock_simulator,
        "build": ws.build.as_str(),
        "state_name": ws.state_name,
        "runner_dir": ws.runner_dir.display().to_string(),
        "build_dir": ws.build_dir.display().to_string(),
        "results_dir": ws.results_dir.display().to_string(),
        "cfg": yaml_json(&yaml::Value::Map(ws.cfg.clone())),
        "secrets": Value::Object(ws.secrets().into_iter().map(|(k, v)| (k, json!(v))).collect()),
    });
    println!("{out}");
    0
}
