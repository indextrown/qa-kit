//! AI 엔진 · AI QA 세션 (`lib/qakit/85_mcp_ai.py`의 AI 부분).
//!
//! qakit은 토큰을 다루지 않고 Claude Code · Codex CLI를 불러요. 그 CLI에 qakit MCP 서버만 쓰게 하고,
//! 활동 기록(`results/ai/<시각>/`)을 읽어 목록 · 상세 · 시나리오 만들기 바탕을 만들어요.

use crate::base::children::FreshSignals;
use std::collections::BTreeSet;
use std::fmt::Display;
use std::path::{Path, PathBuf};

use crate::base::{self, RunOptions, Workspace};
use crate::mcp::{common_step_files, qakit_child_args, read_head};
use crate::mcp_text::{AI_CHAT_SYSTEM, AI_SOURCE_DENY, AI_SOURCE_GUIDE};
use crate::py::{self, Json};
use crate::{build, ui_data};

/// `claude --model` 별칭 (`AI_MODELS["claude"]`). 계정 기본은 빈 값이에요.
pub const AI_MODELS_CLAUDE: [&str; 3] = ["opus", "sonnet", "haiku"];

/// `claude --effort` (`AI_EFFORTS`).
pub const AI_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// 제안 단계로 모으는 도구 (`AI_STEP_TOOLS`).
pub const AI_STEP_TOOLS: [&str; 6] = ["tap", "type_text", "swipe", "wait_for", "expect", "step"];

fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// 바깥 명령 (출력은 stdout+stderr). 띄우지 못하면 빈 출력 · 종료 코드 −1이에요.
fn run_quiet(cmd: &[&str]) -> (i32, String) {
    match base::run(cmd, RunOptions::unchecked()) {
        Ok(out) => (out.code, out.stdout),
        Err(_) => (-1, String::new()),
    }
}

/// UI에서 고를 AI: 설치 · 로그인 상태 (`ai_engines`).
pub fn ai_engines() -> Vec<Json> {
    let mut out = Vec::new();
    match base::which("claude") {
        Some(claude) => {
            let claude = claude.display().to_string();
            let ver = py::strip(&run_quiet(&[&claude, "--version"]).1)
                .split(' ')
                .next()
                .unwrap_or_default()
                .to_string();
            let status = run_quiet(&[&claude, "auth", "status"]).1;
            let auth = Json::loads(if status.is_empty() { "{}" } else { &status })
                .filter(Json::is_dict)
                .unwrap_or_else(Json::dict);
            let logged_in = auth.get_truthy("loggedIn");
            let note = if logged_in {
                format!(
                    "로그인: {}",
                    auth.get("authMethod")
                        .map(Json::py_str)
                        .unwrap_or_else(|| "None".into())
                )
            } else {
                "로그인 필요: 터미널에서 claude 실행 후 /login".into()
            };
            out.push(Json::from_pairs([
                ("id", Json::str("claude")),
                ("name", Json::str("Claude Code")),
                ("version", Json::str(ver)),
                ("ready", Json::Bool(logged_in)),
                ("note", Json::str(note)),
                ("tested", Json::Bool(true)),
            ]));
        }
        None => out.push(Json::from_pairs([
            ("id", Json::str("claude")),
            ("name", Json::str("Claude Code")),
            ("ready", Json::Bool(false)),
            ("note", Json::str("설치 필요 (claude.com/claude-code)")),
            ("tested", Json::Bool(true)),
        ])),
    }
    match base::which("codex") {
        Some(codex) => {
            let codex = codex.display().to_string();
            let ver = py::strip(&run_quiet(&[&codex, "--version"]).1).to_string();
            let (code, status) = run_quiet(&[&codex, "login", "status"]);
            let note = head(py::strip(&status), 80);
            let note = if !note.is_empty() {
                note
            } else if code == 0 {
                "로그인됨".into()
            } else {
                "codex login 필요".into()
            };
            out.push(Json::from_pairs([
                ("id", Json::str("codex")),
                ("name", Json::str("Codex")),
                ("version", Json::str(ver)),
                ("ready", Json::Bool(code == 0)),
                ("note", Json::str(note)),
                ("tested", Json::Bool(false)),
            ]));
        }
        None => out.push(Json::from_pairs([
            ("id", Json::str("codex")),
            ("name", Json::str("Codex")),
            ("ready", Json::Bool(false)),
            ("note", Json::str("설치 필요 (npm i -g @openai/codex)")),
            ("tested", Json::Bool(false)),
        ])),
    }
    out
}

/// 시나리오 만들기 모드 지시 (`ai_scenario_prompt`): 문제 찾기가 아니라 다음부터 AI 없이 매번 통과하는 시나리오를 남겨요.
/// `source`: 앱 소스 폴더(읽기 전용). `context`: 바탕이 될 AI QA 결과(보고서 · 통과 단계).
pub fn ai_scenario_prompt(
    goal: &str,
    minutes: impl Display,
    name: Option<&str>,
    tags: &[String],
    start: Option<&str>,
    source: Option<&str>,
    context: Option<&str>,
) -> String {
    let meta = [
        match name.filter(|n| !n.is_empty()) {
            Some(n) => format!("이름: {n}"),
            None => "이름: 직접 정한다 (화면-번호-내용, 예: login-03-empty-password. list_scenarios로 겹치지 않게)".into(),
        },
        if tags.is_empty() {
            "태그: 알맞게 (없어도 됨)".into()
        } else {
            format!("태그: {}", tags.join(", "))
        },
        match start.filter(|s| !s.is_empty()) {
            Some(s) => format!(
                "시작 공통 단계: {s} — launch 다음에 step 도구로 \"use: {s}\"를 밟는다 (save_scenario에는 start를 주지 않음, 이미 기록됨)"
            ),
            None => "시작 공통 단계: 필요하면 list_common_steps에서 골라 launch 다음 step으로 \"use: <이름>\"".into(),
        },
    ];
    let src = match source.filter(|s| !s.is_empty()) {
        Some(source) => format!(
            "\n앱 소스(읽기만, 고칠 수 없음): {source}\n\
             - Grep·Glob·Read로 해당 화면의 View/ViewController 코드를 찾아 흐름(어떤 버튼이 어디로 가는지)·조건(로그인·빈 목록 등)·요소를 확인한다.\n\
             - 자동 ID는 '타입이름.프로퍼티' (예: LoginView.loginButton), 앱이 직접 붙인 ID는 accessibilityIdentifier(\"…\"). find_ids로 앱 ID 목록에서 찾을 수 있다.\n\
             - 시나리오의 근거는 실제 화면(screen)이다. 소스와 화면이 다르면 화면을 따른다. 소스를 읽는 데 시간을 다 쓰지 말고, 필요한 화면만.\n"
        ),
        None => String::new(),
    };
    let ctx = match context.filter(|c| !c.is_empty()) {
        Some(context) => format!(
            "\n바탕이 될 AI QA 결과 (이미 확인된 흐름 — 이걸 재사용 시나리오로 옮긴다. 확인된 흐름마다 시나리오 하나):\n{context}\n"
        ),
        None => String::new(),
    };
    format!(
        "만들 시나리오: {goal}\n{}\n{src}{ctx}\n\
qakit MCP 도구로 이 흐름의 시나리오(.qa.yml)를 만든다. 문제 찾기가 목적이 아니라, 다음부터 AI 없이 매번 통과하는 시나리오를 남기는 것이 목적이다. qakit 도구 말고 다른 도구는 없다.\n\
1. list_scenarios·list_common_steps로 있는 것을 보고, 비슷한 시나리오 하나를 read_scenario로 읽어 스타일을 맞춘다. 같은 흐름이 이미 있으면 새로 만들지 말고 그 이름을 보고한다.\n\
2. launch로 시작하고 screen으로 화면을 읽으며 흐름을 밟는다. 조작 도구마다 why(왜 하는지 한 줄)를 준다.\n\
3. 대상은 screen에 나온 #ID를 우선 쓴다. 라벨은 바뀌기 쉬우니 ID가 없을 때만. 화면이 바뀌는 tap에는 expect(다음 화면의 핵심 요소)를 붙이고, 마지막에 목표가 이뤄졌는지 expect로 확인한다.\n\
4. 실패하거나 헤맨 단계가 섞였으면 launch부터 다시 깨끗하게 밟는다 (recorded_steps로 확인 — 저장되는 것은 마지막 launch 이후 통과한 단계).\n\
5. save_scenario로 저장한다 — 새로 켠 앱에서 재생해 통과해야 남는다. 실패하면 원인(대신 이 대상? 제안 포함)을 보고 고쳐 launch부터 다시.\n\
6. 앱 데이터를 지우거나 되돌릴 수 없는 일(삭제·탈퇴·결제·게시)은 하지 않는다. 그런 흐름이면 그 직전까지만 만들고 보고한다.\n\
7. 시간은 약 {minutes}분이다.\n\
8. 마지막 답변은 한국어 마크다운으로: 저장한 시나리오 이름·제목, 단계 요약, 확인(expect)한 것, 넣지 못한 것과 이유.",
        meta.join("\n")
    )
}

/// 고치기 모드 지시 (`ai_heal_prompt`): 실패하는 시나리오를 앱이 바뀐 만큼만 고친 초안으로 (원본은 그대로).
/// 확인(expect)을 약하게 해서 통과시키지 않고, 앱 버그로 보이면 고치지 않고 보고해요.
pub fn ai_heal_prompt(name: &str, minutes: impl Display, source: Option<&str>) -> String {
    let src = match source.filter(|s| !s.is_empty()) {
        Some(source) => format!(
            "\n앱 소스(읽기만, 고칠 수 없음): {source} — 바뀐 화면의 View/ViewController에서 새 ID(타입이름.프로퍼티 · accessibilityIdentifier)를 찾을 때만. 근거는 실제 화면(screen)이다.\n"
        ),
        None => String::new(),
    };
    format!(
        "고칠 시나리오: {name}\n{src}\n\
qakit MCP 도구로 실패하는 시나리오 {name}을(를) 고친 초안을 만든다. 앱이 바뀌어 대상(ID·라벨)이나 지나가는 화면이 달라진 만큼만 고친다. qakit 도구 말고 다른 도구는 없다.\n\
1. read_scenario로 {name}을 읽고 run_scenario로 돌려 어디서 왜 실패하는지 본다 (원인·제안·실패 때 화면 구조가 같이 온다). 통과하면 고칠 것이 없다고 보고하고 끝낸다.\n\
2. 실패가 앱 버그(기능이 안 됨·기대한 글이나 화면이 틀림·앱이 죽음)로 보이면 고치지 않는다. launch부터 같은 단계로 재현해 report_issue로 남기고 끝낸다.\n\
3. 확인(expect·wait의 대상)을 지우거나 약하게 바꿔 통과시키지 않는다. 같은 것을 확인하는 새 대상(바뀐 ID 등)으로만 바꾼다.\n\
4. 대상·경로만 바뀐 것이면 launch부터 시나리오 단계를 차례로 밟는다. 맞는 단계는 step 도구로 원래 글 그대로, 깨진 단계만 screen에서 찾은 새 대상으로 (#ID 우선). 새로 생긴 화면(안내·권한 창 등)을 지나야 하면 그 단계를 더한다. 조작마다 why를 준다.\n\
5. 원래 시나리오가 use: <공통 단계>로 시작했으면 launch 다음에 그 단계를 step으로 밟고 propose_fix에 start로 같은 이름을 준다.\n\
6. 끝까지 밟았으면 propose_fix(name: {name}, changes: 전 → 후)로 고친 초안을 남긴다 — 새로 켠 앱에서 재생해 본다. 실패하면 원인을 보고 고쳐 launch부터 다시. save_scenario는 쓰지 않는다 (원본은 사람이 비교한 뒤 바꾼다).\n\
7. 앱 데이터를 지우거나 되돌릴 수 없는 일(삭제·탈퇴·결제·게시)은 하지 않는다.\n\
8. 시간은 약 {minutes}분이다.\n\
9. 마지막 답변은 한국어 마크다운으로: 실패 원인, 바꾼 단계(전 → 후)와 이유, 초안 재생 결과, 앱 버그로 본 것이 있으면 그 보고, 느렸던 단계."
    )
}

/// AI QA 지시 (`ai_prompt`).
pub fn ai_prompt(goal: &str, minutes: impl Display, save: bool, direct: bool) -> String {
    let rule = if save {
        "확인한 정상 경로는 launch부터 다시 깨끗하게 밟은 뒤 save_scenario로 남긴다 (재생 통과해야 저장)."
    } else {
        "시나리오는 저장하지 않는다 (save_scenario 쓰지 않음). 남길 만한 경로는 보고서에 단계로 적는다."
    };
    let direct_rule = if direct {
        "\n7. 누르기는 직접 터치(손가락처럼, 빠름)다. long_press·drag도 같은 방식이고, tap_point(좌표)는 화면 구조에 이름이 없는 곳만. \
         탭 뒤 '화면 변화 없음' 경고가 나오면 expect를 주거나 via: xcuitest로 다시."
    } else {
        ""
    };
    format!(
        "목표: {goal}\n\n\
qakit MCP 도구로 이 앱(시뮬레이터·에뮬레이터)을 직접 QA한다. qakit 도구 말고 다른 도구는 없다.\n\
1. get_testing_guide를 먼저 읽고 그대로 따른다.\n\
2. launch로 시작하고 screen으로 화면을 읽으며 진행한다. 조작 도구마다 why(왜 하는지 한 줄)를 준다.\n\
3. 문제는 launch부터 같은 단계로 재현한 뒤 report_issue로 남긴다. 확실하지 않으면 보고서에 '확인 필요'로만.\n\
4. {rule}\n\
5. 시간은 약 {minutes}분이다. 목표 범위 밖은 하지 않는다.\n\
6. 마지막 답변은 지침의 보고 형식으로, 한국어 마크다운.{direct_rule}"
    )
}

/// AI에게 처음부터 알려 줄 작업공간 사정 (`ai_workspace_context`): 기기 · 빌드 · 앱, 공통 단계, 시나리오, 비밀값 키 이름.
/// 비밀값은 키 이름만 넣어요(값은 절대 넣지 않아요).
pub fn ai_workspace_context(ws: &Workspace) -> String {
    let android = ws.platform == "android";
    let app = if android {
        ws.package.clone()
    } else {
        ws.bundle_id_str()
    };
    let app = if app == "None" { String::new() } else { app };
    let mut first = format!(
        "- {}: {} · 빌드 {}",
        ws.name_str(),
        if android {
            format!("안드로이드 에뮬레이터 {}", ws.emulator)
        } else {
            format!("iOS 시뮬레이터 {}", ws.simulator)
        },
        ws.build.as_str()
    );
    if !app.is_empty() {
        first.push_str(&format!(" · 앱 {app}"));
    }
    first.push_str(if android {
        " · 화면 좌표는 dp"
    } else {
        " · 화면 좌표는 pt"
    });
    let mut lines = vec![
        "## 이 작업공간 (미리 알려 줌 — list_common_steps·list_scenarios를 다시 부르지 않아도 됨)"
            .to_string(),
        first,
    ];
    let mut steps = Vec::new();
    for (name, f) in common_step_files(&ws.root) {
        let head_map = read_head(&f);
        // 파일 맨 위 주석 첫 줄 = 무엇을 하는 단계인가.
        let note = py::read_text(&f)
            .ok()
            .and_then(|t| {
                py::splitlines(&t)
                    .into_iter()
                    .find(|l| !py::strip(l).is_empty())
                    .map(String::from)
            })
            .filter(|l| l.starts_with('#'))
            .map(|l| py::strip(l.trim_start_matches(['#', ' '])).to_string())
            .unwrap_or_default();
        let what = head_map
            .get("name")
            .filter(|n| n.truthy())
            .map(Json::py_str)
            .unwrap_or(note);
        steps.push(format!("  - use: {name} — {}", head(&what, 140)));
    }
    if !steps.is_empty() {
        lines.push(
            "- 공통 단계 (step 도구로 \"use: <이름>\" — 여러 화면을 한 번에 지나감. 맞는 것이 있으면 하나씩 누르지 말고 이것부터):"
                .into(),
        );
        lines.extend(steps);
    }
    let sc = ui_data::ui_scenarios(ws);
    if !sc.is_empty() {
        let names: Vec<String> = sc
            .iter()
            .take(30)
            .map(|x| format!("{}({})", x.name, head(&x.title, 40)))
            .collect();
        let mut line = format!("- 시나리오: {}", names.join(", "));
        if sc.len() > 30 {
            line.push_str(&format!(" 외 {}개", sc.len() - 30));
        }
        lines.push(line);
    }
    let keys: BTreeSet<String> = ws.secrets().into_iter().map(|(k, _)| k).collect();
    if !keys.is_empty() {
        lines.push(format!(
            "- 비밀값 키 (입력은 {{secret:키}}, 값은 묻지도 출력하지도 않음): {}",
            keys.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    // 지난 실행에서 배운 것: 자꾸 느린 단계 · 여러 시나리오가 같이 밟는 앞부분 (없으면 줄도 없어요)
    let slow = crate::insight::slow_steps(ws, 2.0, 6);
    if !slow.is_empty() {
        lines.push(
            "- 자꾸 느린 단계 (최근 통과 실행의 중앙값 — 이 구간에 고정 대기·불필요한 wait를 더하지 말고, \
             고칠 수 있으면 보고서에 '느린 구간'으로 원인을 적는다):"
                .into(),
        );
        lines.extend(slow.iter().map(|s| {
            format!(
                "  - {} · {} — {:.1}초 ({}회)",
                s.scenario,
                head(&s.step, 100),
                s.seconds,
                s.runs
            )
        }));
    }
    let shared = crate::insight::shared_prefixes(ws, 3, 4);
    if !shared.is_empty() {
        lines.push(
            "- 공통 단계 후보 (여러 시나리오가 같은 앞부분을 밟음 — 이 앞부분을 launch부터 밟았으면 \
             save_common_step으로 steps/에 남길 수 있다. 사용자가 시키거나 확인한 경로 저장일 때만):"
                .into(),
        );
        lines.extend(shared.iter().map(|g| {
            format!(
                "  - {} — {} ({}단계)",
                g.scenarios.join(", "),
                head(&g.steps.join(" → "), 160),
                g.steps.len()
            )
        }));
    }
    lines.push(
        "- 조작 도구(tap·swipe·type_text·step)의 결과에 조작 뒤 화면(직전과 달라진 줄)과 확인 줄이 붙어 온다 — \
         그걸로 충분하면 screen을 다시 부르지 않는다."
            .into(),
    );
    if android {
        lines.push(
            "- 앱이 죽거나 멈추거나 네트워크 오류가 의심되면 logs 도구로 로그·크래시를 본다."
                .into(),
        );
    }
    lines.join("\n")
}

/// 채팅창 세션 (`chat`): 세션 uuid와 이어서인지.
pub struct AiChat<'a> {
    pub id: &'a str,
    pub resume: bool,
}

/// [`ai_command`] 선택값.
#[derive(Default)]
pub struct AiOptions<'a> {
    pub read_source: bool,
    pub direct: bool,
    pub chat: Option<AiChat<'a>>,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
}

/// AI CLI 명령 (`ai_command`): qakit 도구만 허용, `read_source`면 앱 소스 읽기(Read · Grep · Glob)도 — 셸 · 수정은 막아요.
/// MCP 설정의 명령은 `kit_dir/bin/qakit`이에요(설치본 경로, D-39). claude면 `d/mcp.json`을 써요.
pub fn ai_command(
    engine: &str,
    ws: &Workspace,
    d: &Path,
    prompt: &str,
    turns: i64,
    opts: &AiOptions,
) -> Vec<String> {
    let command = base::kit_dir()
        .join("bin")
        .join("qakit")
        .display()
        .to_string();
    let mut margs = vec!["-w".to_string(), ws.root.display().to_string()];
    margs.extend(qakit_child_args(ws));
    margs.push("mcp".into());
    let dir = d.display().to_string();
    let mut env = Json::from_pairs([("QAKIT_AI_DIR", Json::str(&dir))]);
    if opts.direct {
        env.set("QAKIT_TOUCH", Json::str("direct"));
    }
    if engine == "claude" {
        let mcp = Json::from_pairs([
            ("command", Json::str(&command)),
            ("args", Json::strs(&margs)),
            ("env", env),
        ]);
        let cfg = d.join("mcp.json");
        let doc = Json::from_pairs([("mcpServers", Json::from_pairs([("qakit", mcp)]))]);
        let _ = std::fs::write(&cfg, doc.dumps(Some(2)));
        let read_source = opts.read_source && ws.app_dir().is_some();
        let mut cmd: Vec<String> = vec![
            base::which("claude")
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "claude".into()),
            "-p".into(),
            prompt.into(),
            "--output-format".into(),
            "stream-json".into(),
            "--verbose".into(),
            "--strict-mcp-config".into(),
            "--mcp-config".into(),
            cfg.display().to_string(),
        ];
        if read_source {
            let secrets = ws
                .secrets_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "None".into());
            let mut deny: Vec<String> = AI_SOURCE_DENY
                .iter()
                .map(|p| format!("Read({p})"))
                .collect();
            deny.push(format!("Read(/{secrets})"));
            deny.push(format!("Read(/{}/**)", ws.root.display()));
            cmd.extend(
                [
                    "--tools",
                    "Read,Grep,Glob",
                    "--allowedTools",
                    "mcp__qakit,Read,Grep,Glob",
                    "--disallowedTools",
                ]
                .map(String::from),
            );
            cmd.push(deny.join(","));
        } else {
            cmd.extend(["--tools", "", "--allowedTools", "mcp__qakit"].map(String::from));
        }
        let mut system = Vec::new();
        if opts.chat.is_some() {
            system.push(AI_CHAT_SYSTEM.to_string());
        }
        system.push(ai_workspace_context(ws));
        if read_source {
            system.push(AI_SOURCE_GUIDE.to_string());
        }
        cmd.extend([
            "--permission-mode".to_string(),
            "dontAsk".into(),
            "--max-turns".into(),
            turns.to_string(),
        ]);
        match &opts.chat {
            Some(chat) if chat.resume => cmd.extend(["--resume".into(), chat.id.to_string()]),
            Some(chat) => cmd.extend(["--session-id".into(), chat.id.to_string()]),
            None => cmd.push("--no-session-persistence".into()),
        }
        cmd.push("--append-system-prompt".into());
        cmd.push(system.join("\n\n"));
        if let Some(m) = opts.model.filter(|m| AI_MODELS_CLAUDE.contains(m)) {
            cmd.extend(["--model".into(), m.to_string()]);
        }
        if let Some(e) = opts.effort.filter(|e| AI_EFFORTS.contains(e)) {
            cmd.extend(["--effort".into(), e.to_string()]);
        }
        return cmd;
    }
    // codex (시험하지 못함): exec + JSON 이벤트, 읽기 전용 샌드박스, MCP는 -c로.
    let toml = |v: Json| v.dumps(None);
    vec![
        base::which("codex")
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "codex".into()),
        "exec".into(),
        "--json".into(),
        "--skip-git-repo-check".into(),
        "-s".into(),
        "read-only".into(),
        "-c".into(),
        format!("mcp_servers.qakit.command={}", toml(Json::str(&command))),
        "-c".into(),
        format!("mcp_servers.qakit.args={}", toml(Json::strs(&margs))),
        "-c".into(),
        format!(
            "mcp_servers.qakit.env={{QAKIT_AI_DIR={}}}",
            toml(Json::str(&dir))
        ),
        prompt.into(),
    ]
}

/// AI CLI를 띄울 폴더 (`ai_cwd`): 소스를 읽게 하면 앱 폴더, 아니면 작업공간이에요.
pub fn ai_cwd(ws: &Workspace, read_source: bool) -> PathBuf {
    match ws.app_dir() {
        Some(app) if read_source => app,
        _ => ws.root.clone(),
    }
}

fn event(kind: &str, text: impl Into<String>) -> Json {
    Json::from_pairs([("kind", Json::str(kind)), ("text", Json::str(text))])
}

/// 에이전트 출력 한 줄(JSON) → 보여 줄 사건들 `[{kind: info|text|tool|result|error, text}]` + 결과 정보 (`ai_events`).
pub fn ai_events(engine: &str, obj: &Json) -> (Vec<Json>, Option<Json>) {
    let mut ev = Vec::new();
    let mut res = None;
    let get = |o: &Json, k: &str| o.get(k).cloned().unwrap_or(Json::Null);
    if engine == "claude" {
        match obj.get_str("type") {
            Some("system") if obj.get_str("subtype") == Some("init") => {
                let mut qakit: Option<Json> = None;
                if let Some(Json::List(servers)) = obj.get("mcp_servers").filter(|s| s.truthy()) {
                    for m in servers {
                        if m.get("name") == Some(&Json::str("qakit")) {
                            qakit = Some(get(m, "status"));
                        }
                    }
                }
                let n = match obj.get("tools").filter(|t| t.truthy()) {
                    Some(Json::List(tools)) => tools
                        .iter()
                        .filter(|x| x.py_str().starts_with("mcp__qakit"))
                        .count(),
                    _ => 0,
                };
                let kind = if qakit.as_ref().and_then(Json::as_str) == Some("connected") {
                    "info"
                } else {
                    "error"
                };
                let status = qakit.map(|s| s.py_str()).unwrap_or_else(|| "없음".into());
                ev.push(event(
                    kind,
                    format!(
                        "시작 · 모델 {} · qakit {status} (도구 {n}개)",
                        get(obj, "model").py_str()
                    ),
                ));
            }
            Some("assistant") => {
                let content = obj
                    .get("message")
                    .filter(|m| m.truthy())
                    .and_then(|m| m.get("content"))
                    .filter(|c| c.truthy());
                for c in content.and_then(Json::as_list).into_iter().flatten() {
                    match c.get_str("type") {
                        Some("text") => {
                            let t = c.get("text").map(Json::py_str).unwrap_or_default();
                            if !py::strip(&t).is_empty() {
                                ev.push(event("text", py::strip(&t)));
                            }
                        }
                        Some("tool_use") => {
                            let mut inp = c
                                .get("input")
                                .filter(|i| i.truthy())
                                .cloned()
                                .unwrap_or_else(Json::dict);
                            let why = inp.remove("why").unwrap_or(Json::Null);
                            let name = c
                                .get("name")
                                .map(Json::py_str)
                                .unwrap_or_default()
                                .replace("mcp__qakit__", "");
                            let args = if inp.truthy() {
                                head(&inp.dumps(None), 160)
                            } else {
                                String::new()
                            };
                            let text = py::strip(&format!("{name} {args}")).to_string();
                            ev.push(Json::from_pairs([
                                ("kind", Json::str("tool")),
                                ("text", Json::str(text)),
                                ("why", why),
                            ]));
                        }
                        _ => {}
                    }
                }
            }
            Some("result") => {
                res = Some(Json::from_pairs([
                    (
                        "text",
                        obj.get("result")
                            .filter(|r| r.truthy())
                            .cloned()
                            .unwrap_or_else(|| Json::str("")),
                    ),
                    ("cost", get(obj, "total_cost_usd")),
                    ("turns", get(obj, "num_turns")),
                    ("error", Json::Bool(obj.get_truthy("is_error"))),
                    ("subtype", get(obj, "subtype")),
                ]));
            }
            _ => {}
        }
        return (ev, res);
    }
    // codex: 알려진 몇 가지 꼴만, 나머지는 건너뛰어요.
    let item = obj
        .get("item")
        .filter(|i| i.truthy())
        .or_else(|| obj.get("msg").filter(|i| i.truthy()))
        .cloned()
        .unwrap_or_else(Json::dict);
    let typ = item
        .get("type")
        .filter(|t| t.truthy())
        .or_else(|| obj.get("type"))
        .cloned()
        .unwrap_or(Json::Null);
    let text = item
        .get("text")
        .filter(|t| t.truthy())
        .or_else(|| item.get("message"))
        .cloned()
        .unwrap_or(Json::Null);
    let typ = typ.as_str().unwrap_or_default();
    if matches!(typ, "agent_message" | "assistant_message") && text.truthy() {
        let t = py::strip(&text.py_str()).to_string();
        ev.push(event("text", &t));
        if obj.get_str("type") == Some("item.completed") {
            res = Some(Json::from_pairs([
                ("text", Json::str(t)),
                ("cost", Json::Null),
                ("turns", Json::Null),
                ("error", Json::Bool(false)),
                ("subtype", Json::Null),
            ]));
        }
    } else if matches!(typ, "mcp_tool_call" | "tool_call") && item.get_truthy("tool") {
        let args = item
            .get("arguments")
            .filter(|a| a.truthy())
            .cloned()
            .unwrap_or_else(Json::dict);
        ev.push(event(
            "tool",
            format!(
                "{} {}",
                item.get("tool").unwrap().py_str(),
                head(&args.dumps(None), 160)
            ),
        ));
    } else if obj.get_str("type") == Some("error") || typ == "error" {
        let message = obj
            .get("message")
            .filter(|m| m.truthy())
            .cloned()
            .unwrap_or(item);
        ev.push(event("error", head(&message.py_str(), 300)));
    }
    (ev, res)
}

fn read_jsonl(path: &Path) -> Vec<Json> {
    py::read_text(path)
        .map(|t| {
            py::splitlines(&t)
                .into_iter()
                .filter_map(Json::loads)
                .collect()
        })
        .unwrap_or_default()
}

/// `datetime.fromisoformat` → (유닉스 초 꼴의 값, 시간대가 있는가). 날짜 · 시각 · 소수 초 · `Z` · `±HH:MM`을 읽어요.
pub(crate) fn parse_iso(text: &str) -> Option<(f64, bool)> {
    let re = py::re_static(
        r"^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2})(?::?(\d{2})(?::?(\d{2})(?:[.,](\d{1,6}))?)?)?(Z|[+-]\d{2}:?\d{2})?)?$",
        "",
    );
    let m = re.captures(text)?;
    let num = |i: usize| m.get(i).map(|g| g.as_str().parse::<i64>().unwrap_or(0));
    let (y, mo, d) = (num(1)?, num(2)?, num(3)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    let (h, mi, s) = (
        num(4).unwrap_or(0),
        num(5).unwrap_or(0),
        num(6).unwrap_or(0),
    );
    if h > 23 || mi > 59 || s > 59 {
        return None;
    }
    let frac = m
        .get(7)
        .map(|g| format!("0.{}", g.as_str()).parse::<f64>().unwrap_or(0.0))
        .unwrap_or(0.0);
    // 날짜 → 일 수 (proleptic Gregorian).
    let (yy, mm) = if mo <= 2 {
        (y - 1, mo + 9)
    } else {
        (y, mo - 3)
    };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe;
    let mut secs = (days * 86400 + h * 3600 + mi * 60 + s) as f64 + frac;
    let aware = m.get(8).is_some();
    if let Some(tz) = m.get(8).map(|g| g.as_str()).filter(|t| *t != "Z") {
        let sign = if tz.starts_with('-') { -1 } else { 1 };
        let digits: String = tz[1..].chars().filter(char::is_ascii_digit).collect();
        let off = digits[..2].parse::<i64>().unwrap_or(0) * 3600
            + digits[2..].parse::<i64>().unwrap_or(0) * 60;
        secs -= (sign * off) as f64;
    }
    Some((secs, aware))
}

/// 두 시각의 차이(초, 반올림) — 하나라도 못 읽거나 시간대가 섞이면 `None`이에요.
fn seconds_between(started: &Json, ended: &Json) -> Option<i64> {
    let (a, aa) = parse_iso(started.as_str()?)?;
    let (b, ba) = parse_iso(ended.as_str()?)?;
    if aa != ba {
        return None;
    }
    Some(py::round_int(b - a))
}

/// `results/ai/<시각>/` → 요약 (목록용) 또는 전체 (상세) (`ai_session_info`).
pub fn ai_session_info(ws: &Workspace, d: &Path, full: bool) -> Json {
    let meta = py::read_text(&d.join("meta.json"))
        .ok()
        .and_then(|t| Json::loads(&t))
        .filter(Json::is_dict)
        .unwrap_or_else(Json::dict);
    let rows = read_jsonl(&d.join("log.jsonl"));
    let issues = read_jsonl(&d.join("issues.jsonl"));
    // 제안 단계: 마지막으로 성공한 launch 이후 통과한 조작 (도구 결과 첫 줄 "단계: <글>").
    let mut steps: Vec<String> = Vec::new();
    let mut from_launch = false;
    let mut saved: Vec<Json> = Vec::new();
    for r in &rows {
        if !r.get_truthy("ok") {
            continue;
        }
        let tool = r.get_str("tool").unwrap_or_default();
        let summary = r.get("summary").map(Json::py_str).unwrap_or_default();
        if tool == "launch" {
            steps.clear();
            from_launch = true;
        } else if AI_STEP_TOOLS.contains(&tool) && summary.starts_with("단계: ") {
            let first = summary.split('\n').next().unwrap_or_default();
            steps.push(first["단계: ".len()..].to_string());
        } else if tool == "save_scenario" {
            saved.push(
                r.get("args")
                    .filter(|a| a.truthy())
                    .and_then(|a| a.get("name"))
                    .cloned()
                    .unwrap_or(Json::Null),
            );
        }
    }
    let report_file = d.join("report.md");
    let report = if report_file.exists() {
        py::read_text(&report_file).ok()
    } else {
        None
    };
    let pick = |key: &str, fallback: Option<&Json>| {
        meta.get(key)
            .filter(|v| v.truthy())
            .cloned()
            .or_else(|| fallback.and_then(|r| r.get("at")).cloned())
            .unwrap_or(Json::Null)
    };
    let started = pick("started", rows.first());
    let ended = pick("ended", rows.last());
    let seconds = seconds_between(&started, &ended)
        .map(Json::int)
        .unwrap_or(Json::Null);
    let or_default = |key: &str, d: &str| {
        meta.get(key)
            .filter(|v| v.truthy())
            .cloned()
            .unwrap_or_else(|| Json::str(d))
    };
    let get = |key: &str| meta.get(key).cloned().unwrap_or(Json::Null);
    let rel = build::results_rel(ws, d)
        .map(Json::str)
        .unwrap_or(Json::Null);
    let name = d
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut info = Json::from_pairs([
        ("dir", rel),
        ("name", Json::str(name)),
        ("goal", get("goal")),
        ("client", get("client")),
        ("mode", or_default("mode", "qa")),
        ("via", or_default("via", "MCP")),
        ("started", started),
        ("ended", ended),
        ("seconds", seconds),
        ("cost", get("cost")),
        ("turns", get("turns_used")),
        ("code", get("code")),
        ("calls", Json::int(rows.len() as i64)),
        (
            "failed",
            Json::int(rows.iter().filter(|r| !r.get_truthy("ok")).count() as i64),
        ),
        ("issues", Json::int(issues.len() as i64)),
        ("report", Json::Bool(report.is_some())),
        ("steps", Json::int(steps.len() as i64)),
        (
            "saved",
            Json::List(saved.into_iter().filter(Json::truthy).collect()),
        ),
    ]);
    if !full {
        return info;
    }
    let engine =
        if get("client").truthy() && get("client").py_str().to_lowercase().contains("codex") {
            "codex"
        } else {
            "claude"
        };
    let events: Vec<Json> = read_jsonl(&d.join("agent.jsonl"))
        .iter()
        .flat_map(|obj| ai_events(engine, obj).0)
        .collect();
    info.set("report", Json::opt_str(report));
    info.set("rows", Json::List(rows));
    info.set("issueList", Json::List(issues));
    info.set("events", Json::List(events));
    info.set("stepList", Json::strs(&steps));
    info.set("fromLaunch", Json::Bool(from_launch));
    info
}

/// AI QA 세션 → 시나리오 만들기에 넘길 바탕 (`ai_session_context`): 목표 · 보고서 · 통과 단계 · 문제. 길면 잘라요.
pub fn ai_session_context(ws: &Workspace, d: &Path, limit: usize) -> String {
    let full = ai_session_info(ws, d, true);
    let goal = full
        .get("goal")
        .filter(|g| g.truthy())
        .map(Json::py_str)
        .unwrap_or_else(|| "(터미널에서 연결한 AI)".into());
    let mut parts = vec![format!("- 그때 목표: {goal}")];
    if let Some(Json::List(steps)) = full.get("stepList").filter(|s| s.truthy()) {
        let lines: Vec<String> = steps.iter().map(|s| format!("  {}", s.py_str())).collect();
        parts.push(format!(
            "- 그때 통과한 단계 (마지막 launch부터):\n{}",
            lines.join("\n")
        ));
    }
    if let Some(Json::List(issues)) = full.get("issueList").filter(|s| s.truthy()) {
        let lines: Vec<String> = issues
            .iter()
            .map(|x| {
                let field = |k: &str| x.get(k).map(Json::py_str).unwrap_or_else(|| "None".into());
                format!("  · {} ({})", field("title"), field("severity"))
            })
            .collect();
        parts.push(format!(
            "- 그때 보고한 문제 (이 흐름은 시나리오에 넣지 않거나, 문제가 고쳐졌는지 확인하는 단계로):\n{}",
            lines.join("\n")
        ));
    }
    if let Some(Json::List(saved)) = full.get("saved").filter(|s| s.truthy()) {
        let names: Vec<String> = saved.iter().map(Json::py_str).collect();
        parts.push(format!("- 이미 저장한 시나리오: {}", names.join(", ")));
    }
    if let Some(report) = full.get("report").filter(|r| r.truthy()) {
        parts.push(format!("- 보고서:\n{}", py::strip(&report.py_str())));
    }
    let mask = base::masker(&ws.secrets());
    head(&mask(&parts.join("\n")), limit)
}

/// `results/ai/` 아래 세션들, 최근 것부터 (`ai_sessions`).
pub fn ai_sessions(ws: &Workspace) -> Vec<Json> {
    let root = ws.results_dir.join("ai");
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs.reverse();
    dirs.iter().map(|d| ai_session_info(ws, d, false)).collect()
}

// ─────────────────────────────── AI 실행 (`ai_spawn`의 읽기 부분) ───────────────────────────────
// 채팅 큐 · pending(맡긴 일 보고서를 다음 말에 붙이기)은 화면 상태라 7단계 UI에서 해요. 끝날 때 `on_end`를 불러요.

use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// AI 실행 하나의 지금 상태 (`aij`의 사건 · 결과 부분).
#[derive(Clone, Debug, Default)]
pub struct AiRunState {
    /// `{kind, t, text, …}` — t는 시작부터 초(소수 한 자리)예요.
    pub events: Vec<Json>,
    /// 마지막 결과 `{text, cost, turns, error, subtype}` (`ai_events`의 결과, 글은 가림).
    pub result: Option<Json>,
    pub started: f64,
    pub ended: Option<f64>,
    pub code: Option<i32>,
    /// 멈춘 까닭 (사용자 · 시간 한도).
    pub stopped: Option<String>,
}

/// [`AiRun::spawn`] 선택값.
pub struct AiRunOptions {
    pub engine: String,
    /// 시간 한도(분). 넘기면 멈춰요.
    pub minutes: f64,
    /// AI CLI를 띄울 폴더 ([`ai_cwd`]).
    pub cwd: PathBuf,
    /// 채팅이면 보낸 말: 사건에 `user`로 넣고, 답은 report.md 대신 chat.md에 이어 붙여요.
    pub user: Option<String>,
    /// 이미 있는 사건 (채팅을 이어 쓸 때). 없으면 새로 시작해요.
    pub events: Vec<Json>,
    pub started: Option<f64>,
}

type OnEnd = Box<dyn FnOnce(&AiRunState) + Send>;

/// AI CLI 하나를 띄워 stream-json을 읽어요 (`ai_spawn`). 줄은 가려서 `agent.jsonl`에 쓰고, 사건으로 모아요.
/// 끝나면 report.md(채팅이면 chat.md)와 meta.json(ended · code · cost · turns_used)을 써요.
pub struct AiRun {
    pub pid: u32,
    pub dir: PathBuf,
    state: Arc<Mutex<AiRunState>>,
    exited: Arc<AtomicBool>,
    reader: Mutex<Option<std::thread::JoinHandle<()>>>,
}

fn minutes_text(m: f64) -> String {
    if m.fract() == 0.0 && m.abs() < 1e15 {
        format!("{}", m as i64)
    } else {
        py::float_repr(m)
    }
}

fn since(started: f64) -> Json {
    Json::Float(((base::unix_now() - started) * 10.0).round() / 10.0)
}

impl AiRun {
    /// 띄우지 못하면 `실행하지 못함: …` 글이에요.
    pub fn spawn(
        cmd: &[String],
        d: &Path,
        ws: &Workspace,
        opts: AiRunOptions,
        on_end: Option<OnEnd>,
    ) -> std::result::Result<Arc<AiRun>, String> {
        use std::os::unix::process::CommandExt;
        let err_file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(d.join("agent.err"))
            .map_err(|e| format!("실행하지 못함: {e}"))?;
        let mut child = std::process::Command::new(&cmd[0])
            .args(&cmd[1..])
            .current_dir(&opts.cwd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(err_file)
            .process_group(0) // 에이전트와 그 아래 MCP 서버까지 한 번에 멈추려고요 (start_new_session).
            .fresh_signals()
            .spawn()
            .map_err(|e| format!("실행하지 못함: {e}"))?;
        let secrets = ws.secrets();
        let mask = base::masker(&secrets);
        let started = opts.started.unwrap_or_else(base::unix_now);
        let mut events = opts.events;
        if let Some(user) = &opts.user {
            events.push(Json::from_pairs([
                ("kind", Json::str("user")),
                ("t", since(started)),
                ("text", Json::str(mask(user))),
            ]));
        }
        let state = Arc::new(Mutex::new(AiRunState {
            events,
            started,
            ..Default::default()
        }));
        let run = Arc::new(AiRun {
            pid: child.id(),
            dir: d.to_path_buf(),
            state: Arc::clone(&state),
            exited: Arc::new(AtomicBool::new(false)),
            reader: Mutex::new(None),
        });
        let stdout = child.stdout.take();
        let dir = d.to_path_buf();
        let engine = opts.engine.clone();
        let user = opts.user.clone();
        let exited = Arc::clone(&run.exited);
        let handle = std::thread::spawn(move || {
            let mut raw = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("agent.jsonl"))
                .ok();
            if let Some(out) = stdout {
                let mut reader = BufReader::new(out);
                let mut buf = Vec::new();
                loop {
                    buf.clear();
                    match reader.read_until(b'\n', &mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    let line = String::from_utf8_lossy(&buf).into_owned();
                    if let Some(f) = raw.as_mut() {
                        let _ = f.write_all(mask(&line).as_bytes());
                        let _ = f.flush();
                    }
                    let Some(obj) = Json::loads(&line) else {
                        continue;
                    };
                    let (ev, res) = ai_events(&engine, &obj);
                    let mut st = state.lock().unwrap();
                    let t = since(st.started);
                    for mut e in ev {
                        let text = mask(&e.get("text").map(Json::py_str).unwrap_or_default());
                        e.set("t", t.clone());
                        e.set("text", Json::str(text));
                        st.events.push(e);
                    }
                    if let Some(mut res) = res {
                        let text = mask(&res.get("text").map(Json::py_str).unwrap_or_default());
                        res.set("text", Json::str(text));
                        st.result = Some(res);
                    }
                }
            }
            let status = child.wait();
            exited.store(true, Ordering::SeqCst);
            let code = status.ok().map(|s| {
                use std::os::unix::process::ExitStatusExt;
                s.code().unwrap_or_else(|| -s.signal().unwrap_or(0))
            });
            let result = {
                let mut st = state.lock().unwrap();
                st.ended = Some(base::unix_now());
                st.code = code;
                if st.result.is_none() {
                    let err = py::read_text_lossy(&dir.join("agent.err")).unwrap_or_default();
                    let err = py::strip(&err);
                    let err: String = err
                        .chars()
                        .skip(err.chars().count().saturating_sub(600))
                        .collect();
                    let text = st.stopped.clone().unwrap_or_else(|| {
                        format!(
                            "보고서 없이 끝남 (종료 코드 {}) {err}",
                            code.map(|c| c.to_string()).unwrap_or_else(|| "None".into())
                        )
                    });
                    let t = since(st.started);
                    st.events.push(Json::from_pairs([
                        ("kind", Json::str("error")),
                        ("t", t),
                        ("text", Json::str(text)),
                    ]));
                }
                st.result.clone()
            };
            let text = result
                .as_ref()
                .and_then(|r| r.get_str("text"))
                .unwrap_or_default();
            if !text.is_empty() {
                match &user {
                    Some(user) => {
                        if let Ok(mut f) = std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(dir.join("chat.md"))
                        {
                            let _ = write!(f, "**나**: {user}\n\n**AI**: {text}\n\n");
                        }
                    }
                    None => {
                        let _ = std::fs::write(dir.join("report.md"), format!("{text}\n"));
                    }
                }
            }
            let meta_file = dir.join("meta.json");
            if let Some(mut meta) = py::read_text(&meta_file)
                .ok()
                .and_then(|t| Json::loads(&t))
                .filter(Json::is_dict)
            {
                let field = |k: &str| {
                    result
                        .as_ref()
                        .and_then(|r| r.get(k))
                        .cloned()
                        .unwrap_or(Json::Null)
                };
                meta.set("ended", Json::str(base::iso_now()));
                meta.set(
                    "code",
                    code.map(|c| Json::int(c as i64)).unwrap_or(Json::Null),
                );
                meta.set("cost", field("cost"));
                meta.set("turns_used", field("turns"));
                let _ = std::fs::write(&meta_file, meta.dumps(None));
            }
            if let Some(on_end) = on_end {
                on_end(&state.lock().unwrap());
            }
        });
        *run.reader.lock().unwrap() = Some(handle);
        // 시간 한도: 넘기면 멈춰요.
        let watch = Arc::clone(&run);
        let limit = Duration::from_secs_f64((opts.minutes * 60.0).max(0.0));
        let minutes = opts.minutes;
        std::thread::spawn(move || {
            let start = Instant::now();
            while start.elapsed() < limit {
                if !watch.running() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            watch.stop(&format!(
                "시간 한도 {}분이 지나 멈춤",
                minutes_text(minutes)
            ));
        });
        Ok(run)
    }

    pub fn running(&self) -> bool {
        !self.exited.load(Ordering::SeqCst)
    }

    pub fn state(&self) -> AiRunState {
        self.state.lock().unwrap().clone()
    }

    /// 멈춰요 (`ai_stop`): 프로세스 그룹에 SIGTERM, 10초 안에 안 끝나면 SIGKILL. 돌고 있지 않으면 `false`예요.
    pub fn stop(&self, why: &str) -> bool {
        if !self.running() {
            return false;
        }
        self.state.lock().unwrap().stopped = Some(why.to_string());
        // SAFETY: 우리가 띄운 프로세스 그룹에 신호를 보내요.
        unsafe {
            libc::killpg(self.pid as i32, libc::SIGTERM);
        }
        let start = Instant::now();
        while self.running() && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(20));
        }
        if self.running() {
            // SAFETY: 위와 같아요.
            unsafe {
                libc::killpg(self.pid as i32, libc::SIGKILL);
            }
        }
        true
    }

    /// 사건 하나를 더해요 (끝난 뒤 기다리던 말을 보내지 못했을 때 등). `t`는 지금 시각이에요.
    pub fn push_event(&self, mut ev: Json) {
        let mut st = self.state.lock().unwrap();
        let t = since(st.started);
        ev.set("t", t);
        st.events.push(ev);
    }

    /// 읽기가 끝날 때까지 기다려요 (보고서 · meta.json까지 쓴 뒤).
    pub fn join(&self) {
        if let Some(h) = self.reader.lock().unwrap().take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_ws(root: &Path) -> Workspace {
        std::fs::write(
            root.join("qakit.yml"),
            "name: demo\napp:\n  bundleId: com.example.demo\nsimulator: iPhone 17\nsecrets: ./secrets.txt\n",
        )
        .unwrap();
        std::fs::write(root.join("secrets.txt"), "PASSWORD=hunter2secret\n").unwrap();
        base::find_workspace(Some(&root.display().to_string())).unwrap()
    }

    fn script(dir: &Path, body: &str) -> String {
        let p = dir.join("fake-claude");
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.display().to_string()
    }

    fn opts(root: &Path, minutes: f64, user: Option<&str>) -> AiRunOptions {
        AiRunOptions {
            engine: "claude".into(),
            minutes,
            cwd: root.to_path_buf(),
            user: user.map(String::from),
            events: Vec::new(),
            started: None,
        }
    }

    #[test]
    fn reads_stream_json_and_writes_report() {
        let root = base::mkdtemp().unwrap();
        let ws = fake_ws(&root);
        let d = root.join("results/ai/s1");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("meta.json"),
            r#"{"goal": "로그인", "started": "2026-12-01T10:00:00"}"#,
        )
        .unwrap();
        let cmd = script(
            &root,
            r##"echo '{"type": "system", "subtype": "init", "model": "m", "mcp_servers": [{"name": "qakit", "status": "connected"}], "tools": ["mcp__qakit__tap"]}'
echo 'not json'
echo '{"type": "assistant", "message": {"content": [{"type": "text", "text": "비번 hunter2secret 입력"}]}}'
echo '{"type": "result", "result": "# 보고서 hunter2secret", "total_cost_usd": 0.1, "num_turns": 3}'"##,
        );
        let ended = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ended);
        let run = AiRun::spawn(
            &[cmd],
            &d,
            &ws,
            opts(&root, 1.0, None),
            Some(Box::new(move |_| flag.store(true, Ordering::SeqCst))),
        )
        .unwrap();
        run.join();
        assert!(!run.running());
        assert!(ended.load(Ordering::SeqCst));
        let st = run.state();
        assert_eq!(st.code, Some(0));
        let texts: Vec<String> = st
            .events
            .iter()
            .map(|e| e.get("text").unwrap().py_str())
            .collect();
        assert_eq!(
            texts,
            [
                "시작 · 모델 m · qakit connected (도구 1개)",
                "비번 ••• 입력"
            ]
        );
        assert_eq!(st.result.unwrap().get_str("text"), Some("# 보고서 •••"));
        assert_eq!(
            py::read_text(&d.join("report.md")).unwrap(),
            "# 보고서 •••\n"
        );
        let raw = py::read_text(&d.join("agent.jsonl")).unwrap();
        assert!(raw.contains("not json\n") && !raw.contains("hunter2secret"));
        let meta = Json::loads(&py::read_text(&d.join("meta.json")).unwrap()).unwrap();
        assert_eq!(meta.get("code"), Some(&Json::int(0)));
        assert_eq!(meta.get("turns_used"), Some(&Json::int(3)));
        assert_eq!(meta.get("cost"), Some(&Json::Float(0.1)));
        assert!(meta.get_str("ended").is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn chat_appends_and_no_result_is_error() {
        let root = base::mkdtemp().unwrap();
        let ws = fake_ws(&root);
        let d = root.join("chat");
        std::fs::create_dir_all(&d).unwrap();
        let cmd = script(&root, "echo '{\"type\": \"result\", \"result\": \"답\"}'");
        let run = AiRun::spawn(
            &[cmd],
            &d,
            &ws,
            opts(&root, 1.0, Some("안녕 hunter2secret")),
            None,
        )
        .unwrap();
        run.join();
        let st = run.state();
        assert_eq!(st.events[0].get_str("kind"), Some("user"));
        assert_eq!(st.events[0].get_str("text"), Some("안녕 •••"));
        assert_eq!(
            py::read_text(&d.join("chat.md")).unwrap(),
            "**나**: 안녕 hunter2secret\n\n**AI**: 답\n\n"
        );
        assert!(!d.join("report.md").exists());

        let cmd = script(&root, "echo 'oops' >&2; exit 3");
        let run = AiRun::spawn(&[cmd], &d, &ws, opts(&root, 1.0, None), None).unwrap();
        run.join();
        let st = run.state();
        assert_eq!(st.code, Some(3));
        assert_eq!(
            st.events.last().unwrap().get_str("text"),
            Some("보고서 없이 끝남 (종료 코드 3) oops")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn time_limit_stops_process_group() {
        let root = base::mkdtemp().unwrap();
        let ws = fake_ws(&root);
        let d = root.join("slow");
        std::fs::create_dir_all(&d).unwrap();
        let cmd = script(&root, "sleep 30 & wait");
        let started = Instant::now();
        let run = AiRun::spawn(&[cmd], &d, &ws, opts(&root, 0.01, None), None).unwrap();
        run.join();
        assert!(started.elapsed() < Duration::from_secs(10));
        let st = run.state();
        assert_eq!(st.stopped.as_deref(), Some("시간 한도 0.01분이 지나 멈춤"));
        assert_eq!(
            st.events.last().unwrap().get_str("text"),
            Some("시간 한도 0.01분이 지나 멈춤")
        );
        assert_eq!(st.code, Some(-15));
        assert!(!run.stop("again"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parse_iso_like_python() {
        assert_eq!(
            seconds_between(
                &Json::str("2026-12-01T10:00:00"),
                &Json::str("2026-12-01T10:05:30")
            ),
            Some(330)
        );
        assert_eq!(
            seconds_between(
                &Json::str("2026-12-01"),
                &Json::str("2026-12-02T00:00:01.6")
            ),
            Some(86402)
        );
        assert_eq!(
            seconds_between(&Json::str("bad"), &Json::str("2026-12-01T10:05:30")),
            None
        );
        assert_eq!(
            seconds_between(
                &Json::str("2026-12-01T10:00:00+09:00"),
                &Json::str("2026-12-01T10:00:00")
            ),
            None
        );
        assert_eq!(
            seconds_between(
                &Json::str("2026-12-01T10:00:00+09:00"),
                &Json::str("2026-12-01T01:00:00Z")
            ),
            Some(0)
        );
    }
}
