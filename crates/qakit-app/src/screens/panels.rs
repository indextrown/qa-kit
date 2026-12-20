//! 라이브 · AI 세션 화면이 같이 쓰는 칸 (R31): 실행 상태, 기록된 단계(`StepList.tsx`),
//! 시나리오 실행(`RunScenario.tsx`), 초안 → 재생 확인 → 게시(`SaveScenario.tsx`).

use std::sync::Arc;

use gpui::{
    div, prelude::*, px, AnyElement, Context, Entity, EventEmitter, FontWeight, SharedString,
    Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Editor, EditorState, Input, InputEvent, InputState};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::{h_flex, v_flex, ActiveTheme, Disableable, Icon, IconName, Sizable};
use qakit_core::base::Workspace;
use qakit_core::jobs::{JobEvent, Jobs, RunRequest};
use qakit_core::py::Json;
use qakit_core::ui_data::{self, DraftRequest, UiScenario};

use super::status::{self, State};
use super::{card, card_head, empty, follow_jobs, lucide, model, mono, Nav};

// ─────────────────────────────── 실행 상태 ───────────────────────────────

/// 시나리오 실행 상태 (`/api/job`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunState {
    pub running: bool,
    /// 시나리오 실행 (초안 재생이 아님)
    pub is_run: bool,
    pub draft: Option<String>,
    pub code: Option<i64>,
    pub lines: Vec<String>,
}

const KEEP_LINES: usize = 300;

impl RunState {
    pub fn from_json(v: &Json) -> RunState {
        let lines: Vec<String> = v
            .get("lines")
            .and_then(Json::as_list)
            .map(|l| l.iter().map(Json::py_str).collect())
            .unwrap_or_default();
        let draft = v.get_str("draft").map(String::from);
        RunState {
            running: v.get("running").is_some_and(Json::truthy),
            is_run: v.get("args").is_some_and(|a| !matches!(a, Json::Null)) && draft.is_none(),
            draft,
            code: match v.get("code") {
                Some(Json::Int(s)) => s.parse().ok(),
                _ => None,
            },
            lines: lines[lines.len().saturating_sub(KEEP_LINES)..].to_vec(),
        }
    }
}

/// 작업공간의 실행 · AI 상태를 받는 대로 알려요 (여러 화면이 지켜봐요).
pub struct JobWatch {
    pub jobs: Arc<Jobs>,
    pub run: RunState,
    pub ai_running: bool,
}

impl JobWatch {
    pub fn new(jobs: Arc<Jobs>, cx: &mut Context<Self>) -> JobWatch {
        let rx = jobs.subscribe();
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            follow_jobs(rx, weak, cx, |this: &mut JobWatch, ev, cx| {
                match ev {
                    JobEvent::RunLine(line) if this.run.running => {
                        this.run.lines.push(line);
                        let n = this.run.lines.len();
                        if n > KEEP_LINES {
                            this.run.lines.drain(..n - KEEP_LINES);
                        }
                    }
                    _ => this.refresh(),
                }
                cx.notify();
            })
            .await
        })
        .detach();
        let mut w = JobWatch {
            jobs,
            run: RunState::default(),
            ai_running: false,
        };
        w.refresh();
        w
    }

    pub fn refresh(&mut self) {
        self.run = RunState::from_json(&self.jobs.run_state(0));
        self.ai_running = self.jobs.ai_running();
    }
}

fn notify(window: &mut Window, cx: &mut gpui::App, text: &str) {
    use gpui_component::WindowExt;
    window.push_notification(text.to_string(), cx);
}

/// 실행 중 · 통과 · 실패 줄과 로그 끝.
fn job_log(
    run: &RunState,
    running_label: &str,
    ok_label: &str,
    fail_label: &str,
    cx: &gpui::App,
) -> AnyElement {
    let t = cx.theme();
    let state = State::of_job(run.running, run.code);
    let label = match state {
        State::Running => running_label.to_string(),
        State::Passed => ok_label.to_string(),
        // 멈춤 · 실행 환경·설정 문제는 앱 실패가 아니라서 종료 코드 설명으로
        State::Idle | State::NeedsYou => model::exit_text(run.code.unwrap_or(-1)),
        State::Failed => format!("실패 (종료 코드 {}) — {fail_label}", run.code.unwrap_or(-1)),
    };
    let tail = run.lines[run.lines.len().saturating_sub(60)..].join("\n");
    v_flex()
        .rounded_md()
        .bg(t.muted)
        .child(
            div()
                .px_3()
                .pt_2()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .child(status::line(state, label, cx).font_weight(FontWeight::MEDIUM)),
        )
        .child(
            div()
                .id("job-log")
                .max_h(px(160.))
                .overflow_y_scroll()
                .p_3()
                .font_family(t.mono_font_family.clone())
                .text_size(px(11.))
                .text_color(t.muted_foreground)
                .child(SharedString::from(tail)),
        )
        .into_any_element()
}

// ─────────────────────────────── 기록된 단계 ───────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct Prev {
    pub name: String,
    pub count: i64,
    pub first: Vec<String>,
}

/// 기록된 단계 고치기 · 지우기 · 순서 · 이 단계만 실행 (`StepList.tsx`).
pub struct StepsPanel {
    ws: Workspace,
    pub steps: Vec<String>,
    pub from_launch: bool,
    pub prev: Vec<Prev>,
    edit: Option<usize>,
    edit_input: Entity<InputState>,
    error: Option<String>,
    /// 조작이 잠겼을 때 (실행 중 · AI)
    pub disabled: bool,
}

/// 이 단계만 실행 (기록 안 함).
pub struct RunStep(pub String);
impl EventEmitter<RunStep> for StepsPanel {}

impl StepsPanel {
    pub fn new(ws: Workspace, window: &mut Window, cx: &mut Context<Self>) -> StepsPanel {
        let edit_input = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(
            &edit_input,
            window,
            |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.commit(window, cx);
                }
            },
        )
        .detach();
        let mut p = StepsPanel {
            ws,
            steps: Vec::new(),
            from_launch: false,
            prev: Vec::new(),
            edit: None,
            edit_input,
            error: None,
            disabled: false,
        };
        p.reload(cx);
        p
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let ws = self.ws.clone();
        let task = cx
            .background_executor()
            .spawn(async move { ui_data::do_steps(&ws) });
        cx.spawn(async move |this, cx| {
            let d = task.await;
            let _ = this.update(cx, |this, cx| {
                this.apply(&d);
                this.prev = d
                    .get("prev")
                    .and_then(Json::as_list)
                    .map(|l| {
                        l.iter()
                            .map(|p| Prev {
                                name: p.get_str("name").unwrap_or_default().to_string(),
                                count: match p.get("count") {
                                    Some(Json::Int(s)) => s.parse().unwrap_or(0),
                                    _ => 0,
                                },
                                first: p
                                    .get("first")
                                    .and_then(Json::as_list)
                                    .map(|f| f.iter().map(Json::py_str).collect())
                                    .unwrap_or_default(),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                cx.notify();
            });
        })
        .detach();
    }

    fn apply(&mut self, d: &Json) {
        self.steps = d
            .get("steps")
            .and_then(Json::as_list)
            .map(|l| l.iter().map(Json::py_str).collect())
            .unwrap_or_default();
        self.from_launch = d.get("fromLaunch").is_some_and(Json::truthy);
    }

    fn save(&mut self, next: Vec<String>, cx: &mut Context<Self>) {
        self.error = None;
        let ws = self.ws.clone();
        let task = cx
            .background_executor()
            .spawn(async move { ui_data::edit_do_steps(&ws, &Json::strs(&next)) });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                match r {
                    Ok(d) => this.apply(&d),
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn restore(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let ws = self.ws.clone();
        let task = cx
            .background_executor()
            .spawn(async move { ui_data::restore_do_steps(&ws, &name) });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Ok(_) => this.reload(cx),
                    Err(e) => notify(window, cx, &format!("되살리지 못함: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_edit(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.steps.get(i).cloned().unwrap_or_default();
        self.edit_input
            .update(cx, |s, cx| s.set_value(text, window, cx));
        self.edit = Some(i);
        cx.notify();
    }

    fn commit(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.edit.take() else { return };
        let t = self.edit_input.read(cx).value().trim().to_string();
        if !t.is_empty() && self.steps.get(i) != Some(&t) {
            let mut next = self.steps.clone();
            next[i] = t;
            self.save(next, cx);
        }
        cx.notify();
    }

    /// 단계 목록 (`compact`면 낮게).
    pub fn render_list(&mut self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        if self.steps.is_empty() {
            return empty("통과한 단계가 여기에 쌓입니다", cx).into_any_element();
        }
        let t = cx.theme().clone();
        let n = self.steps.len();
        let disabled = self.disabled;
        v_flex()
            .id(if compact {
                "steps-compact"
            } else {
                "steps-full"
            })
            .max_h(px(if compact { 192. } else { 320. }))
            .overflow_y_scroll()
            .p_2()
            .gap_0p5()
            .children(self.steps.clone().into_iter().enumerate().map(|(i, s)| {
                let editing = self.edit == Some(i);
                h_flex()
                    .id(("step", i))
                    .group("step")
                    .gap_1p5()
                    .items_start()
                    .px_1p5()
                    .py_1()
                    .rounded_md()
                    .hover(|d| d.bg(t.muted.opacity(0.6)))
                    .child(
                        div()
                            .w(px(20.))
                            .flex_shrink_0()
                            .text_right()
                            .font_family(t.mono_font_family.clone())
                            .text_size(px(11.))
                            .text_color(t.muted_foreground)
                            .child(format!("{}", i + 1)),
                    )
                    .child(if editing {
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(div().flex_1().child(Input::new(&self.edit_input).xsmall()))
                            .child(
                                Button::new(("step-ok", i))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Check)
                                    .tooltip("고친 글 저장")
                                    .on_click(cx.listener(|this, _, w, cx| this.commit(w, cx))),
                            )
                            .child(
                                Button::new(("step-cancel", i))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Close)
                                    .tooltip("취소")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.edit = None;
                                        cx.notify();
                                    })),
                            )
                            .into_any_element()
                    } else {
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .items_start()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(t.mono_font_family.clone())
                                    .text_size(px(11.5))
                                    .child(SharedString::from(s.clone())),
                            )
                            .child(
                                h_flex()
                                    .flex_shrink_0()
                                    .invisible()
                                    .group_hover("step", |d| d.visible())
                                    .child(
                                        Button::new(("step-run", i))
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Play)
                                            .tooltip("이 단계만 실행 (기록 안 함)")
                                            .disabled(disabled)
                                            .on_click({
                                                let s = s.clone();
                                                cx.listener(move |_, _, _, cx| {
                                                    cx.emit(RunStep(s.clone()))
                                                })
                                            }),
                                    )
                                    .child(
                                        Button::new(("step-edit", i))
                                            .ghost()
                                            .xsmall()
                                            .icon(lucide("pencil"))
                                            .tooltip("고치기")
                                            .on_click(cx.listener(move |this, _, w, cx| {
                                                this.start_edit(i, w, cx)
                                            })),
                                    )
                                    .child(
                                        Button::new(("step-up", i))
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::ArrowUp)
                                            .tooltip("위로")
                                            .disabled(i == 0)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut v = this.steps.clone();
                                                v.swap(i, i - 1);
                                                this.save(v, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(("step-down", i))
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::ArrowDown)
                                            .tooltip("아래로")
                                            .disabled(i + 1 == n)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut v = this.steps.clone();
                                                v.swap(i, i + 1);
                                                this.save(v, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(("step-del", i))
                                            .ghost()
                                            .xsmall()
                                            .icon(lucide("trash"))
                                            .tooltip("지우기")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let mut v = this.steps.clone();
                                                v.remove(i);
                                                this.save(v, cx);
                                            })),
                                    ),
                            )
                            .into_any_element()
                    })
            }))
            .when_some(self.error.clone(), |d, e| {
                d.child(div().px_2().pt_1().text_xs().text_color(t.danger).child(e))
            })
            .into_any_element()
    }
}

// ─────────────────────────────── 시나리오 실행 ───────────────────────────────

/// 시나리오를 골라 실행 — 왼쪽 실시간 화면으로 진행을 봐요 (`RunScenario.tsx`).
pub struct RunPanel {
    ws: Workspace,
    watch: Entity<JobWatch>,
    list: Vec<UiScenario>,
    query: Entity<InputState>,
    name: String,
    reuse: bool,
    starting: bool,
    error: Option<String>,
}

impl RunPanel {
    pub fn new(
        ws: Workspace,
        watch: Entity<JobWatch>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RunPanel {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("이름·제목·태그 검색"));
        cx.subscribe(&query, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        cx.observe(&watch, |_, _, cx| cx.notify()).detach();
        let reuse = crate::state::model(cx).read(cx).settings.run_reuse;
        let mut p = RunPanel {
            ws,
            watch,
            list: Vec::new(),
            query,
            name: String::new(),
            reuse,
            starting: false,
            error: None,
        };
        p.reload(cx);
        p
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let ws = self.ws.clone();
        let task = cx
            .background_executor()
            .spawn(async move { ui_data::ui_scenarios(&ws) });
        cx.spawn(async move |this, cx| {
            let list = task.await;
            let _ = this.update(cx, |this, cx| {
                this.list = list;
                cx.notify();
            });
        })
        .detach();
    }

    fn run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let jobs = self.watch.read(cx).jobs.clone();
        let req = RunRequest {
            scenarios: vec![Json::str(&self.name)],
            tags: Vec::new(),
            options: Json::from_pairs([
                ("reuse", Json::Bool(self.reuse)),
                ("stop", Json::Null),
                ("precheck", Json::Bool(false)),
            ]),
        };
        self.starting = true;
        self.error = None;
        let task = cx
            .background_executor()
            .spawn(async move { jobs.start_run(&req, None) });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.starting = false;
                if let Err(e) = r {
                    this.error = Some(e);
                }
                this.watch.update(cx, |w, cx| {
                    w.refresh();
                    cx.notify()
                });
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for RunPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let q = self.query.read(cx).value().to_lowercase();
        let shown: Vec<(String, String)> = self
            .list
            .iter()
            .filter(|s| {
                q.is_empty() || {
                    let tags: Vec<String> = s.tags.iter().map(Json::py_str).collect();
                    format!("{} {} {}", s.name, s.title, tags.join(" "))
                        .to_lowercase()
                        .contains(&q)
                }
            })
            .map(|s| (s.name.clone(), s.title.clone()))
            .collect();
        let picked = self.list.iter().find(|s| s.name == self.name);
        let run = self.watch.read(cx).run.clone();
        let weak = cx.entity().downgrade();
        let count = shown.len();
        let label = match picked {
            Some(s) => format!("{} — {}", s.name, s.title),
            None => format!("시나리오 고르기 ({count}개)"),
        };
        card(cx)
            .child(card_head(
                h_flex()
                    .gap_1p5()
                    .child(lucide("list-checks").small())
                    .child("시나리오 실행"),
                vec![div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("화면에서 진행을 봅니다")
                    .into_any_element()],
                cx,
            ))
            .child(
                v_flex()
                    .p_4()
                    .gap_2p5()
                    .child(Input::new(&self.query).small())
                    .child(
                        Button::new("pick-scenario")
                            .small()
                            .w_full()
                            .label(label)
                            .dropdown_menu(move |menu, _, _| {
                                let mut m = menu.max_h(px(320.)).scrollable(true);
                                for (name, title) in &shown {
                                    let (n, w) = (name.clone(), weak.clone());
                                    m = m.item(
                                        PopupMenuItem::new(format!("{name} — {title}")).on_click(
                                            move |_, _, cx| {
                                                let n = n.clone();
                                                let _ = w.update(cx, |this, cx| {
                                                    this.name = n;
                                                    cx.notify();
                                                });
                                            },
                                        ),
                                    );
                                }
                                m
                            }),
                    )
                    .when_some(picked.filter(|s| !s.description.is_empty()), |v, s| {
                        v.child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(s.description.clone()),
                        )
                    })
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                Checkbox::new("run-reuse")
                                    .checked(self.reuse)
                                    .label("앱 재사용 (--reuse-app)")
                                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                                        this.reuse = *v;
                                        cx.notify();
                                    })),
                            )
                            .child(div().flex_1())
                            .child(if run.running {
                                Button::new("run-stop")
                                    .small()
                                    .danger()
                                    .icon(IconName::Square)
                                    .label("멈추기")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let jobs = this.watch.read(cx).jobs.clone();
                                        cx.background_executor()
                                            .spawn(async move { jobs.stop_run() })
                                            .detach();
                                    }))
                            } else {
                                Button::new("run-go")
                                    .small()
                                    .primary()
                                    .icon(IconName::Play)
                                    .label("실행")
                                    .loading(self.starting)
                                    .disabled(picked.is_none())
                                    .on_click(cx.listener(|this, _, w, cx| this.run(w, cx)))
                            }),
                    )
                    .when_some(self.error.clone(), |v, e| {
                        v.child(div().text_xs().text_color(cx.theme().danger).child(e))
                    })
                    .when(run.is_run, |v| {
                        v.child(job_log(&run, "실행 중…", "통과", "결과에서 원인 보기", cx))
                    }),
            )
    }
}

// ─────────────────────────────── 시나리오로 저장 ───────────────────────────────

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub name: String,
    pub text: String,
    pub merged: i64,
    pub steps: i64,
    pub from_launch: bool,
    pub unknown_ids: Vec<String>,
    pub problem: Option<String>,
    pub exists: bool,
}

impl Draft {
    pub fn from_json(v: &Json) -> Draft {
        let int = |k: &str| match v.get(k) {
            Some(Json::Int(s)) => s.parse().unwrap_or(0),
            _ => 0,
        };
        Draft {
            name: v.get_str("name").unwrap_or_default().to_string(),
            text: v.get_str("text").unwrap_or_default().to_string(),
            merged: int("merged"),
            steps: int("steps"),
            from_launch: v.get("fromLaunch").is_some_and(Json::truthy),
            unknown_ids: v
                .get("unknownIds")
                .and_then(Json::as_list)
                .map(|l| l.iter().map(Json::py_str).collect())
                .unwrap_or_default(),
            problem: v.get_str("problem").map(String::from),
            exists: v.get("exists").is_some_and(Json::truthy),
        }
    }

    /// 경고 (형식 · 없는 ID · 다시 켜기 전 기록 · 같은 이름).
    pub fn warnings(&self) -> Vec<String> {
        let mut w = Vec::new();
        if let Some(p) = &self.problem {
            w.push(format!("형식 오류: {p}"));
        }
        if !self.unknown_ids.is_empty() {
            w.push(format!("앱에 없는 ID: {}", self.unknown_ids.join(", ")));
        }
        if !self.from_launch {
            w.push(
                "앱을 다시 켜기 전의 기록이 섞여 있습니다 — 시나리오는 앱을 새로 켜고 시작합니다"
                    .into(),
            );
        }
        if self.exists {
            w.push(format!("scenarios/{}.qa.yml 이 이미 있습니다", self.name));
        }
        w
    }
}

/// 기록된 단계 → 초안 → 다시 재생(통과해야) → `scenarios/`에 저장 (`SaveScenario.tsx`).
pub struct SavePanel {
    ws: Workspace,
    watch: Entity<JobWatch>,
    ai_session: Option<String>,
    hint: &'static str,
    pub steps_count: usize,
    name: Entity<InputState>,
    title: Entity<InputState>,
    desc: Entity<InputState>,
    tags: Entity<InputState>,
    start: String,
    step_files: Vec<String>,
    draft: Option<Draft>,
    editor: Entity<EditorState>,
    overwrite: bool,
    busy: Option<&'static str>,
    msg: Option<(bool, String)>,
    played: Option<String>,
}

impl EventEmitter<Nav> for SavePanel {}

impl SavePanel {
    pub fn new(
        ws: Workspace,
        watch: Entity<JobWatch>,
        ai_session: Option<String>,
        hint: &'static str,
        made_tag: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> SavePanel {
        let input = |ph: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            let s = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
            cx.subscribe(&s, |_, _, _: &InputEvent, cx| cx.notify())
                .detach();
            s
        };
        let name = input("이름 (home-12-banner)", window, cx);
        let title = input("제목 (무엇을 확인하나)", window, cx);
        let desc = input("설명 1~2줄 (README 목록에 나옴)", window, cx);
        let tags = input("태그 (쉼표로: smoke, home)", window, cx);
        // 만든 방법(손 · ai)을 태그로 미리 넣어 둬요. 지워도 저장돼요.
        tags.update(cx, |s, cx| s.set_value(made_tag, window, cx));
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("yaml")
                .line_number(true)
        });
        cx.subscribe(&editor, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        cx.observe(&watch, |_, _, cx| cx.notify()).detach();
        let step_files = ui_data::qa_names(&ws.root.join("steps"));
        SavePanel {
            ws,
            watch,
            ai_session,
            hint,
            steps_count: 0,
            name,
            title,
            desc,
            tags,
            start: String::new(),
            step_files,
            draft: None,
            editor,
            overwrite: false,
            busy: None,
            msg: None,
            played: None,
        }
    }

    fn text(&self, cx: &gpui::App) -> String {
        self.editor.read(cx).value().to_string()
    }

    fn dirty(&self, cx: &gpui::App) -> bool {
        self.draft.as_ref().is_some_and(|d| self.text(cx) != d.text)
    }

    fn set_draft(&mut self, d: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let text = d.text.clone();
        self.editor
            .update(cx, |e, cx| e.set_value(text, window, cx));
        self.draft = Some(d);
    }

    fn make_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let req = DraftRequest {
            name: self.name.read(cx).value().trim().to_string(),
            title: Some(self.title.read(cx).value().to_string()),
            description: Some(self.desc.read(cx).value().to_string()),
            tags: self
                .tags
                .read(cx)
                .value()
                .split(',')
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect(),
            start: Some(self.start.clone()).filter(|s| !s.is_empty()),
            ai_session: self.ai_session.clone(),
        };
        self.busy = Some("draft");
        self.msg = None;
        let ws = self.ws.clone();
        let task = cx
            .background_executor()
            .spawn(async move { ui_data::make_draft(&ws, &req) });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match r {
                    Ok(d) => {
                        this.set_draft(Draft::from_json(&d), window, cx);
                        this.overwrite = false;
                    }
                    Err(e) => this.msg = Some((false, e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 고친 초안을 저장하고 다시 검사해요 → `then_verify`면 문제가 없을 때 재생해요.
    fn save_text(&mut self, then_verify: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.draft.clone() else { return };
        let text = self.text(cx);
        self.busy = Some(if then_verify { "verify" } else { "save" });
        self.msg = None;
        let ws = self.ws.clone();
        let task = cx.background_executor().spawn(async move {
            ui_data::save_draft(&ws, &d.name, Some(&text), d.merged, d.from_launch)
        });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = None;
                match r {
                    Ok(d) => {
                        let d = Draft::from_json(&d);
                        this.set_draft(d, window, cx);
                        if then_verify {
                            this.play(window, cx);
                        }
                    }
                    Err(e) => this.msg = Some((false, e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn verify(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dirty(cx) {
            self.save_text(true, window, cx);
        } else {
            self.play(window, cx);
        }
    }

    fn play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.draft.clone() else { return };
        if d.problem.is_some() || !d.unknown_ids.is_empty() {
            return;
        }
        self.played = Some(d.text.clone());
        self.busy = Some("verify");
        let jobs = self.watch.read(cx).jobs.clone();
        let task = cx
            .background_executor()
            .spawn(async move { jobs.verify_draft(&d.name) });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                if let Err(e) = r {
                    this.msg = Some((false, e));
                }
                this.watch.update(cx, |w, cx| {
                    w.refresh();
                    cx.notify()
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn publish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.draft.clone() else { return };
        let (jobs, force) = (self.watch.read(cx).jobs.clone(), self.overwrite);
        self.busy = Some("publish");
        let task = cx
            .background_executor()
            .spawn(async move { jobs.publish_draft(&d.name, force) });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match r {
                    Ok(v) => {
                        this.msg = Some((
                            true,
                            format!("{} 에 저장했습니다", v.get_str("saved").unwrap_or_default()),
                        ));
                        this.draft = None;
                    }
                    Err(e) => this.msg = Some((false, e)),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for SavePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let run = self.watch.read(cx).run.clone();
        let dirty = self.dirty(cx);
        let verifying = self
            .draft
            .as_ref()
            .is_some_and(|d| run.draft.as_deref() == Some(d.name.as_str()));
        let verified = verifying
            && !run.running
            && run.code == Some(0)
            && self.played.as_deref() == self.draft.as_ref().map(|d| d.text.as_str());
        let name_ok = !self.name.read(cx).value().trim().is_empty();
        let weak = cx.entity().downgrade();
        let files = self.step_files.clone();
        let start_label = if self.start.is_empty() {
            "시작 단계 없음".to_string()
        } else {
            format!("use: {}", self.start)
        };
        card(cx)
            .child(card_head(
                h_flex()
                    .gap_1p5()
                    .child(lucide("save").small())
                    .child("시나리오로 저장"),
                vec![div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(self.hint)
                    .into_any_element()],
                cx,
            ))
            .child(
                v_flex()
                    .p_4()
                    .gap_2p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().child(Input::new(&self.name).small()))
                            .child(
                                Button::new("draft-start")
                                    .small()
                                    .label(start_label)
                                    .tooltip("맨 앞에 넣을 공통 단계")
                                    .dropdown_menu(move |menu, _, _| {
                                        let mut m = menu.max_h(px(300.)).scrollable(true);
                                        let opts = std::iter::once(String::new())
                                            .chain(files.iter().cloned());
                                        for f in opts {
                                            let w = weak.clone();
                                            let label = if f.is_empty() {
                                                "시작 단계 없음".to_string()
                                            } else {
                                                format!("use: {f}")
                                            };
                                            m = m.item(PopupMenuItem::new(label).on_click(
                                                move |_, _, cx| {
                                                    let f = f.clone();
                                                    let _ = w.update(cx, |this, cx| {
                                                        this.start = f;
                                                        cx.notify();
                                                    });
                                                },
                                            ));
                                        }
                                        m
                                    }),
                            ),
                    )
                    .child(Input::new(&self.title).small())
                    .child(Input::new(&self.desc).small())
                    .child(Input::new(&self.tags).small())
                    .child(
                        Button::new("draft-make")
                            .small()
                            .w_full()
                            .icon(lucide("file-check"))
                            .label(format!("1. 초안 만들기 ({}단계)", self.steps_count))
                            .loading(self.busy == Some("draft"))
                            .disabled(!name_ok || self.steps_count == 0)
                            .on_click(cx.listener(|this, _, w, cx| this.make_draft(w, cx))),
                    )
                    .when_some(self.draft.clone(), |v, d| {
                        let blocked = !dirty && (d.problem.is_some() || !d.unknown_ids.is_empty());
                        v.child(
                            h_flex()
                                .justify_between()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child(format!(
                                    "단계 {}개{}",
                                    d.steps,
                                    if d.merged > 0 {
                                        format!(" · 탭+기다림 {}곳 합침", d.merged)
                                    } else {
                                        String::new()
                                    }
                                ))
                                .child(mono(format!(".qakit/drafts/{}.qa.yml", d.name), cx)),
                        )
                        .child(
                            Editor::new(&self.editor)
                                .h(px(224.))
                                .disabled(verifying && run.running),
                        )
                        .when(dirty, |v| {
                            v.child(
                                h_flex()
                                    .justify_between()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child("고친 초안 — 재생할 때 저장·검사합니다")
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .child(
                                                Button::new("draft-revert")
                                                    .xsmall()
                                                    .ghost()
                                                    .label("되돌리기")
                                                    .on_click(cx.listener(|this, _, w, cx| {
                                                        if let Some(d) = this.draft.clone() {
                                                            this.set_draft(d, w, cx);
                                                        }
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                Button::new("draft-save")
                                                    .xsmall()
                                                    .label("저장·검사")
                                                    .loading(self.busy == Some("save"))
                                                    .on_click(cx.listener(|this, _, w, cx| {
                                                        this.save_text(false, w, cx)
                                                    })),
                                            ),
                                    ),
                            )
                        })
                        .children(d.warnings().into_iter().map(|w| {
                            h_flex()
                                .gap_1p5()
                                .items_start()
                                .text_xs()
                                .text_color(t.warning)
                                .child(Icon::new(IconName::TriangleAlert).xsmall())
                                .child(w)
                        }))
                        .child(
                            Button::new("draft-verify")
                                .small()
                                .w_full()
                                .icon(IconName::Play)
                                .label("2. 재생해서 확인 (앱을 새로 켜고)")
                                // 재생하는 동안은 아래 기록 줄이 진행을 보여요. 버튼 도는 원은 매 프레임 창 전체를
                                // 다시 그려서 (status::spinning 참고) 누른 직후 잠깐만 써요.
                                .loading(self.busy == Some("verify"))
                                .disabled(run.running || blocked)
                                .on_click(cx.listener(|this, _, w, cx| this.verify(w, cx))),
                        )
                        .when(verifying, |v| {
                            v.child(job_log(
                                &run,
                                "재생 중…",
                                "통과 — 저장할 수 있습니다",
                                "위 초안을 고쳐 다시 재생하세요",
                                cx,
                            ))
                        })
                        .when(d.exists, |v| {
                            v.child(
                                Checkbox::new("draft-overwrite")
                                    .checked(self.overwrite)
                                    .label("같은 이름 덮어쓰기")
                                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                                        this.overwrite = *v;
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            Button::new("draft-publish")
                                .small()
                                .w_full()
                                .primary()
                                .icon(lucide("save"))
                                .label("3. scenarios/에 저장")
                                .loading(self.busy == Some("publish"))
                                .disabled(!verified || dirty || (d.exists && !self.overwrite))
                                .on_click(cx.listener(|this, _, w, cx| this.publish(w, cx))),
                        )
                    })
                    .when_some(self.msg.clone(), |v, (ok, text)| {
                        v.child(
                            h_flex()
                                .gap_2()
                                .text_xs()
                                .text_color(if ok { t.success } else { t.danger })
                                .child(text)
                                .when(ok, |h| {
                                    h.child(
                                        Button::new("draft-goto")
                                            .xsmall()
                                            .ghost()
                                            .label("시나리오 보기")
                                            .on_click(
                                                cx.listener(|_, _, _, cx| cx.emit(Nav::Scenarios)),
                                            ),
                                    )
                                }),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_draft_warnings_and_run_state() {
        let d = Draft::from_json(
            &Json::loads(
                r#"{"name": "home-12", "text": "x", "merged": 1, "steps": 3, "fromLaunch": false,
                   "unknownIds": ["a.b"], "problem": null, "exists": true}"#,
            )
            .unwrap(),
        );
        assert_eq!(d.steps, 3);
        let w = d.warnings();
        assert_eq!(w.len(), 3);
        assert!(w[0].contains("a.b") && w[2].contains("home-12"));
        let r = RunState::from_json(
            &Json::loads(
                r#"{"running": false, "args": ["run", "x"], "code": 1, "lines": ["a", "b"], "draft": null}"#,
            )
            .unwrap(),
        );
        assert!(r.is_run && r.code == Some(1) && r.lines.len() == 2);
        let r = RunState::from_json(
            &Json::loads(r#"{"running": true, "args": ["run"], "draft": "home-12", "lines": []}"#)
                .unwrap(),
        );
        assert!(!r.is_run && r.draft.as_deref() == Some("home-12"));
    }
}
