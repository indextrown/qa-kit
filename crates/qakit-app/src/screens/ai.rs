//! AI 화면 (R20, 웹 `Ai.tsx` · `AiChat.tsx`): 기기 화면 + 한 대화.
//! 대화(바로 답) · 맡기기(혼자 QA → 보고서) · 시나리오로(확인한 흐름 저장). 지난 대화 · 작업은 아래 목록.
//! codex는 시험하지 못한 경로예요 (엔진 목록에 `tested: false`).

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    canvas, div, prelude::*, px, AnyElement, Bounds, Context, Entity, EventEmitter, FontWeight,
    MouseMoveEvent, Pixels, ScrollHandle, SharedString, Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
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
use super::{badge, card, card_head, empty, follow_jobs, lucide, page_header, BadgeTone, Nav};
use crate::live::frame::Shown;
use crate::live::select::has_id;
use crate::state::model as app_model;

pub const AI_MODELS: [(&str, &str); 4] = [
    ("", "계정 기본"),
    ("opus", "Opus — 가장 꼼꼼함"),
    ("sonnet", "Sonnet — 빠르고 저렴"),
    ("haiku", "Haiku — 가장 빠름"),
];
pub const AI_EFFORTS: [(&str, &str); 6] = [
    ("", "추론: 기본"),
    ("low", "추론: 낮음"),
    ("medium", "추론: 보통"),
    ("high", "추론: 높음"),
    ("xhigh", "추론: 매우 높음"),
    ("max", "추론: 최대"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatMode {
    Chat,
    Task,
    Scenario,
}

const MODES: [(ChatMode, &str, &str, &str); 3] = [
    (
        ChatMode::Chat,
        "대화",
        "message-square",
        "짧게 시키고 바로 답을 받습니다. 지금 화면에서 이어서.",
    ),
    (
        ChatMode::Task,
        "맡기기",
        "clipboard-list",
        "목표와 시간을 주면 AI가 혼자 QA하고 보고서를 대화에 붙입니다.",
    ),
    (
        ChatMode::Scenario,
        "시나리오로",
        "file-check",
        "지금까지 대화에서 확인한 흐름을 시나리오로 저장합니다 (재생 통과해야 저장).",
    ),
];

fn examples(mode: ChatMode) -> &'static [&'static str] {
    match mode {
        ChatMode::Chat => &[
            "지금 화면에 뭐가 보이는지 알려줘",
            "설정 화면으로 가서 어떤 항목이 있는지 정리해줘",
            "이 토글이 꺼지는 조건을 소스에서 찾아줘",
        ],
        ChatMode::Task => &[
            "로그인 화면 QA: 빈 값, 잘못된 형식, 틀린 비밀번호, 뒤로 가기까지",
            "설정 화면의 모든 항목을 한 번씩 열어 보고 정상으로 열리고 돌아오는지",
        ],
        ChatMode::Scenario => &[
            "지금까지 확인한 흐름",
            "홈에서 설정을 열고 첫 항목 화면이 열리는지",
        ],
    }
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
        ]),
        ChatMode::Task => common(vec![
            ("goal", Json::str(text)),
            ("mode", Json::str("qa")),
            ("minutes", Json::int(s.ai_minutes)),
            ("turns", Json::int(80)),
            ("save", Json::Bool(s.ai_save)),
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

pub struct AiChat {
    ws: Workspace,
    watch: Option<Entity<JobWatch>>,
    events: Vec<Json>,
    job: Json,
    since: usize,
    started: Option<f64>,
    mode: ChatMode,
    input: Entity<InputState>,
    sc_name: Entity<InputState>,
    sc_start: String,
    step_files: Vec<String>,
    error: Option<String>,
    sending: bool,
    saved: Vec<String>,
    was_running: bool,
    scroll: ScrollHandle,
    open_tools: HashMap<usize, bool>,
    engine_note: Option<String>,
    polling: bool,
}

impl EventEmitter<Nav> for AiChat {}

impl AiChat {
    pub fn new(ws: Workspace, window: &mut Window, cx: &mut Context<Self>) -> AiChat {
        let input = cx
            .new(|cx| InputState::new(window, cx).placeholder("무엇을 해 볼까요? (Enter 보내기)"));
        cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.send(false, window, cx);
            }
            cx.notify();
        })
        .detach();
        let sc_name =
            cx.new(|cx| InputState::new(window, cx).placeholder("이름 (비우면 AI가 정함)"));
        let step_files = qakit_core::ui_data::qa_names(&ws.root.join("steps"));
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
            mode: ChatMode::Chat,
            input,
            sc_name,
            sc_start: String::new(),
            step_files,
            error: None,
            sending: false,
            saved: Vec::new(),
            was_running: false,
            scroll: ScrollHandle::new(),
            open_tools: HashMap::new(),
            engine_note: None,
            polling: false,
        }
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
        self.mode = if h.mode == "scenario" {
            ChatMode::Scenario
        } else {
            ChatMode::Task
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

    fn send(&mut self, interrupt: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = &self.watch else {
            self.error = Some("기기를 준비한 뒤에 보낼 수 있습니다".into());
            cx.notify();
            return;
        };
        let text = self.input.read(cx).value().trim().to_string();
        let running = self.running();
        let can_queue = running && self.mode == ChatMode::Chat;
        if self.sending
            || (running && !can_queue)
            || (text.is_empty() && self.mode != ChatMode::Scenario)
        {
            return;
        }
        let s = app_model(cx).read(cx).settings.clone();
        let mut body = start_body(
            self.mode,
            &text,
            &s,
            &self.sc_name.read(cx).value(),
            &self.sc_start,
        );
        if self.mode == ChatMode::Chat {
            body.set("interrupt", Json::Bool(interrupt));
        }
        let (jobs, mode) = (w.read(cx).jobs.clone(), self.mode);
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
                        if this.mode != ChatMode::Chat {
                            this.mode = ChatMode::Chat;
                        }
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

    fn pick(
        id: &'static str,
        current: &str,
        opts: &'static [(&'static str, &'static str)],
        disabled: bool,
        on_pick: impl Fn(&'static str, &mut gpui::App) + 'static,
    ) -> AnyElement {
        let label = opts
            .iter()
            .find(|(v, _)| *v == current)
            .map(|(_, l)| *l)
            .unwrap_or(opts[0].1);
        let on_pick = Rc::new(on_pick);
        Button::new(id)
            .xsmall()
            .label(label)
            .disabled(disabled)
            .dropdown_menu(move |menu, _, _| {
                let mut m = menu;
                for (v, l) in opts {
                    let f = on_pick.clone();
                    m = m.item(PopupMenuItem::new(*l).on_click(move |_, _, cx| f(v, cx)));
                }
                m
            })
            .into_any_element()
    }
}

impl Render for AiChat {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let s = app_model(cx).read(cx).settings.clone();
        let running = self.running();
        let busy = running || self.sending;
        let can_queue = running && self.mode == ChatMode::Chat;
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
        let mode_info = MODES.iter().find(|m| m.0 == self.mode).unwrap();
        let dir = self.job.get_str("dir").map(String::from);
        let chat_file = (self.job.get("chat").is_some_and(Json::truthy))
            .then(|| dir.clone())
            .flatten();
        let ws_results = self.ws.results_dir.clone();
        let weak = cx.entity().downgrade();
        let set = |f: fn(&mut crate::state::Settings, &'static str)| {
            move |v: &'static str, cx: &mut gpui::App| {
                app_model(cx).update(cx, |m, cx| {
                    f(&mut m.settings, v);
                    m.settings.save();
                    cx.notify();
                });
            }
        };
        let bubble_user = |text: String, task: bool| {
            h_flex().justify_end().child(
                div()
                    .max_w(px(360.))
                    .px_3()
                    .py_2()
                    .rounded_2xl()
                    .text_sm()
                    .when(task, |d| {
                        d.bg(t.warning.opacity(0.15))
                            .border_1()
                            .border_color(t.warning.opacity(0.3))
                    })
                    .when(!task, |d| d.bg(t.primary).text_color(t.primary_foreground))
                    .child(SharedString::from(text)),
            )
        };
        let list = v_flex()
            .id("ai-chat-list")
            .track_scroll(&self.scroll)
            .min_h(px(288.))
            .max_h(px(560.))
            .overflow_y_scroll()
            .px_3()
            .py_3()
            .gap_2()
            .text_sm()
            .when(items.is_empty(), |v| {
                v.child(
                    v_flex()
                        .py_6()
                        .gap_2()
                        .items_center()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child(
                            "말로 시키면 AI가 화면을 읽고 조작한 뒤 답합니다. 대화는 이어집니다.",
                        )
                        .child(h_flex().flex_wrap().justify_center().gap_1p5().children(
                            examples(self.mode).iter().enumerate().map(|(i, x)| {
                                Button::new(("ai-ex", i))
                                    .xsmall()
                                    .ghost()
                                    .label(*x)
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.input.update(cx, |s, cx| s.set_value(*x, w, cx));
                                    }))
                            }),
                        )),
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
                            let task = text.starts_with("[맡김") || text.starts_with("[시나리오로");
                            bubble_user(text, task).into_any_element()
                        }
                        "text" => div()
                            .max_w(px(400.))
                            .px_3()
                            .py_2()
                            .rounded_2xl()
                            .bg(t.muted)
                            .child(SharedString::from(text))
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
                h_flex().justify_end().child(
                    v_flex()
                        .max_w(px(360.))
                        .px_3()
                        .py_2()
                        .rounded_2xl()
                        .bg(t.primary.opacity(0.4))
                        .text_color(t.primary_foreground)
                        .child(SharedString::from(q))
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
        let tabs = h_flex()
            .gap_0p5()
            .p_0p5()
            .rounded_md()
            .bg(t.muted)
            .children(MODES.iter().map(|(m, label, icon, _)| {
                let m = *m;
                Button::new(SharedString::from(format!("ai-mode-{label}")))
                    .xsmall()
                    .icon(lucide(icon))
                    .label(*label)
                    .when(self.mode == m, |b| b.primary())
                    .when(self.mode != m, |b| b.ghost())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.mode = m;
                        cx.notify();
                    }))
            }));
        let options = match self.mode {
            ChatMode::Task => Some(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .text_xs()
                    .child({
                        let cur = s.ai_minutes;
                        Button::new("ai-minutes")
                            .xsmall()
                            .label(format!("{cur}분까지"))
                            .dropdown_menu(move |menu, _, _| {
                                let mut m = menu;
                                for min in [3i64, 5, 10, 20, 30] {
                                    m = m.item(
                                        PopupMenuItem::new(format!("{min}분까지")).on_click(
                                            move |_, _, cx| {
                                                app_model(cx).update(cx, |m, cx| {
                                                    m.settings.ai_minutes = min;
                                                    m.settings.save();
                                                    cx.notify();
                                                })
                                            },
                                        ),
                                    );
                                }
                                m
                            })
                    })
                    .child(
                        Checkbox::new("ai-save")
                            .checked(s.ai_save)
                            .label("확인한 경로를 시나리오로 저장")
                            .on_click(|v: &bool, _, cx| {
                                let v = *v;
                                app_model(cx).update(cx, |m, cx| {
                                    m.settings.ai_save = v;
                                    m.settings.save();
                                    cx.notify();
                                })
                            }),
                    )
                    .into_any_element(),
            ),
            ChatMode::Scenario => {
                let files = self.step_files.clone();
                let w2 = weak.clone();
                Some(
                    h_flex()
                        .gap_1p5()
                        .child(div().flex_1().child(Input::new(&self.sc_name).xsmall()))
                        .child(
                            Button::new("ai-sc-start")
                                .xsmall()
                                .label(if self.sc_start.is_empty() {
                                    "시작 단계: AI가 고름".to_string()
                                } else {
                                    format!("use: {}", self.sc_start)
                                })
                                .tooltip("앱을 켠 뒤 먼저 밟을 공통 단계")
                                .dropdown_menu(move |menu, _, _| {
                                    let mut m = menu.max_h(px(300.)).scrollable(true);
                                    for f in
                                        std::iter::once(String::new()).chain(files.iter().cloned())
                                    {
                                        let w = w2.clone();
                                        let label = if f.is_empty() {
                                            "시작 단계: AI가 고름".to_string()
                                        } else {
                                            format!("use: {f}")
                                        };
                                        m = m.item(PopupMenuItem::new(label).on_click(
                                            move |_, _, cx| {
                                                let f = f.clone();
                                                let _ = w.update(cx, |this, cx| {
                                                    this.sc_start = f;
                                                    cx.notify();
                                                });
                                            },
                                        ));
                                    }
                                    m
                                }),
                        )
                        .into_any_element(),
                )
            }
            ChatMode::Chat => None,
        };
        let send_label = if running {
            "대기열에"
        } else {
            match self.mode {
                ChatMode::Chat => "보내기",
                ChatMode::Task => "맡기기",
                ChatMode::Scenario => "남기기",
            }
        };
        card(cx)
            .child(card_head(
                h_flex().gap_1p5().child(Icon::new(IconName::Bot).small()).child("대화"),
                vec![
                    Self::pick("ai-model", &s.ai_model, &AI_MODELS, busy, set(|s, v| s.ai_model = v.into())),
                    Self::pick("ai-effort", &s.ai_effort, &AI_EFFORTS, busy, set(|s, v| s.ai_effort = v.into())),
                    Checkbox::new("ai-readsrc")
                        .checked(s.ai_read_source)
                        .label("소스")
                        .disabled(busy)
                        .on_click(|v: &bool, _, cx| {
                            let v = *v;
                            app_model(cx).update(cx, |m, cx| {
                                m.settings.ai_read_source = v;
                                m.settings.save();
                                cx.notify();
                            })
                        })
                        .into_any_element(),
                    Button::new("ai-chat-file")
                        .xsmall()
                        .ghost()
                        .label("기록")
                        .tooltip("chat.md 열기")
                        .when(chat_file.is_none(), |b| b.invisible())
                        .on_click(move |_, _, cx| {
                            if let Some(d) = &chat_file {
                                cx.open_with_system(&ws_results.join(d).join("chat.md"));
                            }
                        })
                        .into_any_element(),
                    Button::new("ai-new-chat")
                        .xsmall()
                        .ghost()
                        .icon(lucide("message-square-plus"))
                        .label("새 대화")
                        .tooltip("새 대화 (AI가 앞 대화를 잊음)")
                        .disabled(busy || self.events.is_empty())
                        .on_click(cx.listener(|this, _, _, cx| this.new_chat(cx)))
                        .into_any_element(),
                ],
                cx,
            ))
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
                    .p_3()
                    .gap_2()
                    .border_t_1()
                    .border_color(t.border)
                    .child(tabs)
                    .child(div().text_xs().text_color(t.muted_foreground).child(mode_info.3))
                    .children(options)
                    .when_some(self.error.clone(), |v, e| {
                        v.child(div().text_xs().text_color(t.danger).child(e))
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().child(Input::new(&self.input)))
                            .when(running, |h| {
                                h.child(
                                    Button::new("ai-stop")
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
                                        .icon(lucide("zap"))
                                        .label("끼어들기")
                                        .tooltip("지금 하던 일을 멈추고 이 말을 바로 보냄 (대화는 이어짐)")
                                        .disabled(self.sending || text_empty)
                                        .on_click(cx.listener(|this, _, w, cx| this.send(true, w, cx))),
                                )
                            })
                            .when(!running || can_queue, |h| {
                                h.child(
                                    Button::new("ai-send")
                                        .primary()
                                        .icon(lucide("send"))
                                        .label(send_label)
                                        .loading(self.sending)
                                        .disabled(self.sending || (text_empty && self.mode != ChatMode::Scenario))
                                        .on_click(cx.listener(|this, _, w, cx| this.send(false, w, cx))),
                                )
                            }),
                    )
                    .child(div().text_xs().text_color(t.muted_foreground).child(
                        "Claude Code 계정 사용량이 듭니다 · AI는 qakit 도구만 쓰고, 되돌릴 수 없는 일(삭제·결제 등)은 분명히 시킬 때만 합니다",
                    )),
            )
    }
}

// ─────────────────────────────── AI 화면 ───────────────────────────────

pub struct AiView {
    ws: Workspace,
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
    past: Option<Vec<Json>>,
    last_past: Option<Instant>,
    note: Option<(String, Instant)>,
    pub device_note: Option<String>,
}

impl EventEmitter<Nav> for AiView {}

impl AiView {
    pub fn new(ws: Workspace, window: &mut Window, cx: &mut Context<Self>) -> AiView {
        let chat = cx.new(|cx| AiChat::new(ws.clone(), window, cx));
        cx.subscribe(&chat, |_, _, nav: &Nav, cx| cx.emit(nav.clone()))
            .detach();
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
            past: None,
            last_past: None,
            note: None,
            device_note: Some("기기를 준비하는 중…".into()),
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
        if visible {
            self.last_past = None;
            if self.layer && !self.ai_running(cx) {
                self.read_els(cx);
            }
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
        if self
            .last_past
            .is_none_or(|t| t.elapsed() > Duration::from_secs(15))
        {
            self.last_past = Some(Instant::now());
            let ws = self.ws.clone();
            let task = cx
                .background_executor()
                .spawn(async move { qakit_core::ai::ai_sessions(&ws) });
            cx.spawn(async move |this, cx| {
                let list = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.past = Some(list);
                    cx.notify();
                });
            })
            .detach();
        }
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
        if self.cursor && !self.taps_busy && self.last_taps.elapsed() >= Duration::from_millis(150)
        {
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

    fn on_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let b = self.bounds.get();
        let (w, h) = (
            f32::from(b.size.width).max(1.),
            f32::from(b.size.height).max(1.),
        );
        let fx = (f32::from(ev.position.x - b.origin.x) / w).clamp(0., 1.);
        let fy = (f32::from(ev.position.y - b.origin.y) / h).clamp(0., 1.);
        self.hover = self.els.as_ref().and_then(|d| {
            let (sw, sh) = d.screen?;
            crate::live::select::hit(d, fx as f64 * sw as f64, fy as f64 * sh as f64)
        });
        cx.notify();
    }

    fn render_device(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let ai_running = self.ai_running(cx);
        let dump_screen = self.els.as_ref().and_then(|d| d.screen);
        let size = device::screen_size(
            self.shown.as_ref().map(|s| (s.width, s.height)),
            dump_screen,
        );
        let (w, h, _) = size;
        let mut layers = Vec::new();
        if let (true, Some(d), Some(scr)) = (self.layer, &self.els, dump_screen) {
            let bounds = self.bounds.clone();
            let mut overlay = div()
                .id("ai-overlay")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .when(ai_running, |d| d.opacity(0.4))
                .child(
                    canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
                .on_mouse_move(cx.listener(|this, ev, _, cx| this.on_move(ev, cx)))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    if !*h {
                        this.hover = None;
                        cx.notify();
                    }
                }));
            for (i, e) in d.elements.iter().enumerate() {
                let r = (e.x, e.y, e.w, e.h);
                overlay = overlay.child(if self.hover == Some(i) {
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
            Some(format!(
                "{}{}{}",
                e.typ,
                e.id.map(|i| format!(" #{i}")).unwrap_or_default(),
                e.label.map(|l| format!(" \"{l}\"")).unwrap_or_default()
            ))
        } else if ai_running {
            Some("AI가 조작하는 중 — 끝나면 레이어를 다시 읽습니다".into())
        } else if let Some(d) = &self.els {
            Some(format!(
                "요소 {}개 · 상자에 마우스를 올리면 이름",
                d.elements.len()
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
                            "레이어 {} — 화면 요소 상자 (파랑: ID 있음, 노랑 점선: ID 없음)",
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
                        "라이브 세션에서 직접 조작",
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
                    .when_some(caption, |v, c| {
                        v.child(div().text_xs().text_color(t.muted_foreground).child(c))
                    })
                    .when_some(self.note.as_ref().map(|n| n.0.clone()), |v, n| {
                        v.child(div().text_xs().text_color(t.muted_foreground).child(n))
                    }),
            )
            .into_any_element()
    }

    fn render_past(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let body = match &self.past {
            None => empty("불러오는 중…", cx).into_any_element(),
            Some(l) if l.is_empty() => empty(
                "아직 없습니다 (터미널의 Claude Code·Codex가 qakit mcp로 한 것도 여기에 쌓입니다)",
                cx,
            )
            .into_any_element(),
            Some(l) => v_flex()
                .id("ai-past")
                .max_h(px(320.))
                .overflow_y_scroll()
                .children(l.iter().enumerate().map(|(i, s)| {
                    let dir = s.get_str("dir").unwrap_or_default().to_string();
                    let mode = s.get_str("mode").unwrap_or_default().to_string();
                    let saved = s
                        .get("saved")
                        .and_then(Json::as_list)
                        .map(|l| l.len())
                        .unwrap_or(0);
                    let issues = f64_of(s.get("issues")).unwrap_or(0.) as i64;
                    h_flex()
                        .id(("ai-past-row", i))
                        .gap_3()
                        .px_4()
                        .py_2p5()
                        .border_b_1()
                        .border_color(t.border)
                        .cursor_pointer()
                        .hover(|d| d.bg(t.muted.opacity(0.5)))
                        .on_click(
                            cx.listener(move |_, _, _, cx| cx.emit(Nav::AiSession(dir.clone()))),
                        )
                        .child(
                            div()
                                .w(px(96.))
                                .flex_shrink_0()
                                .font_family(t.mono_font_family.clone())
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child(ai_when(s.get_str("started"))),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .min_w_0()
                                        .child(
                                            div().truncate().text_sm().child(
                                                s.get_str("goal")
                                                    .unwrap_or("(터미널에서 연결)")
                                                    .to_string(),
                                            ),
                                        )
                                        .when(mode == "scenario", |h| {
                                            h.child(badge("시나리오", BadgeTone::Muted, cx))
                                        })
                                        .when(mode == "chat", |h| {
                                            h.child(badge("대화", BadgeTone::Muted, cx))
                                        }),
                                )
                                .child(div().text_xs().text_color(t.muted_foreground).child(
                                    format!(
                                            "{} · 도구 {}번{}{}",
                                            s.get_str("client").unwrap_or("AI"),
                                            s.get("calls").map(Json::py_str).unwrap_or_default(),
                                            f64_of(s.get("seconds"))
                                                .map(|x| format!(" · {}", ai_secs(Some(x))))
                                                .unwrap_or_default(),
                                            if saved > 0 {
                                                format!(" · 시나리오 {saved}개 저장")
                                            } else {
                                                String::new()
                                            }
                                        ),
                                )),
                        )
                        .child(if issues > 0 {
                            badge(format!("문제 {issues}"), BadgeTone::Bad, cx).into_any_element()
                        } else if s.get("report").is_some_and(Json::truthy) {
                            badge("보고서", BadgeTone::Muted, cx).into_any_element()
                        } else {
                            div().into_any_element()
                        })
                }))
                .into_any_element(),
        };
        card(cx)
            .child(card_head(
                "지난 대화·작업",
                vec![div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child("results/ai/")
                    .into_any_element()],
                cx,
            ))
            .child(body)
            .into_any_element()
    }
}

impl Render for AiView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .child(page_header(
                "AI",
                "말로 시키면 AI(Claude Code)가 qakit 도구로 앱을 직접 조작합니다. 짧은 건 대화로, 오래 걸리는 QA는 맡기기로, 확인한 흐름은 시나리오로 남깁니다. 사용량은 그 AI 계정에서 씁니다.",
                vec![],
                cx,
            ))
            .child(
                h_flex()
                    .flex_wrap()
                    .items_start()
                    .gap_6()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(420.))
                            .gap_4()
                            .child(self.render_device(cx))
                            .child(self.activity.clone())
                            .child(self.render_past(cx)),
                    )
                    .child(div().w(px(460.)).flex_shrink_0().child(self.chat.clone())),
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
        let b = start_body(ChatMode::Scenario, "", &s, " home-12 ", "home");
        assert_eq!(b.get_str("goal"), Some("지금까지 대화에서 확인한 흐름"));
        assert_eq!(b.get_str("name"), Some("home-12"));
        assert_eq!(b.get_str("start"), Some("home"));
        let b = start_body(ChatMode::Chat, "안녕", &s, "", "");
        assert_eq!(b.get_str("message"), Some("안녕"));
        assert_eq!(ai_secs(Some(75.)), "1분 15초");
        assert_eq!(ai_when(Some("2026-12-17T09:00:41")), "12-17 09:00");
    }
}
