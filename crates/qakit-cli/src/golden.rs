//! 골든 비교(`tests/golden/py_dump.py call`)용 함수 부르기. `QAKIT_GOLDEN_DUMP=call <함수> <인자...>`로 불러요.
//! 출력은 `py_dump.py`와 바이트까지 같아요. 10단계에서 파이썬과 함께 지워요.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use qakit_core::base::{self, BuildMode, Fail, Overrides, Result};
use qakit_core::py::Json;
use qakit_core::tools::{gen_ids, qa_readme, scenario};
use qakit_core::{android, bench, build, device, results, run, setup};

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
            if !call_run(name, args)? && !call_mcp(name, args)? {
                eprintln!("모르는 함수: {name}");
                return Ok(1);
            }
        }
    }
    let _ = std::io::Write::flush(&mut std::io::stdout());
    Ok(0)
}

fn json(text: &str) -> Json {
    Json::loads(text).unwrap_or(Json::Null)
}

fn tmp_dir() -> Result<PathBuf> {
    base::mkdtemp().map_err(|e| Fail::new(e.to_string()))
}

const DESCRIBE_PAIRS: &str = r#"[
 [null, {"appPath": "/a/App/X.xcodeproj"}],
 [{"appPath": "/a/App/X.xcodeproj", "branch": "main", "commit": "a1", "appTree": "t1", "dirty": "", "scheme": "S",
   "configuration": "Debug"},
  {"appPath": "/b/Other/X.xcodeproj", "branch": "dev", "commit": "b2", "appTree": "t2", "dirty": "d", "dirtyFiles": 3,
   "scheme": "S2", "configuration": "Release"}],
 [{"branch": "main", "commit": "a1", "appTree": "t1"}, {"branch": "main", "commit": "b2", "appTree": "t2"}],
 [{"branch": "main", "commit": "a1", "appTree": "t1"}, {"branch": "main", "commit": "b2", "appTree": "t1"}],
 [{"sourceHash": "1"}, {"sourceHash": "2"}],
 [{"branch": null}, {"branch": "main"}]
]"#;

fn bench_variants() -> Json {
    let long = format!("HomeViewController.reload() {}", "x".repeat(100));
    json(&format!(
        r#"[
 {{"pid": 1, "csv": "/x/bench-cpu.csv", "samples": 90, "cpu_avg": 12.345, "cpu_max": 80.0, "cpu_p95": 40.5,
  "mem_start": 100.4, "mem_end": 150.6, "mem_max": 160.0, "samples_files": ["/x/bench-sample.txt"],
  "sample_windows": [[0, 60]],
  "sample_top": {{"active": 12345, "binary": "Demo",
                 "self": [["objc_msgSend", "libobjc.A.dylib", 30.0], ["{long}", "앱", 20.5]],
                 "app": [["HomeViewController.reload()", "Home.swift:40", 50.0], ["ShipStore.decode()", "", 5.25]]}}}},
 {{"pid": 1, "csv": "/x/bench-cpu.csv", "samples": 3, "cpu_avg": 1.0, "cpu_max": 2.0, "cpu_p95": 2.0,
  "error": "측정 중 앱이 종료됨 (3초)", "samples_files": ["/x/bench-sample-01.txt", "/x/bench-sample-02.txt"],
  "sample_windows": [[0, 20], [180, 20]],
  "sample_top": {{"active": 10, "binary": "Demo", "self": [["f", "앱", 100.0]], "app": []}}}},
 {{"pid": 1, "csv": "/x/c.csv", "samples": 5, "cpu_avg": 0.0, "cpu_max": 0.0, "cpu_p95": 0.0,
  "profile_skipped": "--no-profile로 실행함"}},
 {{"pid": 1, "csv": "/x/c.csv", "samples": 5, "cpu_avg": 0.0, "cpu_max": 0.0, "cpu_p95": 0.0, "sample_top": null,
  "samples_files": [], "sample_windows": [[0, 5]]}},
 {{"error": "실행 중인 앱의 PID를 찾지 못함"}}
]"#
    ))
}

fn junit_results() -> Vec<run::RunResult> {
    let cause = "나타나지 않음: X <y> hunter2secret".to_string();
    vec![
        ("login".into(), true, 3.21, None, 0, String::new()),
        (
            "a<b>&\"c\"".into(),
            false,
            6.0,
            Some((cause.clone(), "[2] tap & go".into())),
            1,
            cause,
        ),
        ("env-case".into(), false, 1.04, None, 2, String::new()),
        (
            "no-message".into(),
            false,
            0.5,
            Some(("원인만".into(), String::new())),
            1,
            String::new(),
        ),
    ]
}

const WORKTREE_YML: [&str; 3] = [
    "name: x\napp:\n  bundleId: a\n",
    "name: x\nworktree:   # QA 워크트리\n  base: develop   # 따라갈 브랜치\n\n  other: 1\nsimulator: s\n",
    "name: x\nworktree:\n  update: auto\n",
];

const MERGE_STEPS: &str = r#"[{"tap": "A"}, {"wait": "B"}, {"tap": "C", "timeout": 3}, {"wait": {"for": "D", "timeout": 9}},
 {"tap": "E", "expect": "x"}, {"wait": "F"}, {"if": {"exists": "G"}, "then": [{"tap": "H"}, {"wait": "I"}]},
 {"repeat": {"times": 2, "steps": [{"tap": "J"}, {"wait": "K"}]}}, {"tap": "L"}]"#;

fn strs_json(items: Vec<String>) -> Json {
    Json::strs(&items)
}

fn opt_json(v: Option<String>) -> Json {
    Json::opt_str(v)
}

/// 4단계 함수들 (`py_dump.call_run`). 처리했으면 `true`.
fn call_run(name: &str, args: &[String]) -> Result<bool> {
    match name {
        "simplify_line" => out(Json::List(
            args.iter()
                .map(|a| Json::str(build::simplify_line(a)))
                .collect(),
        )),
        "compact_tree" => out(strs_json(results::compact_tree(&args[0]))),
        "failed_targets" => out(Json::List(
            args.iter()
                .map(|a| {
                    Json::List(
                        results::failed_targets(a)
                            .into_iter()
                            .map(|t| match t {
                                results::Target::Id(v) => {
                                    Json::List(vec![Json::str("id"), Json::str(v)])
                                }
                                results::Target::Label(v, ty) => {
                                    Json::List(vec![Json::str("label"), Json::str(v), ty])
                                }
                            })
                            .collect(),
                    )
                })
                .collect(),
        )),
        "suggest" => out(Json::from_pairs([
            (
                "targets",
                strs_json(results::suggest_targets(&args[0], Some(&args[1]))),
            ),
            (
                "lines",
                strs_json(results::suggestion_lines(&args[0], Some(&args[1]))),
            ),
            ("elements", Json::List(results::dump_elements(&args[1]))),
        ])),
        "describe_change" => out(Json::List(
            json(DESCRIBE_PAIRS)
                .as_list()
                .into_iter()
                .flatten()
                .map(|pair| {
                    let l = pair.as_list().cloned().unwrap_or_default();
                    let old = l.first().filter(|o| **o != Json::Null);
                    Json::str(results::describe_change(old, &l[1]))
                })
                .collect(),
        )),
        "durations" => {
            let parsed: Vec<Json> = args
                .iter()
                .map(|a| {
                    bench::parse_duration(a)
                        .map(Json::Float)
                        .unwrap_or(Json::str("ValueError"))
                })
                .collect();
            let nums = [0.0, 59.0, 60.0, 90.0, 3600.0, 3661.0, 5400.0, 7322.6];
            let each =
                |f: fn(f64) -> String| Json::List(nums.iter().map(|x| Json::str(f(*x))).collect());
            out(Json::from_pairs([
                ("parse", Json::List(parsed)),
                ("short", each(bench::short_duration)),
                ("human", each(bench::human_duration)),
                ("mmss", each(bench::mmss)),
            ]));
        }
        "sample_windows" => out(Json::List(
            args.iter()
                .map(|a| {
                    Json::List(
                        bench::sample_windows(a.parse().unwrap_or(0))
                            .into_iter()
                            .map(|(t, d)| Json::List(vec![Json::int(t), Json::int(d)]))
                            .collect(),
                    )
                })
                .collect(),
        )),
        "sample" => {
            let f = tmp_dir()?.join("s.txt");
            std::fs::write(&f, &args[0]).map_err(|e| Fail::new(e.to_string()))?;
            let r = bench::parse_sample(&f).ok_or_else(|| Fail::new("parse_sample: None"))?;
            let mut selfs: Vec<(String, String, i64)> = r
                .self_counts
                .items
                .iter()
                .map(|((a, b), v)| (a.clone(), b.clone(), *v))
                .collect();
            selfs.sort();
            out(Json::from_pairs([
                ("active", Json::int(r.active)),
                ("binary", Json::str(&r.binary)),
                (
                    "app",
                    Json::Dict(
                        r.app
                            .items
                            .iter()
                            .map(|(k, v)| (k.clone(), Json::int(*v)))
                            .collect(),
                    ),
                ),
                (
                    "src",
                    Json::Dict(
                        r.src
                            .iter()
                            .map(|(k, v)| (k.clone(), Json::str(v)))
                            .collect(),
                    ),
                ),
                (
                    "self",
                    Json::List(
                        selfs
                            .into_iter()
                            .map(|(a, b, v)| {
                                Json::List(vec![Json::str(a), Json::str(b), Json::int(v)])
                            })
                            .collect(),
                    ),
                ),
                (
                    "top",
                    bench::sample_top(&[f], 3)
                        .map(|t| t.to_json())
                        .unwrap_or(Json::Null),
                ),
            ]));
        }
        "bench_summary" => {
            let ws = base::find_workspace(None)?;
            let base_path = tmp_dir()?.join("bench");
            for s in bench_variants().as_list().cloned().unwrap_or_default() {
                let (_, lines) = bench::write_bench_summary(&base_path, 5400, "로그인", &ws, &s)?;
                out(strs_json(lines));
            }
        }
        "timing_summary" => {
            let (head, slow, detail) = run::timing_summary(Some(&json(&args[0])));
            out(Json::List(vec![
                Json::str(head),
                strs_json(slow),
                strs_json(detail),
            ]));
        }
        "count_steps" => {
            let ws = base::find_workspace(None)?;
            let path = scenario::find_scenario(&ws.root, &args[0], &cwd())
                .ok_or_else(|| Fail::new("시나리오 없음"))?;
            let sc = scenario::load_scenario(&path.display().to_string(), &ws.root, &cwd())
                .map_err(|e| Fail::new(e.0))?;
            out(Json::int(
                run::count_steps(sc.get("steps").unwrap_or(&Json::Null)) as i64,
            ));
        }
        "rank_schemes" => {
            let project = Path::new("/nonexistent").join(format!("{}.xcodeproj", args[0]));
            out(strs_json(setup::rank_schemes(&args[1..], &project)));
        }
        "slug" => out(Json::List(
            args.iter().map(|a| Json::str(base::slug(a))).collect(),
        )),
        "arch_hint" => out(Json::List(
            args.iter().map(|a| opt_json(setup::arch_hint(a))).collect(),
        )),
        "junit" => {
            let ws = base::find_workspace(None)?;
            run::write_junit(
                Path::new("out/j.xml"),
                &ws,
                &junit_results(),
                &["skipped-one".to_string()],
                12.345,
            )?;
        }
        "worktree_config" => {
            let ws = base::find_workspace(None)?;
            let mut texts = Vec::new();
            for yml in WORKTREE_YML {
                for (b, mode) in [
                    (Some("release/*"), None),
                    (None, Some("warn")),
                    (Some("main"), Some("off")),
                ] {
                    std::fs::write(&ws.config_path, yml).map_err(|e| Fail::new(e.to_string()))?;
                    results::set_worktree_config(&ws, b, mode)?;
                    texts.push(
                        qakit_core::py::read_text(&ws.config_path)
                            .map_err(|e| Fail::new(e.to_string()))?,
                    );
                }
            }
            out(strs_json(texts));
        }
        "runner_touch_body" => out(Json::List(
            args.iter()
                .map(|a| run::RunnerTouch::body(a).unwrap_or(Json::Null))
                .collect(),
        )),
        "mergeable" => {
            let ws = base::find_workspace(None)?;
            let path = scenario::find_scenario(&ws.root, &args[0], &cwd())
                .ok_or_else(|| Fail::new("시나리오 없음"))?;
            let text = qakit_core::py::read_text(&path).map_err(|e| Fail::new(e.to_string()))?;
            let raw = scenario::parse_yaml(&text).map_err(|e| Fail::new(e.0))?;
            let steps = json(MERGE_STEPS);
            let (merged, n) =
                run::merge_tap_wait(steps.as_list().map(Vec::as_slice).unwrap_or_default());
            out(Json::from_pairs([
                (
                    "scenario",
                    Json::int(
                        run::mergeable_tap_waits(raw.get("steps").unwrap_or(&Json::Null)) as i64,
                    ),
                ),
                ("list", Json::int(run::mergeable_tap_waits(&steps) as i64)),
                (
                    "merged",
                    Json::List(vec![Json::List(merged), Json::int(n as i64)]),
                ),
            ]));
        }
        "screens_alike" => {
            let nums: Vec<usize> = args.iter().map(|a| a.parse().unwrap_or(0)).collect();
            out(Json::List(
                nums.chunks(2)
                    .filter(|c| c.len() == 2)
                    .map(|c| Json::Bool(build::screens_alike(&vec![b'x'; c[0]], &vec![b'x'; c[1]])))
                    .collect(),
            ));
        }
        _ => return Ok(false),
    }
    Ok(true)
}

// ─────────────────────────────── 5단계: MCP · AI · do (`py_dump.call_mcp`) ───────────────────────────────

const MCP_YAML_VALUES: &str = r#"["abc", "LoginView.button", "true", "null", "yes", "a b", "1abc", "_x-y.z", "", "한글", "q\"uote",
 true, false, 3, 2.5, null, ["a", 1, {"b": "c d"}], {"id": "x", "index": 0},
 {"type": "button", "label": "닫기"}, {"all": [{"visible": "A"}, {"missing": {"label": "B"}}]}]"#;

const FLOW_TEXT_VALUES: &str = r##"["abc", "", " a", "a ", "{x", "[x", "\"x", "'x", "&x", "*x", "!x", "|x", ">x", "%x", "@x", "`x", "#x",
 "-x", "a,b", "a{b", "a}b", "a[b", "a]b", "a#b", "a: b", "a:b", "a\"b", true, false, 3, 2.5, null,
 {"a": "b", "c": [1, "x y"]}, [], {}, ["a", {"b": true}]]"##;

const GESTURES: &str = r#"[["long_press", {"target": "A"}], ["long_press", {"target": {"label": "B"}, "seconds": 2}],
 ["drag", {"from": "A", "to": "B"}], ["drag", {"from": "A"}], ["drag", {"from": "A", "dir": "left", "distance": 0.5}],
 ["drag", {"from": {"id": "A", "index": 1}, "to": null, "dir": null, "seconds": 1.5}]]"#;

const TARGETS: &str = r#"["LoginViewController.loginButton", "nope", {"id": "LoginViewController.loginButton", "index": 1},
 {"type": "button", "label": "닫기"}, {"type": "button", "label": "닫기", "index": 1},
 {"type": "button", "label": "닫기", "index": 5}, {"label": "닫기"}, {"type": "any", "contains": "이메"},
 {"type": "text", "label": "로그인"}, {"type": "textfield", "contains": "이메"}, {"foo": "bar"},
 {"type": "securetextfield", "label": "비밀번호"}]"#;

const FAILURE_TEXTS: [&str; 17] = [
    "❌ 같은 대상이 2개 — 골라",
    "❌ A가 B를 덮고 있음",
    "❌ 누르기 전에 이미 기대 효과가 맞음",
    "단계: tap: A\n❌ 탭 뒤 기대 효과가 나타나지 않음",
    "❌ 화면 밖에 있음",
    "❌ 앱이 종료됨",
    "❌ ANR",
    "❌ 시뮬레이터에 X가 설치되어 있지 않습니다",
    "❌ 알 수 없는 단계: foo",
    "❌ 글자를 넣지 못함",
    "❌ 나타나지 않음: X (5초)",
    "❌ 기대 조건 실패: { visible: X }",
    "❌ 180초 안에 끝나지 않음",
    "timeout: 2\n그냥 실패",
    "",
    "→ 화면 구조에 없음",
    "알 수 없는 오류",
];

fn rows_json(rows: &[qakit_core::mcp::Row]) -> Json {
    Json::List(
        rows.iter()
            .map(|r| {
                Json::List(vec![
                    Json::str(&r.key),
                    Json::str(&r.line),
                    Json::int(r.index as i64),
                ])
            })
            .collect(),
    )
}

fn opt_list(items: Option<Vec<String>>) -> Json {
    items.map(|d| Json::strs(&d)).unwrap_or(Json::Null)
}

fn call_mcp(name: &str, args: &[String]) -> Result<bool> {
    use qakit_core::ai::{self, AiChat, AiOptions};
    use qakit_core::mcp;
    use qakit_core::save;
    use qakit_core::ui_data;
    match name {
        "ai_command" => {
            let ws = base::find_workspace(None)?;
            let d = tmp_dir()?;
            let configs = [
                ("claude", AiOptions::default()),
                (
                    "claude",
                    AiOptions {
                        read_source: true,
                        direct: true,
                        ..Default::default()
                    },
                ),
                (
                    "claude",
                    AiOptions {
                        chat: Some(AiChat {
                            id: "S-1",
                            resume: false,
                        }),
                        model: Some("opus"),
                        effort: Some("high"),
                        ..Default::default()
                    },
                ),
                (
                    "claude",
                    AiOptions {
                        chat: Some(AiChat {
                            id: "S-1",
                            resume: true,
                        }),
                        model: Some("gpt"),
                        effort: Some("huge"),
                        ..Default::default()
                    },
                ),
                (
                    "codex",
                    AiOptions {
                        direct: true,
                        ..Default::default()
                    },
                ),
            ];
            let mut rows = Vec::new();
            for (engine, opts) in &configs {
                let cmd = ai::ai_command(engine, &ws, &d, "목표 프롬프트", 40, opts);
                let cfg = d.join("mcp.json");
                let mcp_cfg = qakit_core::py::read_text(&cfg)
                    .ok()
                    .and_then(|t| Json::loads(&t))
                    .unwrap_or(Json::Null);
                rows.push(Json::from_pairs([
                    ("cmd", Json::strs(&cmd)),
                    ("mcp", mcp_cfg),
                ]));
                let _ = std::fs::remove_file(&cfg);
            }
            out(Json::from_pairs([
                ("rows", Json::List(rows)),
                (
                    "cwd",
                    Json::List(vec![
                        Json::str(ai::ai_cwd(&ws, false).display().to_string()),
                        Json::str(ai::ai_cwd(&ws, true).display().to_string()),
                    ]),
                ),
            ]));
        }
        "ai_events" => {
            let mut res = Vec::new();
            for (engine, text) in [("claude", &args[0]), ("codex", &args[1])] {
                for obj in json(text).as_list().cloned().unwrap_or_default() {
                    let (ev, r) = ai::ai_events(engine, &obj);
                    res.push(Json::List(vec![Json::List(ev), r.unwrap_or(Json::Null)]));
                }
            }
            out(Json::List(res));
        }
        "ai_prompts" => out(Json::strs(&[
            ai::ai_prompt("로그인 확인", 10, true, false),
            ai::ai_prompt("검색", 5, false, true),
            ai::ai_scenario_prompt("홈 설정", 15, None, &[], None, None, None),
            ai::ai_scenario_prompt(
                "홈 설정",
                15,
                Some("home-03"),
                &["smoke".to_string(), "홈".to_string()],
                Some("open-app"),
                Some("/app/src"),
                Some("- 그때 목표: x"),
            ),
        ])),
        "ai_workspace_context" => {
            let ws = base::find_workspace(None)?;
            out(Json::str(ai::ai_workspace_context(&ws)));
        }
        "ai_sessions" => {
            let ws = base::find_workspace(None)?;
            let mut res = Json::from_pairs([("list", Json::List(ai::ai_sessions(&ws)))]);
            if let Some(stamp) = args.first() {
                let d = ws.results_dir.join("ai").join(stamp);
                res.set("full", ai::ai_session_info(&ws, &d, true));
                res.set("context", Json::str(ai::ai_session_context(&ws, &d, 6000)));
                res.set("short", Json::str(ai::ai_session_context(&ws, &d, 50)));
            }
            out(res);
        }
        "ai_engines" => out(Json::List(ai::ai_engines())),
        "mcp_yaml" => {
            let values = json(MCP_YAML_VALUES).as_list().cloned().unwrap_or_default();
            let mut res: Vec<Json> = values.iter().map(|v| Json::str(mcp::mcp_yaml(v))).collect();
            res.extend(values[values.len() - 3..].iter().map(mcp::tap_condition));
            res.push(mcp::tap_condition(&json(
                r#"{"hidden": "A", "exists": "B", "any": [{"visible": "C"}, "x"], "all": "no"}"#,
            )));
            out(Json::List(res));
        }
        "flow_text" => out(Json::List(
            json(FLOW_TEXT_VALUES)
                .as_list()
                .into_iter()
                .flatten()
                .map(|v| Json::str(save::flow_text(v)))
                .collect(),
        )),
        "gesture_step" => {
            let mut res = Vec::new();
            for g in json(GESTURES).as_list().cloned().unwrap_or_default() {
                let pair = g.as_list().cloned().unwrap_or_default();
                let step = mcp::gesture_step(&pair[0].py_str(), &pair[1])
                    .map_err(|e| Fail::new(format!("{e:?}")))?;
                res.push(Json::str(step));
            }
            out(Json::List(res));
        }
        "find_element" => {
            let parsed = ui_data::parse_dump(&args[0]);
            let mut res = Vec::new();
            for t in json(TARGETS).as_list().cloned().unwrap_or_default() {
                for strict in [false, true] {
                    let row = match mcp::find_element(&t, &parsed, strict) {
                        Ok(i) => {
                            let e = &parsed.elements[i];
                            vec![
                                Json::from_pairs([
                                    ("type", Json::str(&e.typ)),
                                    ("id", Json::opt_str(e.id.clone())),
                                    ("labelRaw", Json::opt_str(e.label_raw.clone())),
                                    ("x", Json::int(e.x)),
                                    ("y", Json::int(e.y)),
                                ]),
                                Json::Null,
                            ]
                        }
                        Err(why) => vec![Json::Null, Json::str(why)],
                    };
                    res.push(Json::List(row));
                }
            }
            let els = &parsed.elements;
            res.push(Json::List(
                (0..els.len())
                    .map(|i| Json::str(mcp::describe(els, i)))
                    .collect(),
            ));
            res.push(Json::List(
                (0..els.len())
                    .map(|i| {
                        mcp::covered_by(els, i, parsed.screen)
                            .map(|j| Json::int(j as i64))
                            .unwrap_or(Json::Null)
                    })
                    .collect(),
            ));
            let scr = parsed.screen.unwrap_or((0, 0));
            res.push(Json::List(
                els.iter()
                    .map(|e| {
                        let ((x, y), rect) = mcp::center(e, scr);
                        Json::List(vec![
                            Json::List(vec![Json::Float(x), Json::Float(y)]),
                            mcp::rect_json(rect),
                        ])
                    })
                    .collect(),
            ));
            out(Json::List(res));
        }
        "screen_diff" => {
            let rows: Vec<Vec<mcp::Row>> = args
                .iter()
                .map(|a| mcp::screen_rows(&ui_data::parse_dump(a)))
                .collect();
            let mut res = vec![rows_json(&rows[0])];
            for i in 0..rows.len() {
                for j in 0..rows.len() {
                    let (diff, same) = mcp::screen_diff(&rows[i], &rows[j], 0.5);
                    res.push(Json::List(vec![opt_list(diff), Json::int(same)]));
                }
            }
            res.push(Json::List(vec![
                Json::Bool(mcp::rows_same(Some(&rows[0]), Some(&rows[0]))),
                Json::Bool(mcp::rows_same(Some(&rows[0]), Some(&rows[1]))),
                Json::Bool(mcp::rows_same(None, Some(&rows[0]))),
            ]));
            let parsed = ui_data::parse_dump(&args[0]);
            let cases: [(Option<&str>, Option<&str>); 6] = [
                (None, None),
                (Some("button"), None),
                (Some("닫기"), None),
                (None, Some("LoginViewController.view")),
                (Some("이메"), Some("LoginViewController.view")),
                (None, Some("nope")),
            ];
            for (query, under) in cases {
                let q = query.map(Json::str);
                let u = under.map(Json::str);
                let (picked, note) = mcp::filter_rows(&rows[0], &parsed, q.as_ref(), u.as_ref());
                res.push(Json::List(vec![
                    picked.map(|p| rows_json(&p)).unwrap_or(Json::Null),
                    Json::str(note),
                ]));
            }
            out(Json::List(res));
        }
        "failure_code" => out(Json::List(
            FAILURE_TEXTS
                .iter()
                .map(|t| Json::str(mcp::failure_code(t)))
                .collect(),
        )),
        "qakit_child_args" => {
            let ws = base::find_workspace(None)?;
            out(Json::from_pairs([
                ("args", Json::strs(&mcp::qakit_child_args(&ws))),
                ("slim", Json::Bool(ws.slim)),
                ("explicit", Json::Bool(ws.slim_explicit)),
                ("build", Json::str(ws.build.as_str())),
            ]));
        }
        "build_scenario_text" => {
            let ws = base::find_workspace(None)?;
            let text_json = |r: std::result::Result<save::ScenarioText, String>| match r {
                Ok(t) => Json::List(vec![
                    Json::str(t.text),
                    Json::int(t.merged as i64),
                    Json::int(t.steps as i64),
                    Json::Bool(t.from_launch),
                ]),
                Err(e) => Json::str(e),
            };
            let tags = ["a b".to_string(), "c".to_string()];
            let mut res = vec![
                text_json(save::build_scenario_text(
                    &ws,
                    "n-01",
                    &save::ScenarioHead::default(),
                    None,
                )),
                text_json(save::build_scenario_text(
                    &ws,
                    "n-02",
                    &save::ScenarioHead {
                        title: Some("제목: 있음"),
                        description: Some("한 줄\n\n두 줄"),
                        tags: &tags,
                        start: Some("open-app"),
                    },
                    None,
                )),
                text_json(save::build_scenario_text(
                    &ws,
                    "n-03",
                    &save::ScenarioHead::default(),
                    Some((vec!["tap: A".into(), "wait: B".into()], true)),
                )),
            ];
            if let Err(e) = save::build_scenario_text(
                &ws,
                "n-04",
                &save::ScenarioHead::default(),
                Some((vec![], false)),
            ) {
                res.push(Json::str(e));
            }
            out(Json::List(res));
        }
        _ => return Ok(false),
    }
    Ok(true)
}
