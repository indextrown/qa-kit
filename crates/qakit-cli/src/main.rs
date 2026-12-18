//! `qakit` 명령.
//!
//! 인자는 파이썬 argparse를 그대로 옮긴 [`argparse`]가 [`spec`] 표대로 읽어요. 오류 문구 · 도움말 · 종료 코드가
//! 파이썬 qakit과 같아요(Q13, D-40).

mod argparse;
mod golden;
mod spec;

use std::path::PathBuf;

use serde_json::{json, Value};

use argparse::Stop;
use qakit_core::base::{self, BuildMode, RunOptions, Workspace};
use qakit_core::{timing, yaml};

fn main() {
    // 앱(gpui)의 백그라운드 스레드처럼 신호를 다 막아 둔 곳에서 띄워져도 Ctrl-C · 멈추기(SIGINT · SIGTERM)를 받게요.
    // 막힘은 exec 뒤에도 남아서, 풀지 않으면 우리가 띄우는 xcodebuild · simctl까지 물려받아요.
    qakit_core::base::children::unblock();
    // 파이썬은 UTF-8이 아닌 바이트를 surrogateescape로 받았어요. macOS 파일 이름은 늘 UTF-8이라 바꿔 읽어요.
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    // CI가 커밋한 bin/qakit이 지금 소스로 빌드됐는지 봐요(D-21, scripts/source-hash.sh).
    if std::env::var("QAKIT_SOURCE_HASH").as_deref() == Ok("print") {
        println!("{}", env!("QAKIT_SOURCE_HASH"));
        exit(0);
    }
    timing::enable_from_env();

    // 골든 비교(tests/golden)용: 인자 · 작업공간을 어떻게 읽었는지 JSON으로 내고 끝내요. 명령은 실행하지 않아요.
    let dump = std::env::var("QAKIT_GOLDEN_DUMP").unwrap_or_default();
    if dump == "workspace" {
        std::process::exit(dump_workspace(args.first().map(String::as_str)));
    }
    if dump == "call" {
        exit(golden::call(&args));
    }

    let tree = spec::qakit();
    match argparse::parse_args(&tree, &args, argparse::terminal_width()) {
        Ok(namespace) => {
            if dump == "parse" {
                println!("{}", Value::Object(namespace));
                exit(0);
            }
            set_overrides(&namespace);
            match run_command(&namespace) {
                Some(Ok(code)) => exit(code),
                Some(Err(fail)) => {
                    fail.report();
                    exit(fail.exit_code());
                }
                None => {
                    // 명령 표에는 있는데 실행 분기가 없어요(새 명령을 spec.rs에만 더한 경우).
                    base::Fail::new(format!(
                        "명령을 실행하지 못했습니다: {}",
                        ns_str(&namespace, "func").unwrap_or_default()
                    ))
                    .report();
                    exit(1);
                }
            }
        }
        Err(Stop::Version) => {
            print_version();
            exit(0);
        }
        Err(Stop::Help(text)) => {
            print!("{text}");
            exit(0);
        }
        Err(stop) => {
            if dump == "parse" && std::env::var_os("QAKIT_GOLDEN_WHY").is_some() {
                eprintln!("{stop:?}");
            }
            eprint!("{}", stop.stderr());
            exit(2);
        }
    }
}

type Namespace = serde_json::Map<String, Value>;

fn ns_str(ns: &Namespace, key: &str) -> Option<String> {
    ns.get(key).and_then(Value::as_str).map(String::from)
}

fn ns_bool(ns: &Namespace, key: &str) -> bool {
    ns.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// float 옵션 값. 무한대 · NaN은 글자로 들어 있어요([`argparse::convert`]).
fn ns_float(ns: &Namespace, key: &str) -> Option<f64> {
    ns.get(key).and_then(argparse::float_value)
}

fn ns_int(ns: &Namespace, key: &str) -> Option<i64> {
    ns.get(key).and_then(Value::as_i64)
}

/// 명령 앞뒤 어디에 써도 되는 전역 옵션 (파이썬 `main`의 `BUILD_MODE` · `DEVICE_ARG` · `SLIM_ARG` …).
fn set_overrides(ns: &Namespace) {
    base::set_overrides(base::Overrides {
        secrets: ns_str(ns, "secrets"),
        app: ns_str(ns, "app"),
        build: match ns_str(ns, "build").as_deref() {
            Some("release") => Some(BuildMode::Release),
            Some("debug") => Some(BuildMode::Debug),
            _ => None,
        },
        device: ns_str(ns, "device"),
        slim: ns.get("slim").and_then(Value::as_bool),
    });
}

/// 옮긴 명령이면 Rust로 돌려 종료 코드를, 아니면 `None`을 돌려줘요.
fn run_command(ns: &Namespace) -> Option<base::Result<i32>> {
    use qakit_core::android;
    let func = ns_str(ns, "func")?;
    let done = |r: base::Result<()>| Some(r.map(|_| 0));
    match func.as_str() {
        "cmd_android_setup" => done(android::cmd_android_setup(&android::SetupArgs {
            avd: ns_str(ns, "avd"),
            image: ns_str(ns, "image"),
            device_profile: ns_str(ns, "device_profile").unwrap_or_else(|| "pixel_7".into()),
        })),
        "cmd_android_doctor" => done(android::cmd_android_doctor(
            ns_int(ns, "timeout").or(Some(android::DOCTOR_TIMEOUT)),
        )),
        "cmd_android_boot" => done(android::cmd_android_boot(&android::BootArgs {
            avd: ns_str(ns, "avd"),
            headless: ns_bool(ns, "headless"),
            orientation: ns_str(ns, "orientation"),
        })),
        "cmd_android_rotate" => done(android::cmd_android_rotate(
            ns_str(ns, "avd").as_deref(),
            &ns_str(ns, "orientation").unwrap_or_default(),
        )),
        "cmd_android_screen" => done(android::cmd_android_screen(
            ns_str(ns, "avd").as_deref(),
            ns_bool(ns, "json"),
        )),
        "cmd_android_dump" => done(android::cmd_android_dump(&android::DumpArgs {
            avd: ns_str(ns, "avd"),
            package: ns_str(ns, "package"),
            settle: ns_float(ns, "settle").unwrap_or(0.0),
            out: ns_str(ns, "out"),
            print: ns_bool(ns, "print"),
            json: ns_bool(ns, "json"),
        })),
        "cmd_android_logs" => {
            // 뒤돌아보기 · 뒤 참조처럼 regex가 받지 못하는 파이썬 문법은 fancy-regex로 받아요(D-31, Q14).
            // 파이썬도 받지 못하는 패턴이면 파이썬은 re.error traceback(종료 코드 1)이었어요(D-32).
            let grep = match ns_str(ns, "grep").filter(|g| !g.is_empty()) {
                Some(pattern) => match qakit_core::py::re_any(&pattern, "i") {
                    Ok(re) => Some(re),
                    Err(e) => return Some(Err(base::Fail::new(format!("re.error: {e}")))),
                },
                None => None,
            };
            done(android::cmd_android_logs(&android::LogsArgs {
                workspace: ns_str(ns, "workspace"),
                avd: ns_str(ns, "avd"),
                package: ns_str(ns, "package"),
                since: ns_str(ns, "since"),
                lines: ns_int(ns, "lines").unwrap_or(300),
                follow: ns_bool(ns, "follow"),
                level: ns_str(ns, "level"),
                grep,
                crash: ns_bool(ns, "crash"),
                net: ns_bool(ns, "net"),
                json: ns_bool(ns, "json"),
            }))
        }
        "cmd_android_frames" => Some(Ok(android::cmd_android_frames(
            ns_int(ns, "port").unwrap_or(0),
        ))),
        _ => run_command_step4(ns, &func),
    }
}

fn ns_strs(ns: &Namespace, key: &str) -> Vec<String> {
    ns.get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

/// 4단계 명령: 설정 · 빌드 · 결과 · 실행 (`30_setup` · `40_results_sync` · `50_run_serve`).
fn run_command_step4(ns: &Namespace, func: &str) -> Option<base::Result<i32>> {
    use qakit_core::py::Json;
    use qakit_core::{build, results, run, setup};
    let done = |r: base::Result<()>| Some(r.map(|_| 0));
    let ws = ns_str(ns, "workspace");
    let ws = ws.as_deref();
    match func {
        "cmd_init" => done(setup::cmd_init(&setup::InitArgs {
            project: ns_str(ns, "project").unwrap_or_default(),
            name: ns_str(ns, "name"),
            dir: ns_str(ns, "dir"),
            scheme: ns_str(ns, "scheme"),
            simulator: ns_str(ns, "simulator"),
            force: ns_bool(ns, "force"),
            in_project: ns_bool(ns, "in_project"),
            git_exclude: ns_bool(ns, "git_exclude"),
            worktree: ns_bool(ns, "worktree"),
            worktree_dir: ns_str(ns, "worktree_dir"),
            branch: ns_str(ns, "branch"),
            base: ns_str(ns, "base"),
        })),
        "cmd_doctor" => done(setup::cmd_doctor(
            ws,
            ns_bool(ns, "system"),
            ns_bool(ns, "json"),
            ns_int(ns, "timeout").unwrap_or(setup::DOCTOR_TIMEOUT),
        )),
        "cmd_build_app" => done(setup::cmd_build_app(ws)),
        "cmd_swiftui_ids" => done(results::cmd_swiftui_ids(
            ws,
            ns_bool(ns, "restore"),
            ns_bool(ns, "insert"),
        )),
        "cmd_sync" => done(results::cmd_sync(
            ws,
            ns_bool(ns, "rebuild"),
            ns_bool(ns, "skip_build"),
        )),
        "cmd_worktree_update" => done(results::cmd_worktree_update(
            ws,
            ns_str(ns, "base").as_deref(),
            ns_bool(ns, "check"),
        )),
        "cmd_gen_ids" => done(results::cmd_gen_ids(ws, ns_bool(ns, "verify"))),
        "cmd_dump_ui" => done(setup::cmd_dump_ui(
            ws,
            &setup::DumpUiArgs {
                attach: ns_bool(ns, "attach"),
                settle: match ns.get("settle") {
                    Some(v) if v.is_i64() => Json::int(v.as_i64().unwrap_or(3)),
                    Some(v) => Json::Float(argparse::float_value(v).unwrap_or(3.0)),
                    None => Json::int(3),
                },
                wait_id: ns_str(ns, "wait_id"),
                print: ns_bool(ns, "print"),
            },
        )),
        "cmd_test" => done(setup::cmd_test(
            ws,
            &ns_strs(ns, "filters"),
            ns_bool(ns, "reset"),
        )),
        "cmd_run" => done(run::cmd_run(&run::RunArgs {
            workspace: ns_str(ns, "workspace"),
            scenario: ns_strs(ns, "scenario"),
            tag: ns_strs(ns, "tag"),
            exclude_tag: ns_strs(ns, "exclude_tag"),
            junit: ns_str(ns, "junit"),
            precheck: ns_bool(ns, "precheck"),
            no_precheck: ns_bool(ns, "no_precheck"),
            reset: ns_bool(ns, "reset"),
            fail_fast: ns_bool(ns, "fail_fast"),
            keep_going: ns_bool(ns, "keep_going"),
            no_check: ns_bool(ns, "no_check"),
            bench: ns_str(ns, "bench"),
            no_profile: ns_bool(ns, "no_profile"),
            var: ns_strs(ns, "var"),
            serve: ns_bool(ns, "serve"),
            no_serve: ns_bool(ns, "no_serve"),
            timeout: ns_int(ns, "timeout").unwrap_or(600),
            reuse_app: ns_bool(ns, "reuse_app"),
            video: ns_str(ns, "video").unwrap_or_else(|| "fail".into()),
        })),
        "cmd_check" => done(run::cmd_check(ws, &ns_strs(ns, "scenarios"))),
        "cmd_readme" => done(build::cmd_readme(ws)),
        "cmd_ui" => done(qakit_core::app_open::cmd_ui(
            ws,
            ns_bool(ns, "no_open"),
            ns_int(ns, "port").unwrap_or(0),
        )),
        "cmd_summarize" => done(results::cmd_summarize(
            ws,
            ns_str(ns, "xcresult").as_deref(),
        )),
        "cmd_touch" => done(run::cmd_touch(ws, &ns_strs(ns, "action"))),
        "cmd_show" => done(qakit_core::app_open::cmd_show(ws, ns_bool(ns, "no_launch"))),
        "cmd_coverage" => done(run::cmd_coverage(
            ws,
            ns_bool(ns, "unused"),
            ns_bool(ns, "json"),
        )),
        _ => run_command_step5(ns, func),
    }
}

/// 5단계 명령: 저장 · do · MCP · 업데이트 (`70_save_do` · `85_mcp_ai` · `86_ui_server`의 `cmd_do` · `90_update_main`).
fn run_command_step5(ns: &Namespace, func: &str) -> Option<base::Result<i32>> {
    use qakit_core::{save, update};
    let done = |r: base::Result<()>| Some(r.map(|_| 0));
    let ws = ns_str(ns, "workspace");
    match func {
        "cmd_save" => done(save::cmd_save(
            ws.as_deref(),
            ns_str(ns, "message").as_deref(),
        )),
        "cmd_restore" => done(save::cmd_restore(&save::RestoreArgs {
            workspace: ws,
            from_name: ns_str(ns, "from_name"),
            to: ns_str(ns, "to"),
            force: ns_bool(ns, "force"),
        })),
        "cmd_history" => done(save::cmd_history(
            ws.as_deref(),
            ns_int(ns, "n").unwrap_or(20),
            ns_str(ns, "test").as_deref(),
        )),
        "cmd_install_skill" => done(save::cmd_install_skill(ns_bool(ns, "uninstall"))),
        "cmd_serve" => done(save::cmd_serve(&save::ServeArgs {
            workspace: ws,
            status: ns_bool(ns, "status"),
            stop: ns_bool(ns, "stop"),
            idle: ns_int(ns, "idle").unwrap_or(1800),
            no_launch: ns_bool(ns, "no_launch"),
        })),
        "cmd_do" => done(save::cmd_do(&save::DoArgs {
            workspace: ws,
            step: ns_strs(ns, "step"),
            force: ns_bool(ns, "force"),
            no_record: ns_bool(ns, "no_record"),
            title: ns_str(ns, "title"),
            tag: ns_strs(ns, "tag"),
            start: ns_str(ns, "start"),
            timeout: ns_int(ns, "timeout").unwrap_or(120),
            settle: ns_float(ns, "settle").unwrap_or(0.5),
        })),
        "cmd_update" => done(update::cmd_update(ns_bool(ns, "check"))),
        "cmd_mcp" => done(qakit_core::mcp::cmd_mcp(&qakit_core::mcp::McpArgs {
            workspace: ws,
            action: ns_str(ns, "action").unwrap_or_else(|| "serve".into()),
            claude: ns_bool(ns, "claude"),
            codex: ns_bool(ns, "codex"),
        })),
        _ => None,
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

/// 예전 `tests/golden/py_dump.py workspace`와 같은 필드를 내요 (골든 `workspace` 케이스).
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
