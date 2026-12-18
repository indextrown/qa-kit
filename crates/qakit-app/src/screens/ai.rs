//! AI 화면 (R20, 웹 `Ai.tsx` · `AiChat.tsx`): 기기 화면 + 한 대화.
//! 대화(바로 답) · 맡기기(혼자 QA → 보고서) · 시나리오로(확인한 흐름 저장). 지난 대화 · 작업은 아래 목록.
//! codex는 시험하지 못한 경로예요 (엔진 목록에 `tested: false`).

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    canvas, div, prelude::*, px, AnyElement, Bounds, Context, CursorStyle, Entity, EventEmitter,
    Focusable, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point,
    ScrollHandle, SharedString, Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::{h_flex, v_flex, ActiveTheme, Disableable, Icon, IconName, Sizable};
use qakit_core::base::Workspace;
use qakit_core::jobs::{JobEvent, RunRequest};
use qakit_core::py::Json;
use qakit_core::ui_data::{parse_dump, ParsedDump};

use super::ai_activity::AiActivity;
use super::device::{self, amber, sky, tool_bar, tool_btn, tool_sep, Robot};
use super::live::{dump_screen, Device};
use super::model::Handoff;
use super::panels::JobWatch;
use super::pick::{self, Pick};
use super::{card, follow_jobs, lucide, page_header, Nav};
use crate::live::frame::Shown;
use crate::live::select::has_id;
use crate::state::model as app_model;

/// (값, 메뉴 이름, 짧은 이름) — 빈 값은 Claude Code 계정에 정해 둔 것을 따라요.
pub const AI_MODELS: [(&str, &str, &str); 4] = [
    ("", "계정 기본값 (Claude Code 설정을 따름)", "기본 모델"),
    ("opus", "Opus — 가장 꼼꼼함", "Opus"),
    ("sonnet", "Sonnet — 빠르고 저렴", "Sonnet"),
    ("haiku", "Haiku — 가장 빠름", "Haiku"),
];
/// `claude --effort`: 답하기 전에 얼마나 오래 생각하는지.
pub const AI_EFFORTS: [(&str, &str, &str); 6] = [
    ("", "계정 기본값", "기본"),
    ("low", "낮음 — 빠름", "낮음"),
    ("medium", "보통", "보통"),
    ("high", "높음", "높음"),
    ("xhigh", "매우 높음", "매우 높음"),
    ("max", "최대 — 가장 느림", "최대"),
];

fn short_of(opts: &[(&str, &str, &'static str)], v: &str) -> &'static str {
    opts.iter().find(|o| o.0 == v).map_or(opts[0].2, |o| o.2)
}

/// 위쪽 설정 줄에 보이는 한 줄 (모델 · 생각 깊이 · 소스 · 누르는 방식).
pub fn settings_line(s: &crate::state::Settings) -> String {
    format!(
        "{} · 생각 깊이 {} · 앱 소스 {} · {}",
        short_of(&AI_MODELS, &s.ai_model),
        short_of(&AI_EFFORTS, &s.ai_effort),
        if s.ai_read_source {
            "읽음"
        } else {
            "안 읽음"
        },
        if s.ai_direct_touch {
            "직접 터치"
        } else {
            "XCUITest로 누름"
        },
    )
}

fn edit_settings(cx: &mut gpui::App, f: impl FnOnce(&mut crate::state::Settings)) {
    app_model(cx).update(cx, |m, cx| {
        f(&mut m.settings);
        m.settings.save();
        cx.notify();
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatMode {
    Chat,
    Task,
    Scenario,
}

/// 빈 대화에 보이는 예시: (말, 그 말로 누를 것). 누르면 입력칸에 들어가요.
const EXAMPLES: [(&str, ChatMode); 4] = [
    ("지금 화면에 뭐가 보이는지 알려줘", ChatMode::Chat),
    (
        "이메일 칸에 아무것도 안 넣고 로그인을 눌러 봐",
        ChatMode::Chat,
    ),
    (
        "홈에서 설정을 열고 첫 항목 화면이 열리는지",
        ChatMode::Scenario,
    ),
    (
        "로그인 화면 QA: 빈 값, 잘못된 형식, 뒤로 가기까지",
        ChatMode::Task,
    ),
];

fn action_label(m: ChatMode) -> &'static str {
    match m {
        ChatMode::Chat => "보내기",
        ChatMode::Scenario => "시나리오로 남기기",
        ChatMode::Task => "맡기기",
    }
}

/// 사용자 말풍선 앞의 `[시나리오로 남기기] …` · `[맡김 · 10분] …` → (꼬리표, 말).
pub fn split_tag(text: &str) -> (Option<&str>, &str) {
    if let Some(rest) = text.strip_prefix('[') {
        if let Some(i) = rest.find("] ") {
            return (Some(&rest[..i]), &rest[i + 2..]);
        }
    }
    (None, text)
}

/// 대화에 그릴 것: 말 하나 또는 연달아 나온 도구 호출 묶음 (`group`).
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Ev(Json),
    Tools(Vec<Json>),
}

/// 대화 안에 연달아 나온 도구 호출은 한 묶음으로 접어요 (맡기기는 도구를 수십 번 불러요).
pub fn group(evs: &[Json]) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    for e in evs {
        let kind = e.get_str("kind").unwrap_or_default();
        if kind == "info" || kind == "result" {
            continue;
        }
        if kind == "tool" {
            if let Some(Item::Tools(t)) = out.last_mut() {
                t.push(e.clone());
                continue;
            }
            out.push(Item::Tools(vec![e.clone()]));
        } else {
            out.push(Item::Ev(e.clone()));
        }
    }
    out
}

/// 맡기기 · 시나리오로 요청 본문 (`/api/ai/start`).
pub fn start_body(
    mode: ChatMode,
    text: &str,
    s: &crate::state::Settings,
    name: &str,
    start: &str,
) -> Json {
    let common = |mut v: Vec<(&str, Json)>| {
        v.push((
            "model",
            Json::opt_str(Some(s.ai_model.clone()).filter(|m| !m.is_empty())),
        ));
        v.push((
            "effort",
            Json::opt_str(Some(s.ai_effort.clone()).filter(|m| !m.is_empty())),
        ));
        v.push(("readSource", Json::Bool(s.ai_read_source)));
        Json::from_pairs(v)
    };
    match mode {
        ChatMode::Chat => common(vec![
            ("message", Json::str(text)),
            ("interrupt", Json::Bool(false)),
            ("directTouch", Json::Bool(s.ai_direct_touch)),
        ]),
        ChatMode::Task => common(vec![
            ("goal", Json::str(text)),
            ("mode", Json::str("qa")),
            ("minutes", Json::int(s.ai_minutes)),
            ("turns", Json::int(80)),
            ("save", Json::Bool(s.ai_save)),
            // 끄면 XCUITest로 눌러요 (느리지만 실행기와 같은 길, 길게 누르기 · 끌기 · 좌표 누르기 도구는 빠짐)
            ("directTouch", Json::Bool(s.ai_direct_touch)),
            ("inChat", Json::Bool(true)),
        ]),
        ChatMode::Scenario => common(vec![
            (
                "goal",
                Json::str(if text.is_empty() {
                    "지금까지 대화에서 확인한 흐름"
                } else {
                    text
                }),
            ),
            ("mode", Json::str("scenario")),
            // AI로 만든 시나리오는 `ai` 태그를 달고 저장해요 (시나리오 목록의 만든 방법).
            ("tags", Json::List(vec![Json::str(super::model::TAG_AI)])),
            ("minutes", Json::int(s.ai_minutes)),
            ("turns", Json::int(80)),
            ("inChat", Json::Bool(true)),
            (
                "name",
                Json::opt_str(Some(name.trim().to_string()).filter(|n| !n.is_empty())),
            ),
            (
                "start",
                Json::opt_str(Some(start.to_string()).filter(|n| !n.is_empty())),
            ),
        ]),
    }
}

fn f64_of(v: Option<&Json>) -> Option<f64> {
    match v {
        Some(Json::Float(f)) => Some(*f),
        Some(Json::Int(s)) => s.parse().ok(),
        _ => None,
    }
}

pub fn ai_when(iso: Option<&str>) -> String {
    iso.and_then(|s| s.get(5..16))
        .map(|s| s.replace('T', " "))
        .unwrap_or_default()
}

pub fn ai_secs(s: Option<f64>) -> String {
    match s {
        None => String::new(),
        Some(s) if s >= 60. => format!("{}분 {}초", (s / 60.).floor() as i64, (s % 60.) as i64),
        Some(s) => format!("{}초", s as i64),
    }
}

// ─────────────────────────────── 대화 ───────────────────────────────

/// 말풍선 안의 고른 요소 (보낸 글의 덩어리를 뗀 칩 이름들).
fn sent_picks(chips: Vec<String>, fg: gpui::Hsla) -> gpui::Div {
    v_flex()
        .gap_0p5()
        .children(chips.into_iter().enumerate().map(move |(i, c)| {
            h_flex()
                .gap_1()
                .text_xs()
                .text_color(fg)
                .child(lucide("square-mouse-pointer").xsmall())
                .child(format!("{} {c}", i + 1))
        }))
}

pub struct AiChat {
    ws: Workspace,
    watch: Option<Entity<JobWatch>>,
    events: Vec<Json>,
    job: Json,
    since: usize,
    started: Option<f64>,
    /// 들어온 길이 권하는 동작 (새 시나리오 → AI로 기록이면 시나리오로 남기기). Enter는 늘 대화예요.
    focus: ChatMode,
    input: Entity<InputState>,
    error: Option<String>,
    sending: bool,
    saved: Vec<String>,
    was_running: bool,
    scroll: ScrollHandle,
    open_tools: HashMap<usize, bool>,
    engine_note: Option<String>,
    polling: bool,
    /// 기기 화면에서 고른 요소 — 다음에 보내는 말에 붙어요 (`pick::compose`).
    picks: Vec<Pick>,
}

impl EventEmitter<Nav> for AiChat {}

/// 입력 줄의 「요소 고르기」: 기기 칸이 레이어를 켜고 고를 수 있게 해요.
pub struct PickReq;
impl EventEmitter<PickReq> for AiChat {}

impl AiChat {
    pub fn new(ws: Workspace, window: &mut Window, cx: &mut Context<Self>) -> AiChat {
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder("AI에게 말하기 — Enter로 보내요"));
        cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.send(ChatMode::Chat, false, window, cx);
            }
            cx.notify();
        })
        .detach();
        // Claude Code가 준비됐는지 (로그인) — 없으면 알려 줘요.
        let task = cx
            .background_executor()
            .spawn(async { qakit_core::ai::ai_engines() });
        cx.spawn(async move |this, cx| {
            let engines = task.await;
            let _ = this.update(cx, |this, cx| {
                let claude = engines.iter().find(|e| e.get_str("id") == Some("claude"));
                this.engine_note = claude
                    .filter(|e| !e.get("ready").is_some_and(Json::truthy))
                    .map(|e| {
                        e.get_str("note")
                            .unwrap_or("Claude Code가 없습니다")
                            .to_string()
                    });
                cx.notify();
            });
        })
        .detach();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                break;
            }
        })
        .detach();
        AiChat {
            ws,
            watch: None,
            events: Vec::new(),
            job: Json::Null,
            since: 0,
            started: None,
            focus: ChatMode::Chat,
            input,
            error: None,
            sending: false,
            saved: Vec::new(),
            was_running: false,
            scroll: ScrollHandle::new(),
            open_tools: HashMap::new(),
            engine_note: None,
            polling: false,
            picks: Vec::new(),
        }
    }

    pub fn picks(&self) -> &[Pick] {
        &self.picks
    }

    /// 고른 요소를 붙여요. 이미 붙어 있으면 떼요. 붙이면 입력칸에 커서를 둬 바로 말을 적게 해요.
    pub fn toggle_pick(&mut self, p: Pick, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.picks.iter().position(|q| q.el == p.el) {
            self.picks.remove(i);
        } else if self.picks.len() >= pick::MAX_PICKS {
            self.error = Some(format!(
                "요소는 한 말에 {}개까지 붙일 수 있습니다",
                pick::MAX_PICKS
            ));
        } else {
            self.picks.push(p);
            let fh = self.input.read(cx).focus_handle(cx);
            window.focus(&fh, cx);
        }
        cx.notify();
    }

    fn unpick(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.picks.len() {
            self.picks.remove(i);
        }
        cx.notify();
    }

    pub fn set_watch(&mut self, watch: Entity<JobWatch>, cx: &mut Context<Self>) {
        let rx = watch.read(cx).jobs.subscribe();
        self.watch = Some(watch);
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            follow_jobs(rx, weak, cx, |this: &mut AiChat, ev, cx| {
                if matches!(ev, JobEvent::Ai) {
                    this.poll(cx);
                }
            })
            .await
        })
        .detach();
        self.poll(cx);
    }

    /// 다른 화면(커버리지 · 시나리오)에서 넘긴 모드 · 글.
    pub fn take_handoff(&mut self, h: Handoff, window: &mut Window, cx: &mut Context<Self>) {
        self.focus = match h.mode {
            "scenario" => ChatMode::Scenario,
            "chat" => ChatMode::Chat,
            _ => ChatMode::Task,
        };
        if h.mode != "scenario" && h.save {
            app_model(cx).update(cx, |m, cx| {
                m.settings.ai_save = true;
                m.settings.save();
                cx.notify();
            });
        }
        self.input
            .update(cx, |s, cx| s.set_value(h.text.clone(), window, cx));
        cx.notify();
    }

    fn running(&self) -> bool {
        self.job.get("running").is_some_and(Json::truthy)
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        // 따로 돈 것도 보이게 (도는 중이면 1초, 아니면 3초마다).
        let every = if self.running() { 1 } else { 3 };
        if (qakit_core::base::unix_now() as u64).is_multiple_of(every) {
            self.poll(cx);
        }
        if self.running() {
            cx.notify();
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        let Some(w) = &self.watch else { return };
        if self.polling {
            return;
        }
        self.polling = true;
        let jobs = w.read(cx).jobs.clone();
        let since = self.since;
        let task = cx
            .background_executor()
            .spawn(async move { jobs.ai_state(since) });
        cx.spawn(async move |this, cx| {
            let st = task.await;
            let _ = this.update(cx, |this, cx| {
                this.polling = false;
                this.apply(st, cx);
            });
        })
        .detach();
    }

    fn apply(&mut self, st: Json, cx: &mut Context<Self>) {
        let started = f64_of(st.get("started"));
        let evs: Vec<Json> = st
            .get("events")
            .and_then(Json::as_list)
            .cloned()
            .unwrap_or_default();
        let grew = !evs.is_empty();
        if started != self.started {
            self.started = started;
            self.events = evs;
            self.saved.clear();
            self.open_tools.clear();
        } else {
            self.events.extend(evs);
        }
        self.since = f64_of(st.get("total"))
            .map(|t| t as usize)
            .unwrap_or(self.events.len());
        let running = st.get("running").is_some_and(Json::truthy);
        // 시나리오로 남기기가 끝나면 저장된 시나리오.
        if self.was_running && !running && st.get_str("run") == Some("scenario") {
            if let Some(dir) = st.get_str("dir").map(String::from) {
                let ws = self.ws.clone();
                let task = cx.background_executor().spawn(async move {
                    let d = ws.results_dir.join(&dir);
                    qakit_core::ai::ai_session_info(&ws, &d, false)
                });
                cx.spawn(async move |this, cx| {
                    let info = task.await;
                    let _ = this.update(cx, |this, cx| {
                        this.saved = info
                            .get("saved")
                            .and_then(Json::as_list)
                            .map(|l| l.iter().map(Json::py_str).collect())
                            .unwrap_or_default();
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        if grew || running != self.was_running {
            self.scroll.scroll_to_bottom();
        }
        self.was_running = running;
        let mut job = st;
        job.set("events", Json::List(Vec::new()));
        self.job = job;
        cx.notify();
    }

    /// `mode`: 대화(Enter · 보내기) · 시나리오로 남기기 · 맡기기 — 모두 같은 대화에 쌓여요.
    fn send(
        &mut self,
        mode: ChatMode,
        interrupt: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(w) = &self.watch else {
            self.error = Some("기기를 준비한 뒤에 보낼 수 있습니다".into());
            cx.notify();
            return;
        };
        let said = self.input.read(cx).value().trim().to_string();
        let running = self.running();
        let can_queue = running && mode == ChatMode::Chat;
        let need_text = match mode {
            ChatMode::Scenario => self.events.is_empty(),
            ChatMode::Chat => self.picks.is_empty(),
            ChatMode::Task => true,
        };
        if self.sending || (running && !can_queue) || (said.is_empty() && need_text) {
            if said.is_empty() && mode == ChatMode::Task {
                self.error = Some("맡길 일을 입력칸에 적고 「맡기기」를 누르세요".into());
                cx.notify();
            }
            return;
        }
        // 고른 요소는 말 뒤에 붙여요. 말이 비면 모드에 맞는 말을 대신 써요.
        let lead = match mode {
            ChatMode::Chat => "고른 요소를 봐 주세요",
            ChatMode::Scenario => "지금까지 대화에서 확인한 흐름",
            ChatMode::Task => "",
        };
        let text = pick::compose(&said, &self.picks, lead);
        let limit = if mode == ChatMode::Chat { 4000 } else { 2000 };
        let n = text.chars().count();
        if !self.picks.is_empty() && n > limit {
            self.error = Some(format!(
                "고른 요소까지 합쳐 {n}자라 깁니다 ({limit}자까지) — 말을 줄이거나 요소를 빼 주세요"
            ));
            cx.notify();
            return;
        }
        let s = app_model(cx).read(cx).settings.clone();
        let mut body = start_body(mode, &text, &s, "", "");
        if mode == ChatMode::Chat {
            body.set("interrupt", Json::Bool(interrupt));
        }
        let jobs = w.read(cx).jobs.clone();
        self.sending = true;
        self.error = None;
        let task = cx.background_executor().spawn(async move {
            if mode == ChatMode::Chat {
                jobs.ai_chat(&body)
            } else {
                jobs.ai_start(&body)
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.sending = false;
                match r {
                    Ok(_) => {
                        this.input.update(cx, |s, cx| s.set_value("", window, cx));
                        this.picks.clear();
                        this.focus = ChatMode::Chat;
                        this.poll(cx);
                    }
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        let Some(w) = &self.watch else { return };
        let jobs = w.read(cx).jobs.clone();
        let task = cx
            .background_executor()
            .spawn(async move { jobs.ai_stop("멈춤 (사용자)", false) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(e) = r {
                    this.error = Some(e);
                }
                this.poll(cx);
            });
        })
        .detach();
    }

    fn new_chat(&mut self, cx: &mut Context<Self>) {
        let Some(w) = &self.watch else { return };
        let jobs = w.read(cx).jobs.clone();
        let task = cx
            .background_executor()
            .spawn(async move { jobs.ai_new_chat() });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                match r {
                    Ok(_) => {
                        this.events.clear();
                        this.saved.clear();
                    }
                    Err(e) => this.error = Some(e),
                }
                this.poll(cx);
            });
        })
        .detach();
    }

    fn run_saved(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(w) = &self.watch else { return };
        let jobs = w.read(cx).jobs.clone();
        let req = RunRequest {
            scenarios: vec![Json::str(name)],
            tags: Vec::new(),
            options: Json::from_pairs([
                ("reuse", Json::Bool(false)),
                ("precheck", Json::Bool(false)),
            ]),
        };
        let task = cx
            .background_executor()
            .spawn(async move { jobs.start_run(&req, None) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| match r {
                Ok(_) => cx.emit(Nav::Scenarios),
                Err(e) => {
                    this.error = Some(e);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

impl Render for AiChat {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let s = app_model(cx).read(cx).settings.clone();
        let running = self.running();
        let busy = running || self.sending;
        let can_queue = running;
        let items = group(&self.events);
        let n_items = items.len();
        let text_empty = self.input.read(cx).value().trim().is_empty();
        let started = f64_of(self.job.get("started")).unwrap_or(0.);
        let elapsed = if running {
            (qakit_core::base::unix_now() - started).max(0.) as i64
        } else {
            0
        };
        let run_kind = self.job.get_str("run").unwrap_or_default().to_string();
        let run_label = match run_kind.as_str() {
            "qa" => "맡긴 일 하는 중",
            "scenario" => "시나리오 만드는 중",
            _ => "AI가 하는 중",
        };
        let limit = f64_of(self.job.get("limit"));
        let queue: Vec<String> = self
            .job
            .get("queue")
            .and_then(Json::as_list)
            .map(|l| l.iter().map(Json::py_str).collect())
            .unwrap_or_default();
        let cost = self.job.get("result").and_then(|r| f64_of(r.get("cost")));
        let dir = self.job.get_str("dir").map(String::from);
        let chat_file = (self.job.get("chat").is_some_and(Json::truthy))
            .then(|| dir.clone())
            .flatten();
        let ws_results = self.ws.results_dir.clone();
        let bubble_user = |text: String, chips: Vec<String>| {
            h_flex().justify_end().child(
                v_flex()
                    .max_w(px(360.))
                    .gap_1()
                    .px_3()
                    .py_2()
                    .rounded_2xl()
                    .text_sm()
                    .bg(t.primary)
                    .text_color(t.primary_foreground)
                    .child(SharedString::from(text))
                    .when(!chips.is_empty(), |v| {
                        v.child(sent_picks(chips, t.primary_foreground.opacity(0.85)))
                    }),
            )
        };
        let list = v_flex()
            .id("ai-chat-list")
            .track_scroll(&self.scroll)
            .min_h(px(360.))
            .max_h(px(600.))
            .overflow_y_scroll()
            .px_4()
            .py_4()
            .gap_3()
            .text_sm()
            .when(items.is_empty(), |v| {
                let tag = |m: ChatMode| {
                    let (fg, bg) = match m {
                        ChatMode::Chat => (t.muted_foreground, t.muted),
                        ChatMode::Scenario => (t.success, t.success.opacity(0.12)),
                        ChatMode::Task => (t.warning, t.warning.opacity(0.15)),
                    };
                    div()
                        .flex_shrink_0()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .text_xs()
                        .text_color(fg)
                        .bg(bg)
                        .child(action_label(m))
                };
                let how = |icon: &'static str, title: &'static str, body: &'static str| {
                    h_flex()
                        .gap_3()
                        .items_start()
                        .child(
                            div()
                                .size(px(28.))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(t.muted)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(lucide(icon).small().text_color(t.muted_foreground)),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(title))
                                .child(div().text_xs().text_color(t.muted_foreground).child(body)),
                        )
                };
                v.child(
                    v_flex()
                        .py_2()
                        .gap_5()
                        .child(
                            v_flex()
                                .gap_3()
                                .child(how(
                                    "message-square",
                                    "말로 시켜 보기",
                                    "입력하고 Enter. AI가 지금 화면을 읽고 눌러 본 뒤 답해요. 대화는 이어져요.",
                                ))
                                .child(how(
                                    "file-check",
                                    "시나리오로 남기기",
                                    "확인한 흐름을 저장해요. 입력칸이 비어 있으면 지금까지 대화에서 확인한 흐름, 적으면 그 흐름. 새로 켠 앱에서 재생이 통과해야 저장돼요(ai 태그).",
                                ))
                                .child(how(
                                    "clipboard-list",
                                    "맡기기 — 오래 걸리는 탐색 QA",
                                    "확인할 것을 적고 「맡기기」. 정한 시간 동안 AI가 혼자 돌아보고 보고서를 이 대화에 붙여요.",
                                )),
                        )
                        .child(
                            v_flex()
                                .gap_2()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.muted_foreground)
                                        .child("예시 — 누르면 입력칸에 들어가요"),
                                )
                                .children(EXAMPLES.iter().enumerate().map(|(i, (x, m))| {
                                    let (x, m) = (*x, *m);
                                    let hover = t.muted;
                                    h_flex()
                                        .id(("ai-ex", i))
                                        .gap_2()
                                        .px_3()
                                        .py_2()
                                        .rounded_lg()
                                        .border_1()
                                        .border_color(t.border)
                                        .text_sm()
                                        .cursor_pointer()
                                        .hover(move |d| d.bg(hover))
                                        .child(div().flex_1().child(x))
                                        .child(tag(m))
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            this.focus = m;
                                            this.input.update(cx, |s, cx| s.set_value(x, w, cx));
                                            cx.notify();
                                        }))
                                })),
                        ),
                )
            })
            .children(items.into_iter().enumerate().map(|(i, it)| match it {
                Item::Tools(tools) => {
                    let default_open = running && i + 1 == n_items;
                    let open = *self.open_tools.get(&i).unwrap_or(&default_open);
                    let last_why = tools
                        .last()
                        .and_then(|e| e.get_str("why"))
                        .map(String::from);
                    v_flex()
                        .pl_1()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child(
                            h_flex()
                                .id(("ai-tools", i))
                                .gap_1()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_tools.insert(i, !open);
                                    cx.notify();
                                }))
                                .child(
                                    Icon::new(if open {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .xsmall(),
                                )
                                .child(lucide("wrench").xsmall())
                                .child(format!(
                                    "도구 {}번{}",
                                    tools.len(),
                                    match (&last_why, open) {
                                        (Some(w), false) => format!(" — {w}"),
                                        _ => String::new(),
                                    }
                                )),
                        )
                        .when(open, |v| {
                            v.child(
                                v_flex()
                                    .ml_4()
                                    .mt_1()
                                    .gap_1()
                                    .pl_2()
                                    .border_l_1()
                                    .border_color(t.border)
                                    .children(tools.iter().map(|e| {
                                        v_flex()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .font_family(t.mono_font_family.clone())
                                                    .child(
                                                        e.get_str("text")
                                                            .unwrap_or_default()
                                                            .to_string(),
                                                    ),
                                            )
                                            .when_some(
                                                e.get_str("why").map(String::from),
                                                |v, w| v.child(format!("— {w}")),
                                            )
                                    })),
                            )
                        })
                        .into_any_element()
                }
                Item::Ev(e) => {
                    let text = e.get_str("text").unwrap_or_default().to_string();
                    match e.get_str("kind").unwrap_or_default() {
                        "user" => {
                            let (said, chips) = pick::split(&text);
                            match split_tag(said) {
                            (Some(tag), body) => {
                                let scenario = tag.starts_with("시나리오");
                                let c = if scenario { t.success } else { t.warning };
                                h_flex()
                                    .justify_end()
                                    .child(
                                        v_flex()
                                            .max_w(px(420.))
                                            .gap_1()
                                            .px_3()
                                            .py_2()
                                            .rounded_2xl()
                                            .bg(c.opacity(0.1))
                                            .border_1()
                                            .border_color(c.opacity(0.3))
                                            .child(
                                                h_flex()
                                                    .gap_1()
                                                    .text_xs()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(c)
                                                    .child(
                                                        lucide(if scenario {
                                                            "file-check"
                                                        } else {
                                                            "clipboard-list"
                                                        })
                                                        .xsmall(),
                                                    )
                                                    .child(tag.to_string()),
                                            )
                                            .child(div().text_sm().child(body.to_string()))
                                            .when(!chips.is_empty(), |v| {
                                                v.child(sent_picks(chips, c))
                                            }),
                                    )
                                    .into_any_element()
                            }
                            (None, said) => bubble_user(said.to_string(), chips).into_any_element(),
                            }
                        }
                        "text" => div()
                            .max_w(px(520.))
                            .px_3()
                            .py_2()
                            .rounded_2xl()
                            .bg(t.muted)
                            .child(
                                gpui_component::text::TextView::markdown(("ai-md", i), text)
                                    .text_sm(),
                            )
                            .into_any_element(),
                        "error" => h_flex()
                            .gap_1p5()
                            .items_start()
                            .text_xs()
                            .text_color(t.danger)
                            .child(Icon::new(IconName::CircleX).xsmall())
                            .child(SharedString::from(text))
                            .into_any_element(),
                        _ => div().into_any_element(),
                    }
                }
            }))
            .children(queue.into_iter().map(|q| {
                let (said, chips) = pick::split(&q);
                let said = said.to_string();
                h_flex().justify_end().child(
                    v_flex()
                        .max_w(px(360.))
                        .px_3()
                        .py_2()
                        .rounded_2xl()
                        .bg(t.primary.opacity(0.4))
                        .text_color(t.primary_foreground)
                        .child(SharedString::from(said))
                        .when(!chips.is_empty(), |v| {
                            v.child(sent_picks(chips, t.primary_foreground.opacity(0.85)))
                        })
                        .child(
                            div()
                                .text_size(px(10.5))
                                .opacity(0.8)
                                .child("대기 중 — 지금 일이 끝나면 보냄"),
                        ),
                )
            }))
            .when(running, |v| {
                v.child(
                    h_flex()
                        .gap_1p5()
                        .pl_1()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child(lucide("loader-circle").xsmall())
                        .child(format!(
                            "{run_label}{}",
                            match limit {
                                Some(l) if run_kind != "chat" => format!(
                                    " · {}:{:02} / {}분",
                                    elapsed / 60,
                                    elapsed % 60,
                                    (l / 60.) as i64
                                ),
                                _ => String::new(),
                            }
                        )),
                )
            })
            .when(!self.saved.is_empty() && !running, |v| {
                v.child(
                    v_flex()
                        .gap_1()
                        .p_2()
                        .rounded_lg()
                        .bg(t.success.opacity(0.1))
                        .border_1()
                        .border_color(t.success.opacity(0.3))
                        .text_xs()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.success)
                                .child("저장된 시나리오 (재생 통과)"),
                        )
                        .children(self.saved.clone().into_iter().enumerate().map(|(i, n)| {
                            let (n1, n2) = (n.clone(), n.clone());
                            h_flex()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .font_family(t.mono_font_family.clone())
                                        .child(n),
                                )
                                .child(
                                    Button::new(("ai-saved-edit", i))
                                        .xsmall()
                                        .ghost()
                                        .label("편집")
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.emit(Nav::Edit {
                                                kind: "scenario",
                                                name: n1.clone(),
                                            })
                                        })),
                                )
                                .child(
                                    Button::new(("ai-saved-run", i))
                                        .xsmall()
                                        .icon(IconName::Play)
                                        .label("실행")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.run_saved(n2.clone(), cx)
                                        })),
                                )
                        })),
                )
            })
            .when_some(cost.filter(|_| !running), |v, c| {
                v.child(
                    div()
                        .text_right()
                        .text_size(px(10.5))
                        .text_color(t.muted_foreground)
                        .child(format!("마지막 응답 ${c:.2}")),
                )
            });
        // AI 설정: 모델 · 생각 깊이 · 소스 읽기 · 직접 터치를 한 메뉴에 이름과 함께
        let settings_btn = {
            let s2 = s.clone();
            Button::new("ai-settings")
                .small()
                .ghost()
                .icon(IconName::Settings)
                .label("AI 설정")
                .disabled(busy)
                .dropdown_menu(move |menu, _, _| {
                    let mut m = menu.min_w(px(320.)).label("모델");
                    for &(v, l, _) in AI_MODELS.iter() {
                        m = m.item(PopupMenuItem::new(l).checked(s2.ai_model == v).on_click(
                            move |_, _, cx| edit_settings(cx, |s| s.ai_model = v.into()),
                        ));
                    }
                    m = m
                        .separator()
                        .label("생각 깊이 — 높을수록 느리지만 꼼꼼해요");
                    for &(v, l, _) in AI_EFFORTS.iter() {
                        m = m.item(PopupMenuItem::new(l).checked(s2.ai_effort == v).on_click(
                            move |_, _, cx| edit_settings(cx, |s| s.ai_effort = v.into()),
                        ));
                    }
                    m = m.separator().label("맡기기");
                    for min in [3i64, 5, 10, 20, 30] {
                        m = m.item(
                            PopupMenuItem::new(format!("{min}분까지 돌아보기"))
                                .checked(s2.ai_minutes == min)
                                .on_click(move |_, _, cx| {
                                    edit_settings(cx, |s| s.ai_minutes = min)
                                }),
                        );
                    }
                    let save = s2.ai_save;
                    m = m.item(
                        PopupMenuItem::new("확인한 경로를 시나리오로도 저장")
                            .checked(save)
                            .on_click(move |_, _, cx| edit_settings(cx, |s| s.ai_save = !save)),
                    );
                    let (src, direct) = (s2.ai_read_source, s2.ai_direct_touch);
                    m.separator()
                        .label("허용 · 누르는 방식")
                        .item(
                            PopupMenuItem::new("앱 소스 코드 읽기 (비밀 파일은 막음)")
                                .checked(src)
                                .on_click(move |_, _, cx| {
                                    edit_settings(cx, |s| s.ai_read_source = !src)
                                }),
                        )
                        .item(
                            PopupMenuItem::new("직접 터치 — 좌표로 바로 누름 (끄면 XCUITest)")
                                .checked(direct)
                                .on_click(move |_, _, cx| {
                                    edit_settings(cx, |s| s.ai_direct_touch = !direct)
                                }),
                        )
                })
        };
        let toolbar = h_flex()
            .px_4()
            .py_2()
            .gap_1()
            .border_b_1()
            .border_color(t.border)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1p5()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(Icon::new(IconName::Bot).small())
                    .child(
                        div()
                            .truncate()
                            .child(format!("Claude Code · {}", settings_line(&s))),
                    ),
            )
            .when_some(chat_file, |h, d| {
                h.child(
                    Button::new("ai-chat-file")
                        .small()
                        .ghost()
                        .label("기록")
                        .tooltip("이 대화 기록(chat.md) 열기")
                        .on_click(move |_, _, cx| {
                            cx.open_with_system(&ws_results.join(&d).join("chat.md"));
                        }),
                )
            })
            .child(
                Button::new("ai-new-chat")
                    .small()
                    .ghost()
                    .icon(lucide("message-square-plus"))
                    .label("새 대화")
                    .tooltip("새 대화 (AI가 앞 대화를 잊음)")
                    .disabled(busy || self.events.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| this.new_chat(cx))),
            )
            .child(settings_btn);
        let has_chat = !self.events.is_empty();
        let has_picks = !self.picks.is_empty();
        let focus = self.focus;
        let idle = !running && !self.sending;
        let action = |id: &'static str,
                      m: ChatMode,
                      icon: &'static str,
                      label: String,
                      tip: String,
                      enabled: bool| {
            Button::new(id)
                .small()
                .icon(lucide(icon))
                .label(label)
                .tooltip(tip)
                .when(focus == m, |b| b.primary())
                .when(focus != m, |b| b.outline())
                .disabled(!enabled)
                .on_click(cx.listener(move |this, _, w, cx| this.send(m, false, w, cx)))
        };
        let actions = h_flex()
            .gap_2()
            .child(action(
                "ai-act-scenario",
                ChatMode::Scenario,
                "file-check",
                "시나리오로 남기기".into(),
                if text_empty {
                    "지금까지 대화에서 확인한 흐름을 AI가 다시 눌러 보고, 새로 켠 앱에서 재생이 통과하면 시나리오로 저장해요".into()
                } else {
                    "입력칸에 적은 흐름을 AI가 눌러 보고, 새로 켠 앱에서 재생이 통과하면 시나리오로 저장해요".into()
                },
                idle && (!text_empty || has_chat),
            ))
            .child(action(
                "ai-act-task",
                ChatMode::Task,
                "clipboard-list",
                format!("맡기기 · {}분", s.ai_minutes),
                format!(
                    "입력칸에 적은 일을 AI가 혼자 {}분까지 탐색 QA하고 보고서를 대화에 붙여요 (시간은 AI 설정에서)",
                    s.ai_minutes
                ),
                idle && !text_empty,
            ))
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(match (text_empty, has_chat, has_picks) {
                        (true, _, true) => "말 없이 보내면 「고른 요소를 봐 주세요」로 보내요",
                        (true, true, _) => "비워 두고 「시나리오로 남기기」 = 지금까지 확인한 흐름",
                        (true, false, _) => "말을 적고 Enter, 또는 왼쪽 동작",
                        _ => "Enter = 대화로 보내기",
                    }),
            );
        let send_label = if running { "대기열에" } else { "보내기" };
        card(cx)
            .child(toolbar)
            .when_some(self.engine_note.clone(), |c, n| {
                c.child(
                    div()
                        .px_4()
                        .py_2()
                        .bg(t.warning.opacity(0.1))
                        .text_xs()
                        .text_color(t.warning)
                        .child(format!("Claude Code: {n}")),
                )
            })
            .child(list)
            .child(
                v_flex()
                    .px_4()
                    .pt_4()
                    .pb_3()
                    .gap_3()
                    .border_t_1()
                    .border_color(t.border)
                    .when_some(self.error.clone(), |v, e| {
                        v.child(div().text_sm().text_color(t.danger).child(e))
                    })
                    .when(has_picks, |v| {
                        v.child(
                            h_flex()
                                .flex_wrap()
                                .gap_1p5()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.muted_foreground)
                                        .child("같이 보낼 요소"),
                                )
                                .children(self.picks.iter().enumerate().map(|(i, p)| {
                                    h_flex()
                                        .id(("ai-pick-chip", i))
                                        .gap_1()
                                        .pl_1()
                                        .pr_0p5()
                                        .py_0p5()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(sky().opacity(0.6))
                                        .bg(sky().opacity(0.1))
                                        .text_xs()
                                        .child(
                                            div()
                                                .size(px(15.))
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .bg(sky())
                                                .text_color(gpui::white())
                                                .text_size(px(10.))
                                                .font_weight(FontWeight::BOLD)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child((i + 1).to_string()),
                                        )
                                        .child(
                                            div()
                                                .max_w(px(260.))
                                                .truncate()
                                                .child(pick::name(&p.el)),
                                        )
                                        .tooltip({
                                            let full = p.lines(i + 1);
                                            move |w, cx| gpui_component::tooltip::Tooltip::new(full.clone()).build(w, cx)
                                        })
                                        .child(
                                            Button::new(("ai-unpick", i))
                                                .xsmall()
                                                .ghost()
                                                .icon(IconName::Close)
                                                .tooltip("빼기")
                                                .on_click(cx.listener(move |this, _, _, cx| this.unpick(i, cx))),
                                        )
                                })),
                        )
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("ai-pick")
                                    .large()
                                    .ghost()
                                    .icon(lucide("square-mouse-pointer"))
                                    .tooltip("요소 고르기 — 기기 화면의 상자를 누르면 이 말에 붙어요 (AI가 ID · 라벨 · 자리를 같이 받음)")
                                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PickReq))),
                            )
                            .child(div().flex_1().child(Input::new(&self.input).large()))
                            .when(running, |h| {
                                h.child(
                                    Button::new("ai-stop")
                                        .large()
                                        .danger()
                                        .icon(IconName::Square)
                                        .label("멈춤")
                                        .tooltip("멈춤 (기다리는 말도 보내지 않음)")
                                        .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
                                )
                            })
                            .when(can_queue, |h| {
                                h.child(
                                    Button::new("ai-interrupt")
                                        .large()
                                        .icon(lucide("zap"))
                                        .label("끼어들기")
                                        .tooltip("지금 하던 일을 멈추고 이 말을 바로 보냄 (대화는 이어짐)")
                                        .disabled(self.sending || (text_empty && !has_picks))
                                        .on_click(cx.listener(|this, _, w, cx| this.send(ChatMode::Chat, true, w, cx))),
                                )
                            })
                            .when(!running || can_queue, |h| {
                                h.child(
                                    Button::new("ai-send")
                                        .large()
                                        .when(focus == ChatMode::Chat, |b| b.primary())
                                        .when(focus != ChatMode::Chat, |b| b.outline())
                                        .icon(lucide("send"))
                                        .label(send_label)
                                        .loading(self.sending)
                                        .disabled(self.sending || (text_empty && !has_picks))
                                        .on_click(cx.listener(|this, _, w, cx| this.send(ChatMode::Chat, false, w, cx))),
                                )
                            }),
                    )
                    .child(actions)
                    .child(div().text_xs().text_color(t.muted_foreground).child(
                        "Claude Code 계정 사용량이 듭니다 · AI는 qakit 도구만 쓰고, 되돌릴 수 없는 일(삭제 · 결제 등)은 분명히 시킬 때만 합니다",
                    )),
            )
    }
}

// ─────────────────────────────── AI 화면 ───────────────────────────────

pub struct AiView {
    ws: Workspace,
    /// 폰이 들어갈 높이 (창 높이에서 머리 · 여백을 뺀 것)
    max_h: Pixels,
    dev: Option<Device>,
    watch: Option<Entity<JobWatch>>,
    pub chat: Entity<AiChat>,
    activity: Entity<AiActivity>,
    visible: bool,
    shown: Option<Shown>,
    shown_seq: u64,
    robot: Robot,
    taps_busy: bool,
    taps_started: bool,
    last_taps: Instant,
    cursor: bool,
    layer: bool,
    els: Option<ParsedDump>,
    reading: bool,
    hover: Option<usize>,
    ai_was_running: bool,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    note: Option<(String, Instant)>,
    pub device_note: Option<String>,
    /// 기기 칸 너비 (도구 막대 + 폰). AI 활동 칸이 이보다 넓어지지 않게 (긴 줄이 칸을 넓혀 대화를 창 밖으로 밀었어요).
    col_w: Pixels,
}

impl EventEmitter<Nav> for AiView {}

impl AiView {
    pub fn new(ws: Workspace, window: &mut Window, cx: &mut Context<Self>) -> AiView {
        let chat = cx.new(|cx| AiChat::new(ws.clone(), window, cx));
        cx.subscribe(&chat, |_, _, nav: &Nav, cx| cx.emit(nav.clone()))
            .detach();
        cx.subscribe(&chat, |this, _, _: &PickReq, cx| this.start_pick(cx))
            .detach();
        // 고른 요소 번호를 폰 위에 그리려고요.
        cx.observe(&chat, |_, _, cx| cx.notify()).detach();
        let activity = cx.new(|cx| AiActivity::new(ws.clone(), cx));
        cx.observe(&activity, |_, _, cx| cx.notify()).detach();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                break;
            }
        })
        .detach();
        AiView {
            ws,
            max_h: px(10000.),
            dev: None,
            watch: None,
            chat,
            activity,
            visible: false,
            shown: None,
            shown_seq: 0,
            robot: Robot::default(),
            taps_busy: false,
            taps_started: false,
            last_taps: Instant::now(),
            cursor: true,
            layer: false,
            els: None,
            reading: false,
            hover: None,
            ai_was_running: false,
            bounds: Rc::new(Cell::new(Bounds::default())),
            note: None,
            device_note: Some("기기를 준비하는 중…".into()),
            col_w: px(480.),
        }
    }

    pub fn set_device(
        &mut self,
        dev: Option<Device>,
        watch: Entity<JobWatch>,
        cx: &mut Context<Self>,
    ) {
        cx.observe(&watch, |this, w, cx| {
            let running = w.read(cx).ai_running;
            if this.ai_was_running && !running && this.layer && this.visible {
                this.read_els(cx);
            }
            this.ai_was_running = running;
            cx.notify();
        })
        .detach();
        self.chat.update(cx, |c, cx| c.set_watch(watch.clone(), cx));
        self.watch = Some(watch);
        if dev.is_none()
            && self
                .device_note
                .as_deref()
                .is_some_and(|n| n.contains("준비하는 중"))
        {
            self.device_note = Some("기기 화면은 시뮬레이터 · 에뮬레이터만 (실기기는 아직)".into());
        } else if dev.is_some() {
            self.device_note = None;
        }
        self.dev = dev;
        // 줄기는 라이브 화면과 같이 써서, 보일 때만 맞춰요 (안 보일 때 끄면 라이브 화면 줄기가 꺼져요).
        if self.visible {
            self.configure();
        }
        cx.notify();
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        self.configure();
        if visible && self.layer && !self.ai_running(cx) {
            self.read_els(cx);
        }
    }

    pub fn handoff(&mut self, h: Handoff, window: &mut Window, cx: &mut Context<Self>) {
        self.chat.update(cx, |c, cx| c.take_handoff(h, window, cx));
    }

    fn configure(&self) {
        if let Some(d) = &self.dev {
            d.feed.configure(
                self.visible,
                crate::live::feed::Mode::Stream,
                false,
                Duration::from_secs(1),
            );
        }
    }

    fn ai_running(&self, cx: &gpui::App) -> bool {
        self.watch.as_ref().is_some_and(|w| w.read(cx).ai_running)
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        let mut dirty = false;
        if let Some((_, at)) = &self.note {
            if at.elapsed() > Duration::from_secs(5) {
                self.note = None;
                dirty = true;
            }
        }
        if let Some(dev) = self.dev.clone() {
            if dev.feed.seq() != self.shown_seq {
                let (seq, shown) = dev.feed.latest();
                self.shown_seq = seq;
                if let Some(next) = shown {
                    if let Some(prev) = self.shown.replace(next) {
                        if !Arc::ptr_eq(&prev.image, &self.shown.as_ref().unwrap().image) {
                            cx.drop_image(prev.image, None);
                        }
                    }
                    dirty = true;
                }
            }
        }
        if self.robot.tick() {
            dirty = true;
        }
        // 50ms마다 탭 기록 끝만 읽어요 (작은 파일 끝부분이라 가벼워요) → 커서가 탭을 바로 따라가요
        if self.cursor && !self.taps_busy && self.last_taps.elapsed() >= Duration::from_millis(50) {
            self.taps_busy = true;
            self.last_taps = Instant::now();
            let first = !self.taps_started;
            let (ws, since) = (self.ws.clone(), self.robot.offset);
            let task = cx.background_executor().spawn(async move {
                if first {
                    let end = match qakit_core::ui_data::taps_since(&ws, -1).get("offset") {
                        Some(Json::Int(s)) => s.parse::<i64>().unwrap_or(0),
                        _ => 0,
                    };
                    qakit_core::ui_data::taps_since(&ws, (end - 4096).max(0))
                } else {
                    qakit_core::ui_data::taps_since(&ws, since)
                }
            });
            cx.spawn(async move |this, cx| {
                let r = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.taps_busy = false;
                    this.taps_started = true;
                    this.robot.feed(&r);
                    cx.notify();
                });
            })
            .detach();
        }
        if dirty {
            cx.notify();
        }
    }

    /// 화면 구조 레이어: AI가 조작하지 않을 때만 읽어요 (실행기를 같이 쓰면 AI가 느려져요).
    fn read_els(&mut self, cx: &mut Context<Self>) {
        let Some(w) = &self.watch else { return };
        if self.reading {
            return;
        }
        let jobs = w.read(cx).jobs.clone();
        self.reading = true;
        let task = cx
            .background_executor()
            .spawn(async move { dump_screen(&jobs) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = false;
                if let Ok(v) = r {
                    if v.get("code").map(Json::py_str).as_deref() == Some("0") {
                        this.els = Some(parse_dump(v.get_str("output").unwrap_or_default()));
                        this.hover = None;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save_photo(&mut self, cx: &mut Context<Self>) {
        let Some(dev) = self.dev.clone() else { return };
        let task = cx.background_executor().spawn(async move {
            let jpeg = dev.feed.photo()?;
            let (y, mo, d, h, mi, s) = qakit_core::base::local_now();
            let dir = std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join("Downloads");
            let _ = std::fs::create_dir_all(&dir);
            let p = dir.join(format!(
                "qakit-{y:04}-{mo:02}-{d:02}-{h:02}-{mi:02}-{s:02}.jpg"
            ));
            std::fs::write(&p, jpeg).map_err(|e| e.to_string())?;
            Ok::<_, String>(p)
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.note = Some((
                    match r {
                        Ok(p) => format!("사진을 내려받았습니다: {}", crate::shell::tilde(&p)),
                        Err(e) => format!("사진 저장 실패: {e}"),
                    },
                    Instant::now(),
                ));
                cx.notify();
            });
        })
        .detach();
    }

    fn hit_at(&self, at: Point<Pixels>) -> Option<usize> {
        let b = self.bounds.get();
        let (w, h) = (
            f32::from(b.size.width).max(1.),
            f32::from(b.size.height).max(1.),
        );
        let fx = (f32::from(at.x - b.origin.x) / w).clamp(0., 1.);
        let fy = (f32::from(at.y - b.origin.y) / h).clamp(0., 1.);
        self.els.as_ref().and_then(|d| {
            let (sw, sh) = d.screen?;
            crate::live::select::hit(d, fx as f64 * sw as f64, fy as f64 * sh as f64)
        })
    }

    fn on_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        self.hover = self.hit_at(ev.position);
        cx.notify();
    }

    /// 상자를 누르면 그 요소를 대화에 붙여요 (이미 붙어 있으면 떼요). AI가 조작하는 동안은 화면 구조가 낡아서 안 받아요.
    fn on_pick(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.ai_running(cx) {
            return;
        }
        let android = self.ws.platform == "android";
        let Some(p) = self
            .hit_at(ev.position)
            .and_then(|i| pick::pick_of(i, self.els.as_ref()?, android))
        else {
            return;
        };
        self.chat.update(cx, |c, cx| c.toggle_pick(p, window, cx));
    }

    /// 입력 줄의 「요소 고르기」: 레이어를 켜고 지금 화면 구조를 다시 읽어요.
    fn start_pick(&mut self, cx: &mut Context<Self>) {
        self.layer = true;
        if self.ai_running(cx) {
            self.note = Some((
                "AI가 조작하는 중 — 끝나면 화면 구조를 읽고 고를 수 있어요".into(),
                Instant::now(),
            ));
        } else {
            self.read_els(cx);
        }
        cx.notify();
    }

    fn render_device(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let ai_running = self.ai_running(cx);
        let dump_screen = self.els.as_ref().and_then(|d| d.screen);
        let size = device::fit_height(
            device::screen_size(
                self.shown.as_ref().map(|s| (s.width, s.height)),
                dump_screen,
            ),
            self.max_h,
        );
        let (w, h, landscape) = size;
        // 도구 막대(≈40) + 사이(16) + 폰 테두리 (device::phone 여백 두 번)
        self.col_w = px(40.) + px(16.) + w + if landscape { px(18.) } else { px(22.) };
        let mut layers = Vec::new();
        let picks: Vec<Pick> = self.chat.read(cx).picks().to_vec();
        if let (true, Some(d), Some(scr)) = (self.layer, &self.els, dump_screen) {
            let bounds = self.bounds.clone();
            let mut overlay = div()
                .id("ai-overlay")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .when(ai_running, |d| d.opacity(0.4))
                .when(!ai_running, |d| d.cursor(CursorStyle::PointingHand))
                .child(
                    canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
                .on_mouse_move(cx.listener(|this, ev, _, cx| this.on_move(ev, cx)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev, w, cx| this.on_pick(ev, w, cx)),
                )
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    if !*h {
                        this.hover = None;
                        cx.notify();
                    }
                }));
            for (i, e) in d.elements.iter().enumerate() {
                let r = (e.x, e.y, e.w, e.h);
                let picked = picks.iter().position(|p| p.el == *e);
                overlay = overlay.child(if let Some(n) = picked {
                    device::element_box(
                        r,
                        scr,
                        (w, h),
                        sky(),
                        Some(sky().opacity(if self.hover == Some(i) { 0.3 } else { 0.2 })),
                        false,
                        true,
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(-7.))
                            .left(px(-7.))
                            .size(px(16.))
                            .rounded_full()
                            .bg(sky())
                            .text_color(gpui::white())
                            .text_size(px(10.))
                            .font_weight(FontWeight::BOLD)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child((n + 1).to_string()),
                    )
                } else if self.hover == Some(i) {
                    device::element_box(
                        r,
                        scr,
                        (w, h),
                        sky(),
                        Some(sky().opacity(0.15)),
                        false,
                        false,
                    )
                } else if has_id(e) {
                    device::element_box(r, scr, (w, h), sky().opacity(0.5), None, false, false)
                } else {
                    device::element_box(r, scr, (w, h), amber().opacity(0.5), None, true, false)
                });
            }
            layers.push(overlay.into_any_element());
        }
        if self.cursor && self.shown.is_some() {
            layers.push(self.robot.render((w, h), false));
        }
        let placeholder = self
            .device_note
            .clone()
            .unwrap_or_else(|| "화면 불러오는 중…".into());
        let hover = self
            .hover
            .and_then(|i| self.els.as_ref().and_then(|d| d.elements.get(i)).cloned());
        let caption = if !self.layer {
            None
        } else if let Some(e) = hover {
            let picked = picks.iter().any(|p| p.el == e);
            Some(format!(
                "{}{}",
                pick::name(&e),
                if ai_running {
                    ""
                } else if picked {
                    " — 누르면 빼기"
                } else {
                    " — 누르면 대화에 붙이기"
                }
            ))
        } else if ai_running {
            Some("AI가 조작하는 중 — 끝나면 레이어를 다시 읽습니다".into())
        } else if let Some(d) = &self.els {
            Some(format!(
                "요소 {}개 · 상자를 누르면 대화에 붙여요{}",
                d.elements.len(),
                if picks.is_empty() {
                    String::new()
                } else {
                    format!(" (붙인 것 {}개)", picks.len())
                }
            ))
        } else {
            Some("화면 구조 읽는 중…".into())
        };
        h_flex()
            .items_start()
            .justify_center()
            .gap_4()
            .child(tool_bar(
                vec![
                    tool_btn(
                        "ai-layer",
                        lucide("layers"),
                        format!(
                            "레이어 {} — 화면 요소 상자 (파랑: ID 있음, 노랑 점선: ID 없음) · 상자를 누르면 AI 대화에 붙어요",
                            if self.layer { "끄기" } else { "켜기" }
                        ),
                        self.layer,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.layer = !this.layer;
                        if this.layer && !this.ai_running(cx) {
                            this.read_els(cx);
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
                    tool_btn(
                        "ai-reread",
                        IconName::RefreshCw,
                        if ai_running {
                            "AI가 조작하는 동안은 끝나면 다시 읽습니다"
                        } else {
                            "화면 구조 다시 읽기"
                        },
                        false,
                        false,
                    )
                    .loading(self.reading)
                    .disabled(ai_running)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.layer = true;
                        this.read_els(cx);
                    }))
                    .into_any_element(),
                    tool_sep(cx),
                    tool_btn(
                        "ai-cursor",
                        lucide("mouse-pointer-2"),
                        format!(
                            "커서 {} — AI가 누르는 자리",
                            if self.cursor { "끄기" } else { "켜기" }
                        ),
                        self.cursor,
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cursor = !this.cursor;
                        cx.notify();
                    }))
                    .into_any_element(),
                    tool_sep(cx),
                    tool_btn("ai-photo", lucide("camera"), "사진 내려받기", false, false)
                        .on_click(cx.listener(|this, _, _, cx| this.save_photo(cx)))
                        .into_any_element(),
                    tool_btn(
                        "ai-golive",
                        lucide("monitor-smartphone"),
                        "손으로 기록에서 직접 조작",
                        false,
                        false,
                    )
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Nav::Live)))
                    .into_any_element(),
                ],
                cx,
            ))
            .child(
                v_flex()
                    .gap_2()
                    .items_center()
                    .child(device::phone(
                        self.shown.as_ref().map(|s| s.image.clone()),
                        size,
                        &placeholder,
                        layers,
                    ))
                    // 폰 너비 안에서 줄바꿈해요 (긴 요소 이름이 칸을 넓혀 도구 막대를 밀었어요).
                    .when_some(caption, |v, c| {
                        v.child(
                            div()
                                .w(w)
                                .text_center()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child(c),
                        )
                    })
                    .when_some(self.note.as_ref().map(|n| n.0.clone()), |v, n| {
                        v.child(
                            div()
                                .w(w)
                                .text_center()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child(n),
                        )
                    }),
            )
            .into_any_element()
    }
}

impl Render for AiView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.max_h = window.viewport_size().height - px(260.);
        v_flex()
            .child(page_header(
                "AI로 기록",
                "AI(Claude Code)와 대화하며 앱을 눌러 보고, 확인한 흐름을 시나리오로 남깁니다. 오래 걸리는 탐색 QA는 맡길 수 있어요. 지난 세션은 결과 → AI 세션에 있습니다.",
                vec![],
                cx,
            ))
            .child(
                // 라이브 화면과 같이: 기기는 제 크기, 대화 칸이 남는 너비를 써요(줄바꿈하지 않음).
                h_flex()
                    .items_start()
                    .gap_6()
                    .w_full()
                    .child({
                        let device = self.render_device(cx);
                        v_flex()
                            .flex_shrink_0()
                            .w(self.col_w)
                            .gap_4()
                            .child(device)
                            .child(div().w_full().overflow_hidden().child(self.activity.clone()))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(420.))
                            .max_w(px(760.))
                            .overflow_hidden()
                            .child(self.chat.clone()),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: &str, text: &str) -> Json {
        Json::from_pairs([("kind", Json::str(kind)), ("text", Json::str(text))])
    }

    #[test]
    fn ai_chat_groups_tool_runs() {
        let evs = vec![
            ev("info", "시작"),
            ev("user", "설정 열어줘"),
            ev("tool", "tap 설정"),
            ev("tool", "screen"),
            ev("text", "열었어요"),
            ev("tool", "screen"),
            ev("result", "끝"),
        ];
        let g = group(&evs);
        assert_eq!(g.len(), 4);
        assert!(matches!(&g[1], Item::Tools(t) if t.len() == 2));
        assert!(matches!(&g[3], Item::Tools(t) if t.len() == 1));
    }

    #[test]
    fn ai_start_bodies() {
        let s = crate::state::Settings {
            ai_model: "sonnet".into(),
            ai_minutes: 20,
            ai_save: true,
            ..Default::default()
        };
        let b = start_body(ChatMode::Task, "로그인 QA", &s, "", "");
        assert_eq!(b.get_str("mode"), Some("qa"));
        assert_eq!(b.get_str("model"), Some("sonnet"));
        assert!(matches!(b.get("effort"), Some(Json::Null)));
        assert!(b.get("save").is_some_and(Json::truthy));
        // 직접 터치는 기본 켜짐, 끄면 본문에 false (core가 대화 안 맡기기에서도 따라요)
        assert_eq!(b.get("directTouch"), Some(&Json::Bool(true)));
        let off = crate::state::Settings {
            ai_direct_touch: false,
            ..s.clone()
        };
        let b = start_body(ChatMode::Task, "로그인 QA", &off, "", "");
        assert_eq!(b.get("directTouch"), Some(&Json::Bool(false)));
        let b = start_body(ChatMode::Scenario, "", &s, " home-12 ", "home");
        assert_eq!(b.get_str("goal"), Some("지금까지 대화에서 확인한 흐름"));
        assert_eq!(b.get_str("name"), Some("home-12"));
        assert_eq!(b.get_str("start"), Some("home"));
        assert_eq!(b.get("tags"), Some(&Json::List(vec![Json::str("ai")])));
        let b = start_body(ChatMode::Chat, "안녕", &s, "", "");
        assert_eq!(b.get_str("message"), Some("안녕"));
        assert_eq!(b.get("directTouch"), Some(&Json::Bool(true)));
        let b = start_body(ChatMode::Chat, "안녕", &off, "", "");
        assert_eq!(b.get("directTouch"), Some(&Json::Bool(false)));
        assert_eq!(ai_secs(Some(75.)), "1분 15초");
        assert_eq!(
            split_tag("[시나리오로 남기기] 홈에서 설정"),
            (Some("시나리오로 남기기"), "홈에서 설정")
        );
        assert_eq!(split_tag("[맡김 · 10분] 로그인 QA").0, Some("맡김 · 10분"));
        assert_eq!(split_tag("안녕 [x] y"), (None, "안녕 [x] y"));
        assert_eq!(ai_when(Some("2026-12-17T09:00:41")), "12-17 09:00");
    }
}
