//! `/api/*` 요청을 Rust 함수에 이어요 (테스트 전용 표). 상태 코드와 본문은 파이썬 `86_ui_server.py`의 Handler와 같아요.
//! 앱은 이 표 없이 함수를 바로 불러요(D-8).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use qakit_core::base::{self, Workspace};
use qakit_core::jobs::{self, Jobs, RunRequest};
use qakit_core::py::Json;
use qakit_core::record::Recorder;
use qakit_core::{ai, results, run, ui_data};
use serde_json::{json, Value};

struct Ui {
    ws: Workspace,
    jobs: Arc<Jobs>,
    rec: Option<Recorder>,
}

fn to_value(j: &Json) -> Value {
    serde_json::from_str(&j.dumps(None)).unwrap()
}

fn ok(body: Json) -> Value {
    json!({"status": 200, "body": to_value(&body)})
}

fn err(status: u16, msg: &str) -> Value {
    json!({"status": status, "body": {"error": msg}})
}

fn either(r: Result<Json, String>, status: u16) -> Value {
    match r {
        Ok(b) => ok(b),
        Err(e) => err(status, &e),
    }
}

fn py_str_or_empty(v: Option<&Json>) -> String {
    v.filter(|x| x.truthy())
        .map(Json::py_str)
        .unwrap_or_default()
}

fn int_q(q: &Value, key: &str, default: i64) -> i64 {
    q[key]
        .as_str()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(default)
}

impl Ui {
    fn open(root: &Path) -> Ui {
        let mut ws = base::find_workspace(Some(&root.display().to_string())).unwrap();
        // --build 없이 열면 이 작업공간에서 마지막으로 연 빌드 (`cmd_ui`).
        if let Some(last) = ui_data::last_build(&ws.root) {
            if last != ws.build {
                ws = Workspace::load(&ws.root, Some(last)).unwrap();
            }
        }
        let udid = jobs::ui_udid(&mut ws).unwrap();
        ui_data::register_workspace(&ws);
        let program = base::kit_dir().join("bin").join("qakit");
        let rec = udid.as_deref().map(|u| Recorder::new(&ws, u));
        let jobs = Jobs::new(&ws, udid, program);
        Ui { ws, jobs, rec }
    }

    fn get(&mut self, path: &str, q: &Value) -> Value {
        let s = |k: &str| q[k].as_str().unwrap_or("").to_string();
        let ws = &self.ws;
        match path {
            "/api/info" => ok(ui_data::ui_info(ws)),
            "/api/runs" => ok(ui_data::ui_runs(ws, int_q(q, "limit", 300).max(0) as usize)),
            "/api/run" => match ui_data::ui_run_detail(ws, &s("dir")) {
                Some(d) => ok(d),
                None => err(404, "결과 폴더 없음"),
            },
            "/api/file" => match ui_data::ui_file(ws, &s("dir"), &s("name")) {
                Some(ui_data::UiFile::Image(t, b)) => {
                    json!({"status": 200, "body": {"bytes": b.len(), "type": t}})
                }
                Some(ui_data::UiFile::Video(p)) => {
                    let n = std::fs::metadata(p).unwrap().len();
                    json!({"status": 200, "body": {"bytes": n, "type": "video/mp4"}})
                }
                Some(ui_data::UiFile::Text(t)) => json!({"status": 200, "body": t}),
                None => err(404, "파일 없음"),
            },
            "/api/scenarios" => ok(Json::List(
                ui_data::ui_scenarios(ws)
                    .iter()
                    .map(|s| s.to_json())
                    .collect(),
            )),
            "/api/job" => ok(self.jobs.run_state(int_q(q, "from", 0).max(0) as usize)),
            "/api/busy" => {
                let recording = self.rec.as_ref().is_some_and(Recorder::recording);
                ok(self.jobs.busy(recording))
            }
            "/api/src" => {
                if !s("list").is_empty() {
                    return ok(ui_data::src_list(ws));
                }
                match ui_data::src_read(ws, &s("kind"), &s("name")) {
                    Some(b) => ok(b),
                    None => err(404, "파일 없음"),
                }
            }
            "/api/ids" => ok(ui_data::ids_search(ws, &s("q"))),
            "/api/steps-files" => ok(Json::strs(&ui_data::qa_names(&ws.root.join("steps")))),
            "/api/do-steps" => ok(ui_data::do_steps(ws)),
            "/api/taps" => ok(ui_data::taps_since(ws, int_q(q, "since", -1))),
            "/api/worktree" => ok(results::worktree_info(ws, !s("fetch").is_empty())),
            "/api/coverage" => ok(run::coverage(ws).unwrap()),
            "/api/ai/sessions" => ok(Json::List(ai::ai_sessions(ws))),
            "/api/ai/session" => {
                let ai_root = ws.results_dir.join("ai").canonicalize().ok();
                match ui_data::ui_safe_dir(ws, &s("dir"))
                    .filter(|d| d.parent().map(Path::to_path_buf) == ai_root)
                {
                    Some(d) => ok(ai::ai_session_info(ws, &d, true)),
                    None => err(404, "AI 세션 없음"),
                }
            }
            "/api/ai/engines" => ok(Json::List(ai::ai_engines())),
            "/api/workspaces" => ok(Json::from_pairs([
                ("current", Json::str(ws.root.display().to_string())),
                (
                    "app",
                    Json::Bool(std::env::var_os("QAKIT_UI_PARENT").is_some_and(|v| !v.is_empty())),
                ),
                (
                    "workspaces",
                    Json::List(ui_data::known_workspaces(&ws.root)),
                ),
            ])),
            "/api/ai/job" => ok(self.jobs.ai_state(int_q(q, "since", 0).max(0) as usize)),
            "/api/ai" => ok(ui_data::ai_latest(ws, int_q(q, "since", 0).max(0) as usize)),
            "/api/record" => ok(match &self.rec {
                Some(r) => r.state(),
                None => {
                    Json::from_pairs([("recording", Json::Bool(false)), ("started", Json::Null)])
                }
            }),
            _ => err(404, "없는 주소"),
        }
    }

    fn post(&mut self, path: &str, body: &Json) -> Value {
        let s = |k: &str| py_str_or_empty(body.get(k));
        match path {
            "/api/run" => match self.jobs.start_run(&RunRequest::from_json(body), None) {
                Ok(args) => ok(Json::from_pairs([
                    ("started", Json::Bool(true)),
                    ("args", args),
                ])),
                Err(e) => err(409, &e),
            },
            "/api/job/stop" => ok(Json::from_pairs([(
                "stopping",
                Json::Bool(self.jobs.stop_run()),
            )])),
            "/api/src/check" => {
                let kind = body.get("kind").map(Json::py_str).unwrap_or_default();
                if ui_data::src_path(&self.ws, &kind, &s("name")).is_none() {
                    return err(400, "잘못된 이름");
                }
                ok(ui_data::check_src(&self.ws, &kind, &s("name"), &s("text")))
            }
            "/api/src/save" => {
                let kind = body.get("kind").map(Json::py_str).unwrap_or_default();
                let text = body.get("text").and_then(Json::as_str);
                let base = body.get("baseHash").and_then(Json::as_str);
                let create = body.get("create").is_some_and(Json::truthy);
                either(
                    ui_data::save_src(&self.ws, &kind, &s("name"), text, create, base),
                    409,
                )
            }
            "/api/draft" => {
                let req = ui_data::DraftRequest {
                    name: s("name"),
                    title: body.get("title").filter(|t| t.truthy()).map(Json::py_str),
                    description: body
                        .get("description")
                        .filter(|t| t.truthy())
                        .map(Json::py_str),
                    tags: body
                        .get("tags")
                        .and_then(Json::as_list)
                        .map(|l| l.iter().map(Json::py_str).collect())
                        .unwrap_or_default(),
                    start: body.get("start").filter(|t| t.truthy()).map(Json::py_str),
                    ai_session: body
                        .get("aiSession")
                        .filter(|t| t.truthy())
                        .map(Json::py_str),
                };
                either(ui_data::make_draft(&self.ws, &req), 400)
            }
            "/api/draft/save" => {
                let merged = match body.get("merged").filter(|m| m.truthy()) {
                    Some(Json::Str(t)) => t.trim().parse().unwrap(),
                    Some(Json::Int(t)) => t.parse().unwrap(),
                    Some(Json::Float(f)) => f.trunc() as i64,
                    _ => 0,
                };
                let from_launch = body.get("fromLaunch").is_none_or(Json::truthy);
                let text = body.get("text").and_then(Json::as_str);
                either(
                    ui_data::save_draft(&self.ws, &s("name"), text, merged, from_launch),
                    400,
                )
            }
            "/api/do-steps/restore" => either(ui_data::restore_do_steps(&self.ws, &s("name")), 404),
            "/api/do-steps" => either(
                ui_data::edit_do_steps(&self.ws, body.get("steps").unwrap_or(&Json::Null)),
                400,
            ),
            "/api/draft/verify" => {
                let name = s("name");
                if !qakit_core::save::scenario_name_ok(&name)
                    || !ui_data::draft_path(&self.ws, &name).exists()
                {
                    return err(400, "초안이 없습니다 — 먼저 초안을 만드세요");
                }
                match self.jobs.verify_draft(&name) {
                    Ok(_) => ok(Json::from_pairs([("started", Json::Bool(true))])),
                    Err(e) => err(409, &e),
                }
            }
            "/api/draft/publish" => either(
                self.jobs
                    .publish_draft(&s("name"), body.get("force").is_some_and(Json::truthy)),
                409,
            ),
            "/api/worktree/update" => match self.jobs.worktree_update(Some(&s("base"))) {
                Ok(b) => ok(b),
                Err(e) if e == "브랜치 이름이 이상합니다" => err(400, &e),
                Err(e) => err(409, &e),
            },
            "/api/worktree/config" => either(
                ui_data::worktree_config(&mut self.ws, body.get("base"), body.get("mode")),
                400,
            ),
            "/api/workspaces/open" => {
                let target = s("path");
                match ui_data::check_workspace_target(&self.ws, &target) {
                    Ok(true) => ok(Json::from_pairs([
                        ("url", Json::Null),
                        ("same", Json::Bool(true)),
                    ])),
                    Ok(false) => ok(Json::from_pairs([("url", Json::Null)])),
                    Err(e) => err(400, &e),
                }
            }
            "/api/ai/chat/new" => either(self.jobs.ai_new_chat(), 409),
            "/api/ai/chat" => either(self.jobs.ai_chat(body), 409),
            "/api/ai/start" => either(self.jobs.ai_start(body), 409),
            "/api/ai/stop" => either(self.jobs.ai_stop("멈춤 (사용자)", false), 409),
            "/api/record/start" | "/api/record/stop" => match &self.rec {
                None => err(404, "녹화는 시뮬레이터만"),
                Some(r) => either(
                    if path.ends_with("start") {
                        r.start()
                    } else {
                        r.stop()
                    },
                    409,
                ),
            },
            "/api/touch" => either(self.jobs.touch(body), 409),
            "/api/do" => {
                let step = s("step");
                let step = step.trim();
                if step.is_empty() || step.chars().count() > 2000 {
                    return err(400, "단계가 비었거나 너무 김");
                }
                let mut args = vec![step.to_string()];
                if body.get("record") == Some(&Json::Bool(false)) {
                    args.push("--no-record".into());
                }
                either(self.jobs.run_do(&args, Duration::from_secs(150)), 409)
            }
            _ => err(404, "없는 주소"),
        }
    }
}

pub fn run(root: &Path, requests: &[Value]) -> Vec<Value> {
    let mut ui = Ui::open(root);
    let out = requests
        .iter()
        .map(|r| {
            let path = r["path"].as_str().unwrap();
            if r["method"] == "POST" {
                let body = Json::loads(&r["body"].to_string()).unwrap();
                ui.post(path, &body)
            } else {
                ui.get(path, &r["query"])
            }
        })
        .collect();
    ui.jobs.shutdown();
    out
}
