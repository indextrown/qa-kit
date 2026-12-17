//! QA Kit 앱 창 하나가 띄우는 작업 (`86_ui_server.py`의 `job` · `do` · `touch` · `aij`). HTTP 없이 앱이 바로 불러요(D-8).
//!
//! - 시나리오 실행(`qakit run`)은 한 번에 하나예요. 출력 줄과 끝남은 [`JobEvent`] 채널로 바로 알려요(폴링 없음).
//! - `qakit do` 조작 · 직접 터치는 실행 · AI QA가 도는 동안 막아요.
//! - 하위 명령은 앱 번들 안 `kit/bin/qakit`(테스트는 지정한 바이너리)으로 띄워요(R9).
//! - 창을 닫거나 앱이 신호로 끝나면 띄운 자식을 모두 끝내요(D-24): [`Jobs::shutdown`], `Drop`, [`base::children`].

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use crate::ai::{self, AiRun, AiRunOptions};
use crate::base::{self, children, Workspace};
use crate::py::{self, Json};
use crate::save::scenario_name_ok;
use crate::ui_data;

/// 화면에 바로 알리는 일 (상태를 다시 읽으면 돼요).
#[derive(Clone, Debug, PartialEq)]
pub enum JobEvent {
    /// 시나리오 실행 출력 한 줄 (가림).
    RunLine(String),
    /// 시나리오 실행이 끝남 (종료 코드).
    RunEnded(i32),
    /// AI 실행 상태가 바뀜 (사건 · 끝남).
    Ai,
}

/// 앱 창이 쓰는 기기 (`cmd_ui`의 `udid`): 실기기면 없음, 안드로이드는 에뮬레이터(꺼져 있으면 켬),
/// iOS는 슬림이면 슬림 시뮬레이터(처음이면 만들고 켬), 아니면 기본 시뮬레이터예요.
pub fn ui_udid(ws: &mut Workspace) -> base::Result<Option<String>> {
    if ws.device.is_some() {
        return Ok(None);
    }
    if ws.platform == "android" {
        return crate::android::android_serial(Some(&ws.emulator.clone()), true, false, None)
            .map_err(|e| base::Fail::new(format!("{e:?}")));
    }
    if ws.slim {
        return crate::device::ensure_booted(ws).map(Some);
    }
    Ok(crate::device::simulator_udid(&ws.simulator, None)
        .ok()
        .flatten()
        .map(|(u, _)| u))
}

/// 시나리오 실행 요청 (`/api/run`의 본문).
#[derive(Clone, Debug)]
pub struct RunRequest {
    pub scenarios: Vec<Json>,
    pub tags: Vec<Json>,
    /// `{reuse, stop: first|never, precheck: true|false}`
    pub options: Json,
}

impl Default for RunRequest {
    fn default() -> Self {
        RunRequest {
            scenarios: Vec::new(),
            tags: Vec::new(),
            options: Json::Null,
        }
    }
}

impl RunRequest {
    pub fn from_json(body: &Json) -> RunRequest {
        let list = |k: &str| {
            body.get(k)
                .and_then(Json::as_list)
                .cloned()
                .unwrap_or_default()
        };
        RunRequest {
            scenarios: list("scenarios"),
            tags: list("tags"),
            options: body.get("options").cloned().unwrap_or(Json::Null),
        }
    }
}

#[derive(Default)]
struct RunJob {
    pid: Option<u32>,
    lines: Vec<String>,
    args: Option<Json>,
    started: Option<f64>,
    ended: Option<f64>,
    code: Option<i32>,
    draft: Option<String>,
    draft_hash: Option<String>,
    running: bool,
}

/// 대화 (`conversation`): 같은 결과 폴더 · Claude Code 세션 · 실행 폴더를 이어 써요.
#[derive(Clone, Debug)]
pub struct Conversation {
    pub id: String,
    pub dir: PathBuf,
    /// 첫 말을 보냈으면 다음부터 `--resume`.
    pub session: bool,
    pub cwd: PathBuf,
}

#[derive(Clone, Debug)]
struct Queued {
    message: String,
    model: Json,
    effort: Json,
}

#[derive(Default)]
struct AiJob {
    run: Option<Arc<AiRun>>,
    engine: Option<String>,
    goal: Option<String>,
    mode: Option<String>,
    kind: Option<String>,
    chat: Option<Conversation>,
    queue: Vec<Queued>,
    pending: Option<String>,
    limit: Option<i64>,
    dir: Option<PathBuf>,
    /// 실행이 없을 때(새 대화) 보여 줄 시작 시각 · 사건.
    started: Option<f64>,
    events: Vec<Json>,
    /// 앱이 신호로 끝나면 AI 프로세스 그룹도 끝내려고 목록에 올려 둬요.
    tracked: Option<children::Tracked>,
}

/// 앱 창 하나의 작업 상태.
pub struct Jobs {
    ws: Workspace,
    udid: Option<String>,
    program: PathBuf,
    build_args: Vec<String>,
    run: Mutex<RunJob>,
    do_lock: Mutex<()>,
    touch: Mutex<Option<Toucher>>,
    ai: Mutex<AiJob>,
    subscribers: Mutex<Vec<Sender<JobEvent>>>,
    me: Weak<Jobs>,
}

enum Toucher {
    Ios(crate::run::DirectTouch),
}

fn now() -> f64 {
    base::unix_now()
}

fn running(pid: Option<u32>) -> bool {
    // SAFETY: 신호 0은 살아 있는지만 봐요.
    pid.is_some_and(|p| unsafe { libc::kill(p as i32, 0) } == 0)
}

fn strip_ansi(text: &str) -> String {
    py::re_static(r"\x1b\[[0-9;]*m", "")
        .replace_all(text, "")
        .into_owned()
}

fn int_of(v: Option<&Json>, default: i64) -> i64 {
    match v.filter(|v| v.truthy()) {
        Some(Json::Int(s)) => s.parse().unwrap_or(default),
        Some(Json::Float(f)) => f.trunc() as i64,
        Some(Json::Bool(b)) => *b as i64,
        Some(Json::Str(s)) => py::strip(s).parse().unwrap_or(default),
        _ => default,
    }
}

fn name_ok(name: &str, extra: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ('가'..='힣').contains(&c) || extra.contains(c))
}

/// AI가 직접 터치를 쓰는지: 맡기기(`qa`) · 대화(`chat`)이고 본문 `directTouch`가 `false`가 아니면 (기본은 켜짐, tapflow 방식).
/// 시나리오로 남기기는 늘 XCUITest예요. 파이썬은 대화 · 대화 안 맡기기에서 `directTouch`를 보지 않아 끌 수 없었어요.
fn wants_direct_touch(mode: &str, body: &Json) -> bool {
    matches!(mode, "qa" | "chat") && body.get("directTouch") != Some(&Json::Bool(false))
}

fn uuid4() -> String {
    let mut b = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let _ = f.read_exact(&mut b);
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

fn stamp() -> String {
    let (y, mo, d, h, mi, s) = base::local_now();
    format!("{y:04}-{mo:02}-{d:02}_{h:02}-{mi:02}-{s:02}")
}

impl Jobs {
    /// `program`은 하위 명령을 띄울 qakit 바이너리, `udid`는 [`ui_udid`] 결과예요.
    pub fn new(ws: &Workspace, udid: Option<String>, program: PathBuf) -> Arc<Jobs> {
        Arc::new_cyclic(|me| Jobs {
            build_args: crate::mcp::qakit_child_args(ws),
            ws: ws.clone(),
            udid,
            program,
            run: Mutex::new(RunJob::default()),
            do_lock: Mutex::new(()),
            touch: Mutex::new(None),
            ai: Mutex::new(AiJob::default()),
            subscribers: Mutex::new(Vec::new()),
            me: me.clone(),
        })
    }

    pub fn udid(&self) -> Option<&str> {
        self.udid.as_deref()
    }

    /// 상태가 바뀔 때마다 알림을 받는 채널.
    pub fn subscribe(&self) -> Receiver<JobEvent> {
        let (tx, rx) = mpsc::channel();
        self.subscribers.lock().unwrap().push(tx);
        rx
    }

    fn emit(&self, ev: JobEvent) {
        self.subscribers
            .lock()
            .unwrap()
            .retain(|tx| tx.send(ev.clone()).is_ok());
    }

    fn mask(&self, text: &str) -> String {
        let secrets = self.ws.secrets();
        base::masker(&secrets)(text)
    }

    fn qakit(&self) -> Command {
        let mut c = Command::new(&self.program);
        c.arg("-w").arg(&self.ws.root);
        c
    }

    pub fn run_running(&self) -> bool {
        let job = self.run.lock().unwrap();
        job.running && running(job.pid)
    }

    pub fn ai_running(&self) -> bool {
        self.ai
            .lock()
            .unwrap()
            .run
            .as_ref()
            .is_some_and(|r| r.running())
    }

    // ─────────────── 시나리오 실행 ───────────────

    /// UI에서 고른 시나리오 · 태그 · 옵션으로 `qakit run`을 띄워요 (`start_job`, 한 번에 하나). `draft`면 초안 재생이에요.
    /// 돌려주는 값은 화면에 보일 명령 조각이에요.
    pub fn start_run(&self, req: &RunRequest, draft: Option<&str>) -> Result<Json, String> {
        if self.ai_running() {
            return Err("AI QA가 도는 중입니다 (멈춘 뒤 다시)".into());
        }
        let mut job = self.run.lock().unwrap();
        if job.running && running(job.pid) {
            return Err("이미 실행 중입니다 (멈춘 뒤 다시)".into());
        }
        let mut names: Vec<String> = req
            .scenarios
            .iter()
            .map(Json::py_str)
            .filter(|n| name_ok(n, "_.*?-"))
            .collect();
        if let Some(d) = draft {
            names = vec![ui_data::draft_path(&self.ws, d).display().to_string()];
        }
        let tags: Vec<String> = req
            .tags
            .iter()
            .map(Json::py_str)
            .filter(|t| name_ok(t, "_-"))
            .collect();
        if names.is_empty() && tags.is_empty() {
            return Err("실행할 시나리오나 태그를 고르세요".into());
        }
        let o = &req.options;
        let mut opts: Vec<String> = Vec::new();
        for t in &tags {
            opts.extend(["--tag".into(), t.clone()]);
        }
        if self.ws.device.is_none() {
            opts.push("--serve".into());
        }
        if o.get("reuse").is_some_and(Json::truthy) {
            opts.push("--reuse-app".into());
        }
        match o.get_str("stop") {
            Some("first") => opts.push("--fail-fast".into()),
            Some("never") => opts.push("--keep-going".into()),
            _ => {}
        }
        match o.get("precheck") {
            Some(Json::Bool(false)) => opts.push("--no-precheck".into()),
            Some(p) if p.truthy() => opts.push("--precheck".into()),
            _ => {}
        }
        opts.extend(self.build_args.iter().cloned());
        let mut cmd = self.qakit();
        cmd.arg("run").args(&names).args(&opts);
        use std::os::unix::process::CommandExt;
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|e| format!("실행하지 못함: {e}"))?;
        let shown: Vec<String> = match draft {
            Some(d) => vec![format!("(초안) {d}")],
            None => names.clone(),
        };
        let args = Json::strs(&[vec!["qakit run".to_string()], shown, opts].concat());
        let draft_hash = draft
            .and_then(|d| std::fs::read(ui_data::draft_path(&self.ws, d)).ok())
            .map(|b| ui_data::sha1_hex(&b));
        *job = RunJob {
            pid: Some(child.id()),
            lines: Vec::new(),
            args: Some(args.clone()),
            started: Some(now()),
            ended: None,
            code: None,
            draft: draft.map(String::from),
            draft_hash,
            running: true,
        };
        drop(job);
        let tracked = children::track_group(child.id());
        // stdout · stderr를 한 줄기로 (파이썬 stderr=STDOUT).
        let (tx, rx) = mpsc::channel::<String>();
        for pipe in [
            child
                .stdout
                .take()
                .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
            child
                .stderr
                .take()
                .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let tx = tx.clone();
            std::thread::spawn(move || {
                let mut r = BufReader::new(pipe);
                let mut buf = Vec::new();
                while r.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
                    let line = String::from_utf8_lossy(&buf);
                    let _ = tx.send(line.trim_end_matches('\n').to_string());
                    buf.clear();
                }
            });
        }
        drop(tx);
        let me = self.me.clone();
        std::thread::spawn(move || {
            for line in rx {
                let Some(jobs) = me.upgrade() else { return };
                let line = jobs.mask(&line);
                {
                    let mut job = jobs.run.lock().unwrap();
                    job.lines.push(line.clone());
                    let n = job.lines.len();
                    if n > 5000 {
                        job.lines.drain(..n - 5000);
                    }
                }
                jobs.emit(JobEvent::RunLine(line));
            }
            let code = child.wait().map(|s| {
                use std::os::unix::process::ExitStatusExt;
                s.code().unwrap_or_else(|| -s.signal().unwrap_or(0))
            });
            drop(tracked);
            let Some(jobs) = me.upgrade() else { return };
            let code = code.unwrap_or(-1);
            {
                let mut job = jobs.run.lock().unwrap();
                job.ended = Some(now());
                job.code = Some(code);
                job.running = false;
            }
            jobs.emit(JobEvent::RunEnded(code));
        });
        Ok(args)
    }

    /// 실행 멈춤 (`stop_job`): Ctrl+C와 같게 SIGINT, 10초 뒤에도 돌면 SIGTERM. 돌고 있지 않으면 `false`예요.
    pub fn stop_run(&self) -> bool {
        let pid = {
            let job = self.run.lock().unwrap();
            if !(job.running && running(job.pid)) {
                return false;
            }
            job.pid.unwrap()
        };
        // SAFETY: 우리가 띄운 프로세스 그룹이에요.
        unsafe {
            libc::killpg(pid as i32, libc::SIGINT);
        }
        let me = self.me.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(10));
            if me
                .upgrade()
                .is_some_and(|j| j.run_running() && j.run.lock().unwrap().pid == Some(pid))
            {
                // SAFETY: 위와 같아요.
                unsafe {
                    libc::killpg(pid as i32, libc::SIGTERM);
                }
            }
        });
        true
    }

    /// 실행 상태 (`job_state`): `since`번째 줄부터의 출력.
    pub fn run_state(&self, since: usize) -> Json {
        let job = self.run.lock().unwrap();
        let on = job.running && running(job.pid);
        Json::from_pairs([
            ("running", Json::Bool(on)),
            ("args", job.args.clone().unwrap_or(Json::Null)),
            (
                "started",
                job.started.map(Json::Float).unwrap_or(Json::Null),
            ),
            ("ended", job.ended.map(Json::Float).unwrap_or(Json::Null)),
            (
                "code",
                job.code.map(|c| Json::int(c as i64)).unwrap_or(Json::Null),
            ),
            ("total", Json::int(job.lines.len() as i64)),
            (
                "lines",
                Json::strs(&job.lines[since.min(job.lines.len())..]),
            ),
            ("draft", Json::opt_str(job.draft.clone())),
        ])
    }

    /// 지금 도는 것 (`/api/busy`): 시나리오 실행 · AI · 녹화 — 메뉴 막대와 종료 확인이 써요.
    pub fn busy(&self, recording: bool) -> Json {
        let (run_on, run_args) = {
            let job = self.run.lock().unwrap();
            let on = job.running && running(job.pid);
            (
                on,
                if on {
                    job.args.clone().unwrap_or(Json::Null)
                } else {
                    Json::Null
                },
            )
        };
        let ai = self.ai.lock().unwrap();
        let ai_on = ai.run.as_ref().is_some_and(|r| r.running());
        Json::from_pairs([
            ("run", Json::Bool(run_on)),
            ("runArgs", run_args),
            ("ai", Json::Bool(ai_on)),
            (
                "aiGoal",
                if ai_on {
                    Json::opt_str(ai.goal.clone())
                } else {
                    Json::Null
                },
            ),
            ("record", Json::Bool(recording)),
        ])
    }

    // ─────────────── qakit do · 직접 터치 ───────────────

    /// `qakit do <…>` (라이브 조작). 실행 중이면, 또 AI가 조작 중이면(`dump`는 빼고) 거절해요. → `{code, output}`
    pub fn run_do(&self, args: &[String], timeout: Duration) -> Result<Json, String> {
        if self.run_running() {
            return Err("시나리오 실행 중에는 조작할 수 없습니다".into());
        }
        if args.first().is_some_and(|a| a != "dump") && self.ai_running() {
            return Err("AI QA가 조작하는 중에는 조작할 수 없습니다".into());
        }
        let Ok(_guard) = self.do_lock.try_lock() else {
            return Err("앞선 조작이 끝나지 않았습니다".into());
        };
        let mut cmd = self.qakit();
        cmd.arg("do").args(args).args(&self.build_args);
        let out = run_capture(cmd, timeout)
            .ok_or_else(|| format!("{}초 안에 끝나지 않음", timeout.as_secs()))?;
        Ok(Json::from_pairs([
            ("code", Json::int(out.0 as i64)),
            ("output", Json::str(self.mask(&out.1))),
        ]))
    }

    /// 라이브 화면 손 조작을 직접 터치로 (`run_touch`): 좌표(0~1)를 그대로 눌러요. `body`는 `{kind, x, y, x2, y2, seconds, step}`.
    /// `step`(그 자리 요소의 단계 글)이 오면 탭이 된 뒤 기록해요.
    pub fn touch(&self, body: &Json) -> Result<Json, String> {
        let Some(udid) = self.udid.clone() else {
            return Err("직접 터치는 시뮬레이터만".into());
        };
        if self.run_running() {
            return Err("시나리오 실행 중에는 조작할 수 없습니다".into());
        }
        if self.ai_running() {
            return Err("AI QA가 조작하는 중에는 조작할 수 없습니다".into());
        }
        let t = crate::touch::TouchRequest::from_json(body)?;
        let mark = |k: &str, x: f64, y: f64| crate::save::touch_mark(&self.ws, k, x, y);
        mark(t.mark_kind(), t.pts[0], t.pts[1]);
        let start = Instant::now();
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut slot = loop {
            if let Ok(g) = self.touch.try_lock() {
                break g;
            }
            if Instant::now() > deadline {
                return Err("앞선 터치가 끝나지 않았습니다".into());
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let (good, line) = if self.ws.platform == "android" {
            crate::android::android_touch(&udid, t.kind, &t.pts, t.secs)
                .unwrap_or_else(|e| (false, e.msg))
        } else {
            let Toucher::Ios(helper) = slot
                .get_or_insert_with(|| Toucher::Ios(crate::run::DirectTouch::new(&self.ws, &udid)));
            helper.send(&t.command(), Some(t.secs + 10.0))
        };
        drop(slot);
        if t.kind == "swipe" {
            mark("drag-done", t.pts[2], t.pts[3]);
        } else {
            mark(&format!("{}-done", t.kind), t.pts[0], t.pts[1]);
        }
        if !good {
            return Err(format!("직접 터치 실패: {line}"));
        }
        let step = body
            .get("step")
            .filter(|s| s.truthy())
            .map(Json::py_str)
            .unwrap_or_default();
        let step = py::strip(&step);
        let recorded = !step.is_empty() && step.chars().count() < 500;
        if recorded {
            crate::save::do_log_write(
                &self.ws,
                Json::from_pairs([("step", Json::str(step))]),
                false,
            );
        }
        Ok(Json::from_pairs([
            ("ok", Json::Bool(true)),
            ("ms", Json::int(start.elapsed().as_millis() as i64)),
            ("reply", Json::str(line)),
            ("recorded", Json::Bool(recorded)),
        ]))
    }

    // ─────────────── 초안 · QA 브랜치 ───────────────

    /// 초안 재생 (`/api/draft/verify`).
    pub fn verify_draft(&self, name: &str) -> Result<Json, String> {
        if !scenario_name_ok(name) || !ui_data::draft_path(&self.ws, name).exists() {
            return Err("초안이 없습니다 — 먼저 초안을 만드세요".into());
        }
        self.start_run(&RunRequest::default(), Some(name))
    }

    /// 재생이 통과한 초안만 `scenarios/`로 옮겨요 (`publish_draft`). 재생 뒤 초안이 바뀌었으면 거절해요.
    pub fn publish_draft(&self, name: &str, force: bool) -> Result<Json, String> {
        let f = ui_data::draft_path(&self.ws, name);
        {
            let job = self.run.lock().unwrap();
            let done = job.pid.is_some() && !(job.running && running(job.pid));
            if job.draft.as_deref() != Some(name) || !done || job.code != Some(0) {
                return Err("먼저 이 초안을 재생해서 통과해야 저장할 수 있습니다".into());
            }
            let hash = std::fs::read(&f).ok().map(|b| ui_data::sha1_hex(&b));
            if hash.is_none() || hash != job.draft_hash {
                return Err("재생한 뒤 초안이 바뀌었습니다 — 다시 재생하세요".into());
            }
        }
        let target = self
            .ws
            .root
            .join("scenarios")
            .join(format!("{name}.qa.yml"));
        if target.exists() && !force {
            return Err(format!(
                "이미 있습니다: scenarios/{name}.qa.yml (덮어쓰기를 고르세요)"
            ));
        }
        if let Some(parent) = target.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let text = py::read_text(&f).map_err(|e| e.to_string())?;
        std::fs::write(&target, text).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(&f);
        crate::build::update_readme(&self.ws, true);
        Ok(Json::from_pairs([(
            "saved",
            Json::str(format!("scenarios/{name}.qa.yml")),
        )]))
    }

    /// 기준 브랜치의 새 커밋을 QA 브랜치로 병합 (`/api/worktree/update`, push 안 함). → `{ok, output, status}`
    pub fn worktree_update(&self, base_branch: Option<&str>) -> Result<Json, String> {
        if self.run_running() || self.ai_running() {
            return Err("시나리오 실행·AI QA가 끝난 뒤에 최신화하세요".into());
        }
        let base_branch = base_branch.map(py::strip).filter(|b| !b.is_empty());
        if base_branch.is_some_and(|b| !ui_data::branch_name_ok(b)) {
            return Err("브랜치 이름이 이상합니다".into());
        }
        let mut cmd = self.qakit();
        cmd.arg("worktree-update");
        if let Some(b) = base_branch {
            cmd.args(["--from", b]);
        }
        let (code, out) = run_capture(cmd, Duration::from_secs(180))
            .unwrap_or((-1, "180초 안에 끝나지 않음".into()));
        let status = Workspace::load(&self.ws.root, Some(self.ws.build))
            .map(|w| crate::results::worktree_info(&w, false))
            .unwrap_or(Json::Null);
        Ok(Json::from_pairs([
            ("ok", Json::Bool(code == 0)),
            ("output", Json::str(self.mask(py::strip(&strip_ansi(&out))))),
            ("status", status),
        ]))
    }

    // ─────────────── AI QA · 대화 ───────────────

    /// AI 실행 상태 (`ai_state`): `since`번째 사건부터.
    pub fn ai_state(&self, since: usize) -> Json {
        let ai = self.ai.lock().unwrap();
        let st = ai.run.as_ref().map(|r| r.state());
        let running = ai.run.as_ref().is_some_and(|r| r.running());
        let events = st
            .as_ref()
            .map(|s| s.events.clone())
            .unwrap_or_else(|| ai.events.clone());
        let started = st.as_ref().map(|s| s.started).or(ai.started);
        Json::from_pairs([
            ("running", Json::Bool(running)),
            ("engine", Json::opt_str(ai.engine.clone())),
            ("goal", Json::opt_str(ai.goal.clone())),
            ("started", started.map(Json::Float).unwrap_or(Json::Null)),
            ("mode", Json::opt_str(ai.mode.clone())),
            ("chat", Json::Bool(ai.chat.is_some())),
            ("run", Json::opt_str(ai.kind.clone())),
            (
                "queue",
                Json::List(ai.queue.iter().map(|q| Json::str(&q.message)).collect()),
            ),
            (
                "ended",
                st.as_ref()
                    .and_then(|s| s.ended)
                    .map(Json::Float)
                    .unwrap_or(Json::Null),
            ),
            (
                "code",
                st.as_ref()
                    .and_then(|s| s.code)
                    .map(|c| Json::int(c as i64))
                    .unwrap_or(Json::Null),
            ),
            ("limit", ai.limit.map(Json::int).unwrap_or(Json::Null)),
            (
                "stopped",
                Json::opt_str(st.as_ref().and_then(|s| s.stopped.clone())),
            ),
            (
                "dir",
                ai.dir
                    .as_ref()
                    .and_then(|d| crate::build::results_rel(&self.ws, d))
                    .map(Json::str)
                    .unwrap_or(Json::Null),
            ),
            ("total", Json::int(events.len() as i64)),
            (
                "events",
                Json::List(events[since.min(events.len())..].to_vec()),
            ),
            ("result", st.and_then(|s| s.result).unwrap_or(Json::Null)),
        ])
    }

    /// AI 멈춤 (`ai_stop`). `keep_queue`가 아니면 기다리던 말도 보내지 않아요.
    pub fn ai_stop(&self, why: &str, keep_queue: bool) -> Result<Json, String> {
        let run = {
            let mut ai = self.ai.lock().unwrap();
            let Some(run) = ai.run.clone().filter(|r| r.running()) else {
                return Err("돌고 있는 AI QA가 없음".into());
            };
            if !keep_queue {
                ai.queue.clear();
            }
            run
        };
        run.stop(why);
        run.join();
        Ok(Json::from_pairs([("stopped", Json::Bool(true))]))
    }

    /// 새 대화 (`ai_new_chat`).
    pub fn ai_new_chat(&self) -> Result<Json, String> {
        let mut ai = self.ai.lock().unwrap();
        if ai.run.as_ref().is_some_and(|r| r.running()) {
            return Err("AI가 하는 중에는 새 대화를 열 수 없습니다".into());
        }
        let (engine, mode, kind, limit) =
            (ai.engine.take(), ai.mode.take(), ai.kind.take(), ai.limit);
        *ai = AiJob {
            engine,
            mode,
            kind,
            limit,
            ..AiJob::default()
        };
        Ok(Json::from_pairs([("ok", Json::Bool(true))]))
    }

    fn conversation(
        &self,
        client: &str,
        first: &str,
        force_new: bool,
        direct: bool,
    ) -> Result<(Conversation, bool), String> {
        if !force_new {
            if let Some(c) = self.ai.lock().unwrap().chat.clone() {
                return Ok((c, false));
            }
        }
        let d = self.ws.results_dir.join("ai").join(stamp());
        std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        // 실행 폴더는 대화 내내 같아야 해요 (Claude Code는 세션을 실행 폴더별로 저장해요).
        let c = Conversation {
            id: uuid4(),
            dir: d.clone(),
            session: false,
            cwd: ai::ai_cwd(&self.ws, true),
        };
        let first: String = first.chars().take(200).collect();
        let meta = Json::from_pairs([
            ("client", Json::str(client)),
            ("goal", Json::str(first)),
            ("via", Json::str("qakit ui 대화")),
            ("mode", Json::str("chat")),
            (
                "touch",
                Json::str(if direct { "direct" } else { "xcuitest" }),
            ),
            ("session", Json::str(&c.id)),
            ("started", Json::str(base::iso_now())),
        ]);
        let _ = std::fs::write(d.join("meta.json"), meta.dumps(None));
        Ok((c, true))
    }

    fn conversation_context(&self, conv: &Conversation, limit: usize) -> Option<String> {
        let talk = py::read_text(&conv.dir.join("chat.md")).unwrap_or_default();
        let (steps, from_launch) = crate::save::do_log_read(&self.ws);
        let mut parts = Vec::new();
        if !talk.is_empty() {
            let n = talk.chars().count();
            let tail: String = talk.chars().skip(n.saturating_sub(4000)).collect();
            parts.push(format!("- 지금까지 대화 (뒤쪽):\n{tail}"));
        }
        if !steps.is_empty() {
            let tail = &steps[steps.len().saturating_sub(60)..];
            let lines: Vec<String> = tail.iter().map(|x| format!("  {x}")).collect();
            parts.push(format!(
                "- 지금 기록된 통과 단계{}:\n{}",
                if from_launch {
                    " (마지막 launch부터)"
                } else {
                    ""
                },
                lines.join("\n")
            ));
        }
        let text: String = self.mask(&parts.join("\n")).chars().take(limit).collect();
        (!text.is_empty()).then_some(text)
    }

    #[allow(clippy::too_many_arguments)]
    fn ai_spawn(
        &self,
        cmd: &[String],
        d: &Path,
        engine: &str,
        minutes: i64,
        fresh: Option<(String, String, Option<Conversation>)>,
        user: Option<String>,
        kind: &str,
        goal: Option<String>,
        cwd: PathBuf,
    ) -> Result<(), String> {
        let (events, started) = {
            let ai = self.ai.lock().unwrap();
            match (&fresh, &ai.run) {
                (Some(_), _) => (Vec::new(), None),
                (None, Some(r)) => {
                    let st = r.state();
                    (st.events, Some(st.started))
                }
                (None, None) => (ai.events.clone(), ai.started),
            }
        };
        let me = self.me.clone();
        let goal2 = goal.clone();
        let kind2 = kind.to_string();
        let dir2 = d.to_path_buf();
        let on_end: Box<dyn FnOnce(&ai::AiRunState) + Send> = Box::new(move |st| {
            if let Some(jobs) = me.upgrade() {
                jobs.ai_ended(st, &dir2, &kind2, goal2.as_deref());
            }
        });
        let run = AiRun::spawn(
            cmd,
            d,
            &self.ws,
            AiRunOptions {
                engine: engine.into(),
                minutes: minutes as f64,
                cwd,
                user,
                events,
                started,
            },
            Some(on_end),
        )?;
        let tracked = children::track_group(run.pid);
        let mut ai = self.ai.lock().unwrap();
        ai.tracked = Some(tracked);
        if let Some((g, mode, chat)) = fresh {
            ai.engine = Some(engine.into());
            ai.goal = Some(g);
            ai.mode = Some(mode);
            ai.chat = chat;
            ai.dir = Some(d.to_path_buf());
        }
        ai.run = Some(run);
        ai.limit = Some(minutes * 60);
        ai.kind = Some(kind.into());
        drop(ai);
        self.emit(JobEvent::Ai);
        Ok(())
    }

    /// AI 실행이 끝났을 때: 맡긴 일의 보고서는 다음 말에 붙이고, 기다리던 말을 이어 보내요.
    fn ai_ended(&self, st: &ai::AiRunState, d: &Path, kind: &str, goal: Option<&str>) {
        let text = st
            .result
            .as_ref()
            .and_then(|r| r.get_str("text"))
            .unwrap_or_default()
            .to_string();
        let next = {
            let mut ai = self.ai.lock().unwrap();
            let in_chat = ai.chat.as_ref().is_some_and(|c| c.dir == d);
            if !text.is_empty() && in_chat && kind != "chat" {
                let p = format!(
                    "(참고: 방금 맡긴 일 \"{}\"의 결과 보고서)\n{text}",
                    goal.unwrap_or("")
                );
                ai.pending = Some(p.chars().take(5000).collect());
            }
            ai.tracked = None;
            if !ai.queue.is_empty() && ai.chat.is_some() && st.stopped.is_none() {
                Some(ai.queue.remove(0))
            } else {
                None
            }
        };
        self.emit(JobEvent::Ai);
        if let Some(q) = next {
            let body = Json::from_pairs([
                ("message", Json::str(q.message)),
                ("model", q.model),
                ("effort", q.effort),
            ]);
            if let Err(e) = self.ai_chat(&body) {
                let ai = self.ai.lock().unwrap();
                if let Some(run) = &ai.run {
                    run.push_event(Json::from_pairs([
                        ("kind", Json::str("error")),
                        ("text", Json::str(format!("기다리던 말을 보내지 못함: {e}"))),
                    ]));
                }
            }
        }
    }

    fn claude_ready(&self, engine: &str) -> Result<Json, String> {
        let eng = ai::ai_engines()
            .into_iter()
            .find(|e| e.get_str("id") == Some(engine));
        match eng {
            Some(e) if e.get("ready").is_some_and(Json::truthy) => Ok(e),
            Some(e) => Err(e.get_str("note").unwrap_or("없음").to_string()),
            None => Err("없음".into()),
        }
    }

    /// AI QA 시작 (`ai_start`): 로그인된 claude · codex를 qakit 도구만 허용해 실행해요. 본문은 웹 화면과 같아요.
    pub fn ai_start(&self, body: &Json) -> Result<Json, String> {
        let goal = py::strip(
            &body
                .get("goal")
                .filter(|g| g.truthy())
                .map(Json::py_str)
                .unwrap_or_default(),
        )
        .to_string();
        let engine = body
            .get("engine")
            .filter(|e| e.truthy())
            .map(Json::py_str)
            .unwrap_or_else(|| "claude".into());
        let minutes = int_of(body.get("minutes"), 10).clamp(1, 60);
        let turns = int_of(body.get("turns"), 60).clamp(5, 300);
        if goal.is_empty() || goal.chars().count() > 2000 {
            return Err("목표를 적어 주세요 (2000자 이내)".into());
        }
        let mut mode = if body.get_str("mode") == Some("scenario") {
            "scenario"
        } else {
            "qa"
        };
        let sc_name = body
            .get("name")
            .filter(|n| n.truthy())
            .map(|n| py::strip(&n.py_str()).to_string())
            .filter(|n| !n.is_empty());
        if let Some(n) = &sc_name {
            let ok = n
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && n.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            if !ok {
                return Err(
                    "시나리오 이름은 영문 소문자·숫자·- 만 (예: login-03-empty-password)".into(),
                );
            }
        }
        let sc_tags: Vec<String> = body
            .get("tags")
            .and_then(Json::as_list)
            .map(|l| {
                l.iter()
                    .map(|t| py::strip(&t.py_str()).to_string())
                    .filter(|t| name_ok(t, "_-"))
                    .collect()
            })
            .unwrap_or_default();
        let sc_start = body
            .get("start")
            .filter(|s| s.truthy())
            .map(|s| py::strip(&s.py_str()).to_string())
            .filter(|s| !s.is_empty());
        let mut context = None;
        let from_session = body
            .get("fromSession")
            .filter(|s| s.truthy())
            .map(Json::py_str);
        if let Some(src) = &from_session {
            let ai_root = self.ws.results_dir.join("ai").canonicalize().ok();
            let d = ui_data::ui_safe_dir(&self.ws, src)
                .filter(|d| d.parent().map(Path::to_path_buf) == ai_root);
            let Some(d) = d else {
                return Err("바탕이 될 AI 세션을 찾지 못함".into());
            };
            context = Some(ai::ai_session_context(&self.ws, &d, 6000));
            mode = "scenario";
        }
        if let Some(s) = &sc_start {
            if !self
                .ws
                .root
                .join("steps")
                .join(format!("{s}.qa.yml"))
                .exists()
            {
                return Err(format!("공통 단계가 없습니다: steps/{s}.qa.yml"));
            }
        }
        if self.udid.is_none() {
            return Err("AI QA는 지금 시뮬레이터·에뮬레이터만".into());
        }
        let eng = self
            .claude_ready(&engine)
            .map_err(|note| format!("{engine}: {note}"))?;
        if self.ai_running() {
            return Err("이미 AI QA가 돌고 있습니다".into());
        }
        if self.run_running() {
            return Err("시나리오 실행 중에는 시작할 수 없습니다".into());
        }
        let eng_name = eng.get_str("name").unwrap_or("").to_string();
        let model = body.get("model").filter(|m| m.truthy()).map(Json::py_str);
        let effort = body.get("effort").filter(|m| m.truthy()).map(Json::py_str);
        let app_dir = self.ws.app_dir().map(|p| p.display().to_string());
        let source_on = body.get("readSource") != Some(&Json::Bool(false)) && app_dir.is_some();
        let save = body.get("save").is_some_and(Json::truthy);
        if body.get("inChat").is_some_and(Json::truthy) {
            // 대화 안에서 맡기기 · 시나리오로 남기기: 결과가 대화에 붙고, 다음 말 때 AI가 그 보고서를 알아요.
            if engine != "claude" {
                return Err("대화 안에서는 Claude Code만".into());
            }
            let (conv, new_conv) =
                self.conversation(&eng_name, &goal, false, wants_direct_touch("chat", body))?;
            if mode == "scenario" && context.is_none() {
                context = self.conversation_context(&conv, 6000);
            }
            let direct = wants_direct_touch(mode, body);
            let prompt = if mode == "scenario" {
                ai::ai_scenario_prompt(
                    &goal,
                    minutes,
                    sc_name.as_deref(),
                    &sc_tags,
                    sc_start.as_deref(),
                    if source_on { app_dir.as_deref() } else { None },
                    context.as_deref(),
                )
            } else {
                ai::ai_prompt(&goal, minutes, save, direct)
            };
            let opts = ai::AiOptions {
                read_source: source_on,
                direct,
                chat: None,
                model: model.as_deref(),
                effort: effort.as_deref(),
            };
            let cmd = ai::ai_command("claude", &self.ws, &conv.dir, &prompt, turns, &opts);
            let label = if mode == "scenario" {
                format!("[시나리오로 남기기] {goal}")
            } else {
                format!("[맡김 · {minutes}분] {goal}")
            };
            let fresh = new_conv.then(|| (goal.clone(), "chat".to_string(), Some(conv.clone())));
            self.ai_spawn(
                &cmd,
                &conv.dir,
                "claude",
                minutes,
                fresh,
                Some(label),
                mode,
                Some(goal.clone()),
                conv.cwd.clone(),
            )?;
            return Ok(Json::from_pairs([
                ("started", Json::Bool(true)),
                (
                    "dir",
                    Json::opt_str(crate::build::results_rel(&self.ws, &conv.dir)),
                ),
            ]));
        }
        let d = self.ws.results_dir.join("ai").join(stamp());
        std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
        let read_src = mode == "scenario" && source_on;
        // 파이썬은 `direct`를 정하기 전에 meta.json에 써서 UnboundLocalError로 끝났어요. 여기서는 먼저 정해요.
        let direct = wants_direct_touch(mode, body);
        let mut meta = Json::from_pairs([
            ("client", Json::str(&eng_name)),
            ("goal", Json::str(&goal)),
            ("via", Json::str("qakit ui")),
            ("minutes", Json::int(minutes)),
            ("mode", Json::str(mode)),
            (
                "touch",
                Json::str(if direct { "direct" } else { "xcuitest" }),
            ),
        ]);
        if let Some(n) = &sc_name {
            meta.set("name", Json::str(n));
        }
        if let Some(s) = &from_session {
            meta.set("fromSession", Json::str(s));
        }
        meta.set("turns", Json::int(turns));
        meta.set("started", Json::str(base::iso_now()));
        let _ = std::fs::write(d.join("meta.json"), meta.dumps(None));
        let prompt = if mode == "scenario" {
            ai::ai_scenario_prompt(
                &goal,
                minutes,
                sc_name.as_deref(),
                &sc_tags,
                sc_start.as_deref(),
                if read_src { app_dir.as_deref() } else { None },
                context.as_deref(),
            )
        } else {
            ai::ai_prompt(&goal, minutes, save, direct)
        };
        let opts = ai::AiOptions {
            read_source: read_src,
            direct,
            chat: None,
            model: model.as_deref(),
            effort: effort.as_deref(),
        };
        let cmd = ai::ai_command(&engine, &self.ws, &d, &prompt, turns, &opts);
        let fresh = Some((goal.clone(), mode.to_string(), None));
        self.ai_spawn(
            &cmd,
            &d,
            &engine,
            minutes,
            fresh,
            None,
            mode,
            Some(goal),
            ai::ai_cwd(&self.ws, read_src),
        )?;
        Ok(Json::from_pairs([
            ("started", Json::Bool(true)),
            (
                "dir",
                Json::opt_str(crate::build::results_rel(&self.ws, &d)),
            ),
        ]))
    }

    /// 채팅 (`ai_chat`): 말 한 마디 = AI 한 차례 (Claude Code 세션을 이어 감). `new`면 새 대화예요.
    /// 하는 중에 온 말은 5개까지 줄을 세웠다가 지금 차례가 끝나면 이어서 보내요(`{"queued": n}`). `interrupt`면 지금 일을 멈추고 바로 보내요.
    pub fn ai_chat(&self, body: &Json) -> Result<Json, String> {
        let message = py::strip(
            &body
                .get("message")
                .filter(|m| m.truthy())
                .map(Json::py_str)
                .unwrap_or_default(),
        )
        .to_string();
        if message.is_empty() || message.chars().count() > 4000 {
            return Err("보낼 말을 적어 주세요 (4000자 이내)".into());
        }
        if self.udid.is_none() {
            return Err("AI 채팅은 지금 시뮬레이터·에뮬레이터만".into());
        }
        let eng = self
            .claude_ready("claude")
            .map_err(|note| format!("AI 채팅은 지금 Claude Code만 됩니다 — {note}"))?;
        let interrupt = body.get("interrupt").is_some_and(Json::truthy);
        let busy = self.ai_running();
        if busy && !interrupt {
            let mut ai = self.ai.lock().unwrap();
            if ai.queue.len() >= 5 {
                return Err("기다리는 말이 이미 5개입니다".into());
            }
            ai.queue.push(Queued {
                message,
                model: body.get("model").cloned().unwrap_or(Json::Null),
                effort: body.get("effort").cloned().unwrap_or(Json::Null),
            });
            let n = ai.queue.len();
            drop(ai);
            self.emit(JobEvent::Ai);
            return Ok(Json::from_pairs([("queued", Json::int(n as i64))]));
        }
        if interrupt && busy {
            let _ = self.ai_stop("끼어듦 — 새 말을 바로 보냄", true);
        }
        if self.run_running() {
            return Err("시나리오 실행 중에는 보낼 수 없습니다".into());
        }
        let minutes = int_of(body.get("minutes"), 10).clamp(1, 30);
        let turns = int_of(body.get("turns"), 40).clamp(5, 200);
        let eng_name = eng.get_str("name").unwrap_or("").to_string();
        let (conv, new_conv) = self.conversation(
            &eng_name,
            &message,
            body.get("new").is_some_and(Json::truthy),
            wants_direct_touch("chat", body),
        )?;
        let pending = if new_conv {
            None
        } else {
            self.ai.lock().unwrap().pending.take()
        };
        let prompt = match &pending {
            Some(p) => format!("{p}\n\n(사용자)\n{message}"),
            None => message.clone(),
        };
        let read_src =
            body.get("readSource") != Some(&Json::Bool(false)) && self.ws.app_dir().is_some();
        let model = body.get("model").filter(|m| m.truthy()).map(Json::py_str);
        let effort = body.get("effort").filter(|m| m.truthy()).map(Json::py_str);
        let opts = ai::AiOptions {
            read_source: read_src,
            direct: wants_direct_touch("chat", body),
            chat: Some(ai::AiChat {
                id: &conv.id,
                resume: conv.session,
            }),
            model: model.as_deref(),
            effort: effort.as_deref(),
        };
        let cmd = ai::ai_command("claude", &self.ws, &conv.dir, &prompt, turns, &opts);
        let goal: String = message.chars().take(200).collect();
        let fresh = new_conv.then(|| (goal, "chat".to_string(), Some(conv.clone())));
        self.ai_spawn(
            &cmd,
            &conv.dir,
            "claude",
            minutes,
            fresh,
            Some(message),
            "chat",
            None,
            conv.cwd.clone(),
        )?;
        let resume = conv.session;
        if let Some(c) = self.ai.lock().unwrap().chat.as_mut() {
            c.session = true;
        }
        Ok(Json::from_pairs([
            ("started", Json::Bool(true)),
            (
                "dir",
                Json::opt_str(crate::build::results_rel(&self.ws, &conv.dir)),
            ),
            ("resume", Json::Bool(resume)),
        ]))
    }

    /// 창을 닫을 때: 실행 · AI를 멈추고 터치 도우미를 끝내요 (`cmd_ui`의 `finally`).
    pub fn shutdown(&self) {
        self.stop_run();
        if self.ai_running() {
            let _ = self.ai_stop("qakit ui 종료", false);
        }
        if let Some(Toucher::Ios(mut h)) = self.touch.lock().unwrap().take() {
            h.stop();
        }
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        let pid = self.run.get_mut().unwrap().pid;
        if running(pid) {
            // SAFETY: 우리가 띄운 프로세스 그룹이에요.
            unsafe {
                libc::killpg(pid.unwrap() as i32, libc::SIGINT);
            }
        }
        if let Some(run) = self.ai.get_mut().unwrap().run.take() {
            run.stop("qakit ui 종료");
        }
    }
}

/// 자식을 띄워 stdout 뒤에 stderr를 붙인 글과 종료 코드를 받아요 (`subprocess.run(capture_output=True)`).
/// 시간을 넘기면 끝내고 `None`이에요.
fn run_capture(mut cmd: Command, timeout: Duration) -> Option<(i32, String)> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let _tracked = children::track(child.id());
    let read = |p: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = p {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = read(child.stdout.take().map(|p| Box::new(p) as _));
    let err = read(child.stderr.take().map(|p| Box::new(p) as _));
    let start = Instant::now();
    let status = loop {
        if let Ok(Some(s)) = child.try_wait() {
            break s;
        }
        if start.elapsed() > timeout {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut text = String::from_utf8_lossy(&out.join().unwrap_or_default()).into_owned();
    text.push_str(&String::from_utf8_lossy(&err.join().unwrap_or_default()));
    Some((status.code().unwrap_or(-1), text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_touch_defaults_on_for_qa_and_chat() {
        let body = |s: &str| Json::loads(s).unwrap();
        assert!(wants_direct_touch("qa", &body("{}")));
        assert!(wants_direct_touch("qa", &body(r#"{"directTouch": true}"#)));
        assert!(!wants_direct_touch(
            "qa",
            &body(r#"{"directTouch": false}"#)
        ));
        assert!(!wants_direct_touch(
            "scenario",
            &body(r#"{"directTouch": true}"#)
        ));
        assert!(wants_direct_touch("chat", &body(r#"{"message": "안녕"}"#)));
        assert!(!wants_direct_touch(
            "chat",
            &body(r#"{"directTouch": false}"#)
        ));
    }
}
