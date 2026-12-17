//! 골든 비교(`tests/golden/py_dump.py call`)용 함수 부르기. `QAKIT_GOLDEN_DUMP=call <함수> <인자...>`로 불러요.
//! 출력은 `py_dump.py`와 바이트까지 같아요. 10단계에서 파이썬과 함께 지워요.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use qakit_core::base::{self, BuildMode, Fail, Overrides, Result};
use qakit_core::py::Json;
use qakit_core::tools::{gen_ids, qa_readme, scenario};
use qakit_core::{android, device};

fn env_value(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

/// `py_dump.set_globals`: 전역 옵션을 환경 변수에서 읽어요.
fn overrides_from_env() -> Overrides {
    Overrides {
        secrets: env_value("QAKIT_DUMP_SECRETS"),
        app: None,
        build: match env_value("QAKIT_DUMP_BUILD").as_deref() {
            Some("release") => Some(BuildMode::Release),
            Some("debug") => Some(BuildMode::Debug),
            _ => None,
        },
        device: env_value("QAKIT_DUMP_DEVICE"),
        slim: env_value("QAKIT_DUMP_SLIM").map(|s| s == "1"),
    }
}

fn out(value: Json) {
    println!("{}", value.dumps(Some(1)));
}

fn path_json(path: Option<&Path>) -> Json {
    Json::opt_str(path.map(|p| p.display().to_string()))
}

fn cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_default()
}

/// 함수 하나를 불러요. 종료 코드를 돌려줘요.
pub fn call(args: &[String]) -> i32 {
    base::set_overrides(overrides_from_env());
    let Some((name, rest)) = args.split_first() else {
        eprintln!("모르는 함수: ");
        return 1;
    };
    match dispatch(name, rest) {
        Ok(code) => code,
        Err(fail) => {
            fail.report();
            fail.exit_code()
        }
    }
}

fn first(args: &[String]) -> Option<&str> {
    args.first().map(String::as_str)
}

fn dispatch(name: &str, args: &[String]) -> Result<i32> {
    match name {
        "select" => {
            let ws = base::find_workspace(first(args))?;
            out(Json::from_pairs([
                ("simulator", Json::str(&ws.simulator)),
                ("slim", Json::Bool(ws.slim)),
                ("slim_explicit", Json::Bool(ws.slim_explicit)),
                ("stock_simulator", Json::str(&ws.stock_simulator)),
                ("state_name", Json::str(&ws.state_name)),
                (
                    "device",
                    ws.device
                        .as_ref()
                        .map(|d| d.to_json())
                        .unwrap_or(Json::Null),
                ),
                ("secrets_path", path_json(ws.secrets_path.as_deref())),
            ]));
        }
        "boot" => {
            let mut ws = base::find_workspace(first(args))?;
            let udid = device::ensure_booted(&mut ws)?;
            let mut files: Vec<String> = std::fs::read_dir(ws.state_dir())
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            files.sort();
            out(Json::from_pairs([
                ("udid", Json::str(&udid)),
                ("simulator", Json::str(&ws.simulator)),
                ("slim", Json::Bool(ws.slim)),
                ("state_name", Json::str(&ws.state_name)),
                ("state_files", Json::strs(&files)),
            ]));
        }
        "lock" => {
            let mut ws = base::find_workspace(None)?;
            let lock = device::sim_lock(&mut ws, "golden")?;
            let udid = lock.udid.clone();
            let lock_file = base::home_dir()
                .join(".qakit")
                .join("locks")
                .join(format!("{udid}.lock"));
            let holder = std::fs::read_to_string(&lock_file).unwrap_or_default();
            let busy = device::device_busy(&udid);
            drop(lock);
            let parts = |text: &str| -> Json {
                let pieces: Vec<&str> = text.split(" · ").skip(1).take(2).collect();
                Json::strs(&pieces)
            };
            out(Json::from_pairs([
                ("udid", Json::str(&udid)),
                ("holder", parts(&holder)),
                ("busy", busy.as_deref().map(parts).unwrap_or(Json::Null)),
                ("after", Json::opt_str(device::device_busy(&udid))),
            ]));
        }
        "devices" => out(Json::List(
            device::list_devices().iter().map(|d| d.to_json()).collect(),
        )),
        "device_file_path" => out(Json::List(
            args.iter()
                .map(|a| Json::opt_str(device::device_file_path(a)))
                .collect(),
        )),
        "app_installed" => out(Json::Bool(device::app_installed(&args[0], &args[1], None)?)),
        "yaml_all" => {
            let mut names: Vec<PathBuf> = std::fs::read_dir(&args[0])
                .map_err(|e| Fail::new(e.to_string()))?
                .flatten()
                .map(|e| e.path())
                .collect();
            names.sort();
            let mut result = Json::dict();
            for f in names {
                let text = qakit_core::py::read_text(&f).map_err(|e| Fail::new(e.to_string()))?;
                let key = f.file_name().unwrap().to_string_lossy().into_owned();
                let value = match scenario::parse_yaml(&text) {
                    Ok(v) => v,
                    Err(e) => Json::from_pairs([("error", Json::str(e.0))]),
                };
                result.set(key, value);
            }
            println!("{}", scenario::to_json(&result));
        }
        "scenario_load" => match scenario::load_scenario(&args[0], Path::new(&args[1]), &cwd()) {
            Ok(sc) => println!("{}", scenario::to_json(&sc)),
            Err(e) => println!(
                "{}",
                Json::from_pairs([("error", Json::str(e.0))]).dumps(None)
            ),
        },
        "scenario_find" => out(path_json(
            scenario::find_scenario(Path::new(&args[0]), &args[1], &cwd()).as_deref(),
        )),
        "scenario_check" => {
            let sc = scenario::load_scenario(&args[0], Path::new(&args[1]), &cwd())
                .map_err(|e| Fail::new(e.0))?;
            let known: BTreeSet<String> = args[2]
                .split(',')
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect();
            let extra: Vec<String> = args
                .get(3)
                .map(|a| {
                    a.split(',')
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();
            let mut nodes: Vec<Json> = sc
                .get("steps")
                .and_then(Json::as_list)
                .cloned()
                .unwrap_or_default();
            if let Some(Json::List(interrupts)) = sc.get("interrupts") {
                nodes.extend(interrupts.iter().cloned());
            }
            let collected: Vec<String> = scenario::collect_ids(&Json::List(nodes))
                .into_iter()
                .collect();
            out(Json::from_pairs([
                ("collected", Json::strs(&collected)),
                (
                    "unknown",
                    Json::strs(&scenario::check_ids(&sc, &known, &extra)),
                ),
            ]));
        }
        "gen_ids" => {
            let srcs: Vec<PathBuf> = args
                .iter()
                .filter(|a| !a.starts_with("--exclude="))
                .map(PathBuf::from)
                .collect();
            let excl: Vec<PathBuf> = args
                .iter()
                .filter_map(|a| a.strip_prefix("--exclude="))
                .map(PathBuf::from)
                .collect();
            let (trees, _, n) = gen_ids::build(&srcs, &excl, &cwd());
            let ids: Vec<String> = gen_ids::all_ids(&trees).into_iter().collect();
            let types = Json::Dict(
                gen_ids::id_types(&trees)
                    .into_iter()
                    .map(|(k, v)| (k, Json::str(v)))
                    .collect(),
            );
            let swift = gen_ids::render_swift(&trees, "golden");
            out(Json::from_pairs([
                ("files", Json::int(n as i64)),
                ("ids", Json::strs(&ids)),
                ("types", types),
                ("swift", Json::strs(&qakit_core::py::splitlines(&swift))),
            ]));
        }
        "gen_ids_verify" => {
            let (trees, model, _) = gen_ids::build(&[PathBuf::from(&args[0])], &[], &cwd());
            let generated = gen_ids::all_ids(&trees);
            let dumps: Vec<PathBuf> = args[1..].iter().map(PathBuf::from).collect();
            let (matched, missing, external) =
                gen_ids::verify(&generated, &model, &dumps, &gen_ids::id_types(&trees));
            out(Json::from_pairs([
                ("matched", Json::strs(&matched)),
                ("missing", Json::strs(&missing)),
                ("external", Json::strs(&external)),
            ]));
        }
        "gen_ids_merge" => {
            let (mut trees, _, _) = gen_ids::build(&[PathBuf::from(&args[0])], &[], &cwd());
            gen_ids::merge_ids(&mut trees, &args[1..], "swiftui");
            let swift = gen_ids::render_swift(&trees, "golden");
            out(Json::strs(&qakit_core::py::splitlines(&swift)));
        }
        "readme_render" => println!("{}", qa_readme::render(Path::new(&args[0]))),
        "readme_write" => {
            let root = Path::new(&args[0]);
            let first =
                qa_readme::write(root, &args[1], &args[2]).map_err(|e| Fail::new(e.to_string()))?;
            let second =
                qa_readme::write(root, &args[1], &args[2]).map_err(|e| Fail::new(e.to_string()))?;
            out(Json::List(vec![Json::Bool(first), Json::Bool(second)]));
            let text = qakit_core::py::read_text(&root.join("README.md"))
                .map_err(|e| Fail::new(e.to_string()))?;
            print!("{text}");
        }
        "h264" => {
            let bytes: Vec<u8> = (0..args[0].len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&args[0][i..i + 2], 16).unwrap_or(0))
                .collect();
            let (nals, rest) = android::h264_nals(&bytes);
            let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
            let nals: Vec<String> = nals.iter().map(|n| hex(n)).collect();
            out(Json::from_pairs([
                ("nals", Json::strs(&nals)),
                ("rest", Json::str(hex(&rest))),
            ]));
        }
        "android_grant" => {
            android::android_grant_permissions(&base::find_workspace(None)?, &args[0])?
        }
        "android_keyboard" => android::android_soft_keyboard(&args[0], args[1] == "1")?,
        "android_touch" => {
            let pts: Vec<f64> = args[3..].iter().map(|v| v.parse().unwrap_or(0.0)).collect();
            let secs: f64 = args[2].parse().unwrap_or(0.0);
            let (good, detail) = android::android_touch(&args[0], &args[1], &pts, secs)?;
            out(Json::List(vec![Json::Bool(good), Json::str(detail)]));
        }
        "android_launch" => android::android_launch(&args[0], &args[1], args[2] == "1")?,
        "android_avd_tuned" => {
            out(android::android_avd_tuned(&args[0])
                .map(Json::Bool)
                .unwrap_or(Json::Null));
            if args.len() > 1 {
                android::android_avd_enable_gpu(&args[0])?;
                let text = qakit_core::py::read_text(&android::android_avd_config(&args[0]))
                    .map_err(|e| Fail::new(e.to_string()))?;
                out(Json::str(text));
            }
        }
        _ => {
            eprintln!("모르는 함수: {name}");
            return Ok(1);
        }
    }
    let _ = std::io::Write::flush(&mut std::io::stdout());
    Ok(0)
}
