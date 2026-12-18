//! 시나리오 화면 (R15, 웹 `Scenarios.tsx`): 목록 · 검색 · 태그로 고르기 · 최근 10번 결과 · 불안정 표시 · 실행과 멈춤.
//! 앱의 중심 화면이에요. "새 시나리오"에서 손으로 기록 · AI로 기록 · 코드로 쓰기를 고르고, 만든 방법은 태그(`손` · `ai` · `코드`)로 남아
//! 목록에 배지 · 필터로 보여요.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    div, prelude::*, px, AnyElement, Context, EventEmitter, FontWeight, ScrollHandle, SharedString,
    Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::menu::{DropdownMenu, PopupMenuItem};
use gpui_component::{h_flex, v_flex, ActiveTheme, Disableable, Icon, IconName, Sizable};
use qakit_core::base::Workspace;
use qakit_core::jobs::{JobEvent, Jobs, RunRequest};
use qakit_core::py::Json;

use super::model::{self, MadeFilter, ScenarioRow, Tone, STOPS};
use super::status::State;
use super::{
    badge, card, card_head, empty, follow_jobs, page_header, status, status_badge, BadgeTone, Nav,
};
use crate::state::model as app_model;

/// 실행 상태 (`Jobs::run_state`).
#[derive(Clone, Debug, Default)]
struct RunJob {
    running: bool,
    args: Option<String>,
    started: Option<f64>,
    ended: Option<f64>,
    code: Option<i64>,
    lines: Vec<String>,
}

impl RunJob {
    fn from_json(v: &Json) -> RunJob {
        let f = |k: &str| match v.get(k) {
            Some(Json::Float(f)) => Some(*f),
            Some(Json::Int(s)) => s.parse().ok(),
            _ => None,
        };
        RunJob {
            running: v.get("running").is_some_and(Json::truthy),
            args: v
                .get("args")
                .and_then(Json::as_list)
                .map(|a| a.iter().map(Json::py_str).collect::<Vec<_>>().join(" ")),
            started: f("started"),
            ended: f("ended"),
            code: f("code").map(|c| c as i64),
            lines: v
                .get("lines")
                .and_then(Json::as_list)
                .map(|l| l.iter().map(Json::py_str).collect())
                .unwrap_or_default(),
        }
    }

    fn elapsed(&self) -> i64 {
        let end = self.ended.unwrap_or_else(qakit_core::base::unix_now);
        self.started.map(|s| (end - s).round() as i64).unwrap_or(0)
    }
}

pub struct ScenariosView {
    ws: Workspace,
    jobs: Option<Arc<Jobs>>,
    rows: Option<Result<Vec<ScenarioRow>, String>>,
    query: gpui::Entity<InputState>,
    sel: BTreeSet<String>,
    fold: BTreeSet<String>,
    starting: bool,
    job: RunJob,
    log_scroll: ScrollHandle,
    /// 만든 방법 필터 (손 · AI · 코드)
    made: MadeFilter,
}

impl EventEmitter<Nav> for ScenariosView {}

impl ScenariosView {
    pub fn new(ws: Workspace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("이름·설명 검색"));
        cx.subscribe(&query, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        cx.observe(&app_model(cx), |_, _, cx| cx.notify()).detach();
        // 도는 동안 걸린 초를 1초마다 고쳐 그려요.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let alive = this.update(cx, |this, cx| {
                if this.job.running {
                    cx.notify();
                }
            });
            if alive.is_err() {
                break;
            }
        })
        .detach();
        let mut v = ScenariosView {
            ws,
            jobs: None,
            rows: None,
            query,
            sel: BTreeSet::new(),
            fold: BTreeSet::new(),
            starting: false,
            job: RunJob::default(),
            log_scroll: ScrollHandle::new(),
            made: MadeFilter::All,
        };
        v.reload(cx);
        v
    }

    pub fn set_jobs(&mut self, jobs: Arc<Jobs>, cx: &mut Context<Self>) {
        let rx = jobs.subscribe();
        self.job = RunJob::from_json(&jobs.run_state(0));
        // 개발용: QAKIT_APP_RUN=<시나리오>면 열자마자 그것 하나를 돌려요 (실행 칸을 손 대지 않고 보려고).
        if let Some(name) = std::env::var("QAKIT_APP_RUN")
            .ok()
            .filter(|n| !n.is_empty())
        {
            let (j, req) = (
                jobs.clone(),
                RunRequest {
                    scenarios: vec![Json::str(name)],
                    tags: Vec::new(),
                    options: Json::from_pairs([("reuse", Json::Bool(true))]),
                },
            );
            cx.background_executor()
                .spawn(async move { j.start_run(&req, None) })
                .detach();
        }
        self.jobs = Some(jobs);
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            follow_jobs(rx, weak, cx, |this: &mut ScenariosView, ev, cx| {
                if matches!(ev, JobEvent::Ai) {
                    return;
                }
                this.refresh_job();
                if matches!(ev, JobEvent::RunEnded(_)) {
                    // 끝나면 최근 결과를 새로 읽어요.
                    this.reload(cx);
                }
                cx.notify();
            })
            .await
        })
        .detach();
        cx.notify();
    }

    fn refresh_job(&mut self) {
        if let Some(jobs) = &self.jobs {
            let before = self.job.lines.len();
            self.job = RunJob::from_json(&jobs.run_state(0));
            if self.job.lines.len() != before {
                self.log_scroll.scroll_to_bottom();
            }
        }
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let ws = self.ws.clone();
        let task = cx.background_executor().spawn(async move {
            qakit_core::ui_data::ui_scenarios(&ws)
                .iter()
                .map(|s| s.to_json())
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let list = task.await;
            let _ = this.update(cx, |this, cx| {
                let rows = model::parse_scenarios(&list);
                // 없어진 시나리오는 고른 것에서 빼요.
                this.sel.retain(|n| rows.iter().any(|r| &r.name == n));
                this.rows = Some(Ok(rows));
                cx.notify();
            });
        })
        .detach();
    }

    fn chosen(&self) -> Vec<String> {
        match &self.rows {
            Some(Ok(rows)) => rows
                .iter()
                .filter(|r| self.sel.contains(&r.name))
                .map(|r| r.name.clone())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// 고른 것을 실행 (`one`이면 그것만, 옵션 기본: 사전 확인 끔 · 멈춤 기본값).
    fn run(&mut self, one: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(jobs) = self.jobs.clone() else {
            return notify(window, cx, "기기를 준비한 뒤에 실행할 수 있습니다");
        };
        let s = app_model(cx).read(cx).settings.clone();
        let (names, stop, precheck) = match &one {
            Some(n) => (vec![n.clone()], String::new(), false),
            None => (self.chosen(), s.run_stop.clone(), s.run_precheck),
        };
        let req = RunRequest {
            scenarios: names.into_iter().map(Json::str).collect(),
            tags: Vec::new(),
            options: Json::from_pairs([
                ("reuse", Json::Bool(s.run_reuse)),
                (
                    "stop",
                    if stop.is_empty() {
                        Json::Null
                    } else {
                        Json::str(stop)
                    },
                ),
                ("precheck", Json::Bool(precheck)),
            ]),
        };
        self.starting = one.is_none();
        cx.notify();
        let go_live = s.run_go_live;
        let task = cx
            .background_executor()
            .spawn(async move { jobs.start_run(&req, None) });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.starting = false;
                this.refresh_job();
                match r {
                    Ok(_) if go_live => cx.emit(Nav::Live),
                    Ok(_) => {}
                    Err(e) => notify(window, cx, &format!("실행하지 못함: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(jobs) = self.jobs.clone() {
            cx.background_executor()
                .spawn(async move { jobs.stop_run() })
                .detach();
        }
    }

    fn toggle(&mut self, name: &str) {
        if !self.sel.remove(name) {
            self.sel.insert(name.to_string());
        }
    }

    /// 실행 옵션: 줄 하나를 차지하던 체크 · 단추를 메뉴 하나로 (이름은 하는 일로).
    fn run_options(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = app_model(cx).read(cx).settings.clone();
        fn edit(cx: &mut gpui::App, f: impl FnOnce(&mut crate::state::Settings)) {
            app_model(cx).update(cx, |m, cx| {
                f(&mut m.settings);
                m.settings.save();
                cx.notify();
            });
        }
        Button::new("run-options")
            .outline()
            .icon(IconName::Settings)
            .label("실행 옵션")
            .dropdown_menu(move |menu, _, _| {
                let (reuse, pre, go) = (s.run_reuse, s.run_precheck, s.run_go_live);
                let mut m = menu
                    .min_w(px(300.))
                    .label("앱")
                    .item(
                        PopupMenuItem::new("켜 둔 앱을 이어서 쓰기 (--reuse-app, 빠름)")
                            .checked(reuse)
                            .on_click(move |_, _, cx| edit(cx, |s| s.run_reuse = !reuse)),
                    )
                    .item(
                        PopupMenuItem::new("실행 전에 사전 확인 (기기 · 빌드 상태)")
                            .checked(pre)
                            .on_click(move |_, _, cx| edit(cx, |s| s.run_precheck = !pre)),
                    )
                    .item(
                        PopupMenuItem::new("실행하면 기기 화면으로 가서 보기")
                            .checked(go)
                            .on_click(move |_, _, cx| edit(cx, |s| s.run_go_live = !go)),
                    )
                    .separator()
                    .label("여러 개 돌릴 때 실패하면");
                for (key, label) in STOPS.iter() {
                    let key: &'static str = key;
                    m = m.item(
                        PopupMenuItem::new(*label)
                            .checked(s.run_stop == key)
                            .on_click(move |_, _, cx| edit(cx, |s| s.run_stop = key.to_string())),
                    );
                }
                m
            })
            .into_any_element()
    }

    fn job_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let job = &self.job;
        let args = job.args.clone()?;
        let elapsed = job.elapsed();
        let t = cx.theme().clone();
        let state = State::of_job(job.running, job.code);
        let status = if job.running {
            status::pill(state, format!("실행 중 · {elapsed}초"), cx)
        } else {
            let code = job.code.unwrap_or(-1);
            status::pill(
                state,
                format!("{} · {elapsed}초", model::exit_text(code)),
                cx,
            )
        };
        // 터미널처럼 한 덩어리가 아니라 줄마다: 아이콘 칸 + 읽기 쉬운 글. 메모는 흐리게, 결과 폴더는 버튼으로.
        let rows = job
            .lines
            .iter()
            .filter_map(|l| model::classify_log(l))
            .enumerate()
            .map(|(i, l)| {
                let (icon, color) = match l.kind {
                    model::LogKind::Ok => (Some(super::lucide("circle-check")), t.success),
                    model::LogKind::Warn => (Some(super::lucide("triangle-alert")), t.warning),
                    model::LogKind::Fail => (Some(Icon::new(IconName::CircleX)), t.danger),
                    model::LogKind::Note => (None, t.muted_foreground),
                    model::LogKind::Detail | model::LogKind::Plain => (None, t.foreground),
                };
                let strong = matches!(l.kind, model::LogKind::Ok | model::LogKind::Fail);
                let quiet = matches!(l.kind, model::LogKind::Note | model::LogKind::Detail);
                v_flex()
                    .gap_1()
                    .when(strong, |d| d.mt_1())
                    .child(
                        h_flex()
                            .gap_2()
                            .items_start()
                            .child(
                                div()
                                    .w(px(16.))
                                    .flex_shrink_0()
                                    .pt(px(2.))
                                    .flex()
                                    .justify_center()
                                    .when_some(icon, |d, i| d.child(i.small().text_color(color)))
                                    .when(l.kind == model::LogKind::Note, |d| {
                                        d.child(
                                            div()
                                                .mt(px(5.))
                                                .size(px(4.))
                                                .rounded_full()
                                                .bg(t.muted_foreground.opacity(0.6)),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .when(quiet, |d| d.text_xs().text_color(t.muted_foreground))
                                    .when(!quiet, |d| d.text_sm())
                                    .when(strong, |d| {
                                        d.font_weight(FontWeight::SEMIBOLD).text_color(color)
                                    })
                                    .when(l.kind == model::LogKind::Detail, |d| d.pl_2())
                                    .child(SharedString::from(l.text.clone())),
                            ),
                    )
                    .when_some(l.path.clone(), |v, p| {
                        let shown = p.clone();
                        v.child(
                            h_flex()
                                .pl(px(24.))
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_xs()
                                        .text_color(t.muted_foreground)
                                        .font_family(t.mono_font_family.clone())
                                        .child(shown),
                                )
                                .child(
                                    Button::new(("run-open", i))
                                        .xsmall()
                                        .ghost()
                                        .icon(super::lucide("folder-open"))
                                        .label("결과 폴더")
                                        .on_click(move |_, _, cx| {
                                            cx.open_with_system(std::path::Path::new(&p))
                                        }),
                                ),
                        )
                    })
            });
        Some(
            card(cx)
                .mb_4()
                .child(card_head(
                    h_flex().gap_2().child("실행").child(status),
                    vec![div()
                        .max_w(px(520.))
                        .truncate()
                        .text_xs()
                        .font_family(t.mono_font_family.clone())
                        .text_color(t.muted_foreground)
                        .child(args)
                        .into_any_element()],
                    cx,
                ))
                .child(
                    v_flex()
                        .id("run-log")
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .track_scroll(&self.log_scroll)
                        .px_4()
                        .py_3()
                        .gap_1p5()
                        .children(rows)
                        .when(job.running, |v| {
                            v.child(
                                h_flex()
                                    .gap_2()
                                    .text_xs()
                                    .text_color(State::Running.color(cx))
                                    .child(
                                        div()
                                            .w(px(16.))
                                            .flex()
                                            .justify_center()
                                            .child(status::mark(State::Running, cx)),
                                    )
                                    .child("실행 중…"),
                            )
                        }),
                )
                .into_any_element(),
        )
    }

    /// 검색어 · 만든 방법 필터를 거친 목록.
    fn shown<'a>(&self, rows: &'a [ScenarioRow], query: &str) -> Vec<&'a ScenarioRow> {
        model::visible(rows, query)
            .into_iter()
            .filter(|r| model::made_matches(r, self.made))
            .collect()
    }

    /// "새 시나리오": 손으로 기록 · AI로 기록 · 코드로 쓰기. 저장하면 만든 방법 태그가 붙어요.
    fn new_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        Button::new("new-scenario")
            .icon(IconName::Plus)
            .label("새 시나리오")
            .dropdown_menu(move |menu, _, _| {
                let items: [(&str, &str, Nav); 3] = [
                    ("손으로 기록", "hand", Nav::Live),
                    (
                        "AI로 기록",
                        "bot",
                        Nav::Ai(Some(model::Handoff {
                            mode: "scenario",
                            text: String::new(),
                            save: false,
                        })),
                    ),
                    ("코드로 쓰기", "file-code", Nav::NewScenario),
                ];
                let mut m = menu;
                for (label, icon, nav) in items {
                    let me = me.clone();
                    m = m.item(
                        PopupMenuItem::new(label)
                            .icon(super::lucide(icon))
                            .on_click(move |_, _, cx| {
                                let nav = nav.clone();
                                let _ = me.update(cx, |_, cx| cx.emit(nav));
                            }),
                    );
                }
                m
            })
            .into_any_element()
    }

    fn row(&self, s: &ScenarioRow, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let selected = self.sel.contains(&s.name);
        let running = self.job.running;
        let name = s.name.clone();
        let (toggle_name, run_name, edit_name) = (name.clone(), name.clone(), name.clone());
        let hover = cx.theme().muted.opacity(0.4);
        // 만든 방법 태그는 태그 줄 대신 제목 옆 배지로 보여요.
        let made_tag = model::made_by(&s.tags);
        let made = made_tag.map(|t| match t {
            model::TAG_HAND => ("hand", "손으로"),
            model::TAG_AI => ("bot", "AI로"),
            _ => ("file-code", "코드로"),
        });
        let recent = if s.recent.is_empty() {
            div()
                .text_xs()
                .text_color(muted)
                .child("기록 없음")
                .into_any_element()
        } else {
            h_flex()
                .gap(px(3.))
                .children(s.tones().into_iter().map(|t| {
                    // 실행 환경 문제는 앱 실패가 아니라 사람이 고칠 일 (종료 코드 2와 같은 색)
                    let c = match t {
                        Tone::Pass => State::Passed.color(cx),
                        Tone::Fail => State::Failed.color(cx),
                        Tone::Env => State::NeedsYou.color(cx),
                    };
                    div().w_2().h_3().rounded(px(2.)).bg(c)
                }))
                .into_any_element()
        };
        let env_last = s.last_env();
        let last = s.last.clone().map(|l| {
            let at = model::when(&l.at);
            h_flex()
                .gap_2()
                .child(if env_last {
                    status::pill(State::NeedsYou, "환경 문제", cx).into_any_element()
                } else {
                    status_badge(&l.result, cx).into_any_element()
                })
                .child(match l.dir {
                    Some(dir) => div()
                        .id(SharedString::from(format!("last-{name}")))
                        .cursor_pointer()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_xs()
                        .text_color(muted)
                        .hover(|s| s.text_color(gpui::blue()))
                        .child(at)
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::Run(dir.clone()))))
                        .into_any_element(),
                    None => super::mono(at, cx).text_color(muted).into_any_element(),
                })
        });
        h_flex()
            .id(SharedString::from(format!("row-{name}")))
            .group("scenario-row")
            .gap_4()
            .px_4()
            .py_2p5()
            .cursor_pointer()
            .when(selected, |r| r.bg(cx.theme().muted.opacity(0.7)))
            .when(!selected, |r| r.hover(move |st| st.bg(hover)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle(&toggle_name);
                cx.notify();
            }))
            .child(Checkbox::new(SharedString::from(format!("sel-{name}"))).checked(selected))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(if s.title.is_empty() {
                                        s.name.clone()
                                    } else {
                                        s.title.clone()
                                    }),
                            )
                            .when_some(made, |h, (icon, label)| {
                                h.child(
                                    h_flex()
                                        .flex_shrink_0()
                                        .gap_1()
                                        .px_1p5()
                                        .rounded_sm()
                                        .border_1()
                                        .border_color(cx.theme().border)
                                        .text_xs()
                                        .text_color(muted)
                                        .child(super::lucide(icon).xsmall())
                                        .child(label),
                                )
                            })
                            .when(s.flaky, |h| h.child(badge("불안정", BadgeTone::Warn, cx))),
                    )
                    .child(
                        h_flex()
                            .mt_0p5()
                            .gap_2()
                            .min_w_0()
                            .text_xs()
                            .text_color(muted)
                            .child(super::mono(s.name.clone(), cx).flex_shrink_0())
                            .children(s.tags.iter().filter(|t| Some(t.as_str()) != made_tag).map(
                                |t| {
                                    super::mono(t.clone(), cx)
                                        .flex_shrink_0()
                                        .px_1p5()
                                        .rounded_sm()
                                        .bg(cx.theme().muted)
                                        .text_color(cx.theme().foreground)
                                },
                            ))
                            .when(!s.description.is_empty(), |h| {
                                h.child(div().truncate().child(format!("· {}", s.description)))
                            }),
                    ),
            )
            .child(div().w(px(150.)).flex_shrink_0().child(recent))
            .child(div().w(px(190.)).flex_shrink_0().children(last))
            .child(
                h_flex()
                    .w(px(64.))
                    .flex_shrink_0()
                    .justify_end()
                    .gap_0p5()
                    .opacity(0.6)
                    .group_hover("scenario-row", |s| s.opacity(1.))
                    .child(
                        Button::new(SharedString::from(format!("run-{name}")))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Play)
                            .tooltip("이것만 실행")
                            .disabled(running)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.run(Some(run_name.clone()), window, cx)
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("edit-{name}")))
                            .ghost()
                            .xsmall()
                            .icon(super::lucide("pencil"))
                            .tooltip("편집")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.stop_propagation();
                                cx.emit(Nav::Edit {
                                    kind: "scenario",
                                    name: edit_name.clone(),
                                })
                            })),
                    ),
            )
            .into_any_element()
    }
}

fn notify(window: &mut Window, cx: &mut gpui::App, text: &str) {
    use gpui_component::WindowExt;
    window.push_notification(text.to_string(), cx);
}

impl Render for ScenariosView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.query.read(cx).value().to_string();
        let chosen = self.chosen().len();
        let running = self.job.running;
        let header = page_header(
            "시나리오",
            "줄 끝의 ▷로 하나만 돌리거나, 체크해서 여러 개를 한 번에 돌려요. 막대는 최근 10번 결과(왼쪽이 오래된 것, 노랑은 환경 문제)예요.",
            vec![
                Button::new("open-files")
                    .ghost()
                    .icon(super::lucide("file-code"))
                    .label("파일 편집")
                    .tooltip("시나리오 · 공통 단계 YAML을 직접 고친다")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Nav::Files)))
                    .into_any_element(),
                self.new_menu(cx),
            ],
            cx,
        );

        let made_labels = match &self.rows {
            Some(Ok(rows)) => model::made_labels(rows),
            _ => Vec::new(),
        };
        let (tags, visible_names): (Vec<String>, Vec<String>) = match &self.rows {
            Some(Ok(rows)) => (
                model::all_tags(rows),
                self.shown(rows, &query)
                    .iter()
                    .map(|r| r.name.clone())
                    .collect(),
            ),
            _ => (Vec::new(), Vec::new()),
        };
        let all_visible_sel =
            !visible_names.is_empty() && visible_names.iter().all(|n| self.sel.contains(n));
        let made_now = made_labels
            .iter()
            .find(|(f, _)| *f == self.made)
            .map(|(_, l)| l.clone())
            .unwrap_or_else(|| "전체".into());
        let run_btn = if running {
            Button::new("stop")
                .danger()
                .icon(IconName::Square)
                .label("멈추기")
                .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
                .into_any_element()
        } else {
            Button::new("run-chosen")
                .primary()
                .icon(IconName::Play)
                .label(if chosen == 0 {
                    "체크한 것 실행".to_string()
                } else {
                    format!("{chosen}개 실행")
                })
                .tooltip("체크한 시나리오를 차례로 돌려요 (하나만이면 줄 끝 ▷)")
                .loading(self.starting)
                .disabled(chosen == 0)
                .on_click(cx.listener(|this, _, window, cx| this.run(None, window, cx)))
                .into_any_element()
        };
        let me = cx.entity().downgrade();
        let toolbar = card(cx).mb_4().child(
            h_flex()
                .gap_3()
                .px_4()
                .py_2p5()
                .child(
                    Checkbox::new("sel-all")
                        .checked(all_visible_sel)
                        .tooltip("보이는 것 모두 고르기 / 풀기")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if all_visible_sel {
                                for n in &visible_names {
                                    this.sel.remove(n);
                                }
                            } else {
                                this.sel.extend(visible_names.iter().cloned());
                            }
                            cx.notify();
                        })),
                )
                .child(
                    div().w(px(260.)).child(
                        Input::new(&self.query)
                            .small()
                            .prefix(Icon::new(IconName::Search).small()),
                    ),
                )
                .when(!made_labels.is_empty(), |h| {
                    let me = me.clone();
                    let cur = self.made;
                    h.child(
                        Button::new("made-filter")
                            .small()
                            .ghost()
                            .label(format!("만든 방법: {made_now}"))
                            .dropdown_menu(move |menu, _, _| {
                                let mut m = menu;
                                for (f, label) in made_labels.clone() {
                                    let me = me.clone();
                                    m = m.item(
                                        PopupMenuItem::new(label).checked(cur == f).on_click(
                                            move |_, _, cx| {
                                                let _ = me.update(cx, |this, cx| {
                                                    this.made = f;
                                                    cx.notify();
                                                });
                                            },
                                        ),
                                    );
                                }
                                m
                            }),
                    )
                })
                .when(!tags.is_empty(), |h| {
                    let me = me.clone();
                    h.child(
                        Button::new("tag-pick")
                            .small()
                            .ghost()
                            .icon(super::lucide("tag"))
                            .label("태그로 고르기")
                            .tooltip("그 태그가 붙은 시나리오를 모두 체크해요")
                            .dropdown_menu(move |menu, _, _| {
                                let mut m = menu;
                                for t in tags.clone() {
                                    let me = me.clone();
                                    m = m.item(PopupMenuItem::new(t.clone()).on_click(
                                        move |_, _, cx| {
                                            let tag = t.clone();
                                            let _ = me.update(cx, |this, cx| {
                                                if let Some(Ok(rows)) = &this.rows {
                                                    let names: Vec<String> = rows
                                                        .iter()
                                                        .filter(|r| r.tags.contains(&tag))
                                                        .map(|r| r.name.clone())
                                                        .collect();
                                                    this.sel.extend(names);
                                                }
                                                cx.notify();
                                            });
                                        },
                                    ));
                                }
                                m
                            }),
                    )
                })
                .child(div().flex_1())
                .when(chosen > 0 && !running, |h| {
                    h.child(
                        Button::new("sel-clear")
                            .small()
                            .ghost()
                            .label(format!("{chosen}개 고름 · 풀기"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sel.clear();
                                cx.notify();
                            })),
                    )
                })
                .child(self.run_options(cx))
                .child(run_btn),
        );

        let body: AnyElement = match &self.rows {
            None => card(cx).child(empty("불러오는 중…", cx)).into_any_element(),
            Some(Err(e)) => card(cx)
                .child(empty(format!("불러오지 못함: {e}"), cx))
                .into_any_element(),
            Some(Ok(rows)) => {
                let vis = self.shown(rows, &query);
                if vis.is_empty() {
                    card(cx)
                        .child(empty(
                            if rows.is_empty() {
                                "시나리오가 없습니다 (scenarios/*.qa.yml)"
                            } else {
                                "맞는 시나리오가 없습니다"
                            },
                            cx,
                        ))
                        .into_any_element()
                } else {
                    let groups = model::groups(&vis);
                    v_flex()
                        .gap_3()
                        .children(groups.into_iter().map(|(g, items)| {
                            let folded = self.fold.contains(&g);
                            let all_sel = items.iter().all(|x| self.sel.contains(&x.name));
                            let sum = model::group_summary(&items);
                            let names: Vec<String> = items.iter().map(|x| x.name.clone()).collect();
                            let fold_key = g.clone();
                            card(cx)
                                .child(
                                    h_flex()
                                        .gap_3()
                                        .px_4()
                                        .py_2p5()
                                        .child(
                                            Checkbox::new(SharedString::from(format!("group-{g}")))
                                                .checked(all_sel)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    for n in &names {
                                                        if all_sel {
                                                            this.sel.remove(n);
                                                        } else {
                                                            this.sel.insert(n.clone());
                                                        }
                                                    }
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            h_flex()
                                                .id(SharedString::from(format!("fold-{g}")))
                                                .flex_1()
                                                .gap_2()
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if !this.fold.remove(&fold_key) {
                                                        this.fold.insert(fold_key.clone());
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(
                                                    Icon::new(if folded {
                                                        IconName::ChevronRight
                                                    } else {
                                                        IconName::ChevronDown
                                                    })
                                                    .small()
                                                    .text_color(cx.theme().muted_foreground),
                                                )
                                                .child(
                                                    super::mono(g.clone(), cx)
                                                        .text_sm()
                                                        .font_weight(FontWeight::SEMIBOLD),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(format!("{}개", items.len())),
                                                )
                                                .when(sum.failed > 0, |h| {
                                                    h.child(status::pill(
                                                        State::Failed,
                                                        format!("실패 {}", sum.failed),
                                                        cx,
                                                    ))
                                                })
                                                .when(sum.env > 0, |h| {
                                                    h.child(status::pill(
                                                        State::NeedsYou,
                                                        format!("환경 문제 {}", sum.env),
                                                        cx,
                                                    ))
                                                })
                                                // 펼쳐 있으면 줄마다 '통과'가 보여요 — 접혔을 때만 묶음 결과를 보여요
                                                .when(sum.all_passed && folded, |h| {
                                                    h.child(status::line(
                                                        State::Passed,
                                                        "모두 통과",
                                                        cx,
                                                    ))
                                                }),
                                        ),
                                )
                                .when(!folded, |c| {
                                    c.child(
                                        v_flex()
                                            .border_t_1()
                                            .border_color(cx.theme().border)
                                            .children(items.iter().enumerate().map(|(i, s)| {
                                                div()
                                                    .when(i > 0, |d| {
                                                        d.border_t_1()
                                                            .border_color(cx.theme().border)
                                                    })
                                                    .child(self.row(s, cx))
                                            })),
                                    )
                                })
                        }))
                        .into_any_element()
                }
            }
        };

        v_flex()
            .child(header)
            .child(toolbar)
            .children(self.job_card(cx))
            .child(body)
    }
}
