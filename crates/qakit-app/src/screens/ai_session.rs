//! 지난 AI QA 한 번 (R20, 웹 `AiSession.tsx`): 보고서 · 문제(사진 · 영상) · 진행 · MCP 도구 기록,
//! 통과한 단계로 시나리오 저장.

use std::path::PathBuf;

use gpui::{
    div, img, prelude::*, px, AnyElement, Context, Entity, EventEmitter, FontWeight, ObjectFit,
    PromptLevel, SharedString, Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{h_flex, v_flex, ActiveTheme, Disableable, Icon, IconName, Sizable};
use qakit_core::base::Workspace;
use qakit_core::py::Json;

use super::ai::{ai_secs, ai_when};
use super::panels::{JobWatch, SavePanel};
use super::{badge, card, card_head, empty, lucide, mono, BadgeTone, Nav};
use crate::state::model as app_model;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Events,
    Rows,
}

pub struct AiSessionView {
    ws: Workspace,
    dir: String,
    watch: Option<Entity<JobWatch>>,
    d: Option<Json>,
    error: Option<String>,
    tab: Tab,
    save: Option<Entity<SavePanel>>,
    starting: bool,
}

impl EventEmitter<Nav> for AiSessionView {}

fn f64_of(v: Option<&Json>) -> Option<f64> {
    match v {
        Some(Json::Float(f)) => Some(*f),
        Some(Json::Int(s)) => s.parse().ok(),
        _ => None,
    }
}

fn strs(v: Option<&Json>) -> Vec<String> {
    v.and_then(Json::as_list)
        .map(|l| l.iter().map(Json::py_str).collect())
        .unwrap_or_default()
}

/// `results/ai/<이름>`만 (다른 결과 폴더는 아님).
pub fn session_path(ws: &Workspace, dir: &str) -> Option<PathBuf> {
    let ai_root = ws.results_dir.join("ai").canonicalize().ok()?;
    qakit_core::ui_data::ui_safe_dir(ws, dir).filter(|d| d.parent() == Some(ai_root.as_path()))
}

impl AiSessionView {
    pub fn new(
        ws: Workspace,
        dir: String,
        watch: Option<Entity<JobWatch>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AiSessionView {
        let (ws2, dir2) = (ws.clone(), dir.clone());
        let task = cx.background_executor().spawn(async move {
            session_path(&ws2, &dir2).map(|d| qakit_core::ai::ai_session_info(&ws2, &d, true))
        });
        cx.spawn_in(window, async move |this, cx| {
            let r = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match r {
                    Some(d) => {
                        let has_events = d
                            .get("events")
                            .and_then(Json::as_list)
                            .is_some_and(|l| !l.is_empty());
                        this.tab = if has_events { Tab::Events } else { Tab::Rows };
                        this.d = Some(d);
                        this.ensure_save(window, cx);
                    }
                    None => this.error = Some("결과 폴더 없음".into()),
                }
                cx.notify();
            });
        })
        .detach();
        AiSessionView {
            ws,
            dir,
            watch,
            d: None,
            error: None,
            tab: Tab::Rows,
            save: None,
            starting: false,
        }
    }

    /// 작업이 준비되기 전에 열렸으면 나중에 받아요.
    pub fn set_watch(&mut self, w: Entity<JobWatch>, window: &mut Window, cx: &mut Context<Self>) {
        self.watch = Some(w);
        self.ensure_save(window, cx);
        cx.notify();
    }

    /// AI가 통과한 단계가 있으면 저장 칸을 만들어요.
    fn ensure_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(d), Some(w)) = (&self.d, self.watch.clone()) else {
            return;
        };
        let n = strs(d.get("stepList")).len();
        if self.save.is_some() || n == 0 {
            return;
        }
        let (ws, dir) = (self.ws.clone(), self.dir.clone());
        let p = cx.new(|cx| {
            let mut p = SavePanel::new(
                ws,
                w,
                Some(dir),
                "AI가 통과한 단계 → 재생 통과해야 저장",
                super::model::TAG_AI,
                window,
                cx,
            );
            p.steps_count = n;
            p
        });
        cx.subscribe(&p, |_, _, nav: &Nav, cx| cx.emit(nav.clone()))
            .detach();
        self.save = Some(p);
    }

    fn path(&self) -> PathBuf {
        self.ws.results_dir.join(&self.dir)
    }

    /// 이 결과를 바탕으로 AI가 화면 · 앱 소스를 보며 시나리오를 만들어요 (`scenarioFromSession`).
    fn scenario_from_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.watch.clone() else { return };
        let goal = self
            .d
            .as_ref()
            .and_then(|d| d.get_str("goal"))
            .map(String::from);
        let answer = window.prompt(
            PromptLevel::Info,
            "이 AI QA 결과로 시나리오를 만들까요?",
            Some("AI가 앱 화면과 소스를 보며 시나리오를 만듭니다. AI 계정 사용량이 듭니다."),
            &["시작", "취소"],
            cx,
        );
        let s = app_model(cx).read(cx).settings.clone();
        let dir = self.dir.clone();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let body = Json::from_pairs([
                (
                    "goal",
                    Json::str(format!(
                        "AI QA 결과에서 확인된 흐름을 재사용 시나리오로{}",
                        goal.map(|g| format!(" (그때 목표: {g})"))
                            .unwrap_or_default()
                    )),
                ),
                ("mode", Json::str("scenario")),
                ("fromSession", Json::str(&dir)),
                ("readSource", Json::Bool(true)),
                ("engine", Json::str("claude")),
                ("minutes", Json::int(s.ai_minutes)),
                ("turns", Json::int(60)),
            ]);
            let _ = this.update(cx, |this, cx| {
                this.starting = true;
                cx.notify();
            });
            let jobs = cx.update(|_, cx| w.read(cx).jobs.clone()).ok();
            let Some(jobs) = jobs else { return };
            let r = cx
                .background_executor()
                .spawn(async move { jobs.ai_start(&body) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.starting = false;
                match r {
                    Ok(_) => cx.emit(Nav::Ai(None)),
                    Err(e) => this.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn file_btn(&self, id: &'static str, name: &str) -> AnyElement {
        let p = self.path().join(name);
        Button::new(id)
            .xsmall()
            .ghost()
            .label(name.to_string())
            .on_click(move |_, _, cx| cx.open_with_system(&p))
            .into_any_element()
    }

    fn render_rows(&self, d: &Json, cx: &gpui::App) -> AnyElement {
        let t = cx.theme();
        let mono_f = t.mono_font_family.clone();
        let rows = d
            .get("rows")
            .and_then(Json::as_list)
            .cloned()
            .unwrap_or_default();
        if rows.is_empty() {
            return empty("도구 기록 없음", cx).into_any_element();
        }
        v_flex()
            .gap_1p5()
            .children(rows.iter().map(|r| {
                let ok = r.get("ok").is_some_and(Json::truthy);
                let args = r.get("args").map(|a| a.dumps(None)).unwrap_or_default();
                let summary = r.get_str("summary").unwrap_or_default();
                let head: Vec<&str> = summary.lines().take(3).collect();
                v_flex()
                    .text_xs()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .child(
                                Icon::new(if ok {
                                    IconName::CircleCheck
                                } else {
                                    IconName::CircleX
                                })
                                .xsmall()
                                .text_color(if ok {
                                    t.success
                                } else {
                                    t.danger
                                }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(mono_f.clone())
                                    .text_color(t.muted_foreground)
                                    .child(
                                        r.get_str("at")
                                            .and_then(|a| a.get(11..19))
                                            .unwrap_or_default()
                                            .to_string(),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(r.get_str("tool").unwrap_or_default().to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(mono_f.clone())
                                    .text_color(t.muted_foreground)
                                    .child(args),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(mono_f.clone())
                                    .text_color(t.muted_foreground)
                                    .child(format!(
                                        "{}s",
                                        r.get("seconds").map(Json::py_str).unwrap_or_default()
                                    )),
                            ),
                    )
                    .when_some(r.get_str("why").filter(|w| !w.is_empty()), |v, w| {
                        v.child(
                            div()
                                .ml_5()
                                .text_color(t.muted_foreground)
                                .child(format!("— {w}")),
                        )
                    })
                    .when(!ok, |v| {
                        v.child(
                            div()
                                .ml_5()
                                .font_family(mono_f.clone())
                                .text_color(t.danger)
                                .child(head.join("\n")),
                        )
                    })
            }))
            .into_any_element()
    }

    fn render_events(&self, d: &Json, cx: &gpui::App) -> AnyElement {
        let t = cx.theme();
        let evs = d
            .get("events")
            .and_then(Json::as_list)
            .cloned()
            .unwrap_or_default();
        if evs.is_empty() {
            return empty("AI 출력 기록 없음 (UI에서 시작한 AI QA에만 남음)", cx)
                .into_any_element();
        }
        v_flex()
            .gap_1p5()
            .children(evs.iter().map(|e| {
                let kind = e.get_str("kind").unwrap_or_default();
                let icon: Icon = match kind {
                    "tool" => lucide("wrench"),
                    "text" => lucide("message-square"),
                    "error" => IconName::CircleX.into(),
                    _ => IconName::Info.into(),
                };
                h_flex()
                    .gap_2()
                    .items_start()
                    .text_sm()
                    .child(icon.xsmall().text_color(if kind == "error" {
                        t.danger
                    } else {
                        t.muted_foreground
                    }))
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .when(kind == "tool", |d| {
                                        d.font_family(t.mono_font_family.clone())
                                            .text_xs()
                                            .text_color(t.muted_foreground)
                                    })
                                    .when(kind == "error", |d| d.text_color(t.danger))
                                    .child(SharedString::from(
                                        e.get_str("text").unwrap_or_default().to_string(),
                                    )),
                            )
                            .when_some(e.get_str("why").filter(|w| !w.is_empty()), |v, w| {
                                v.child(
                                    div()
                                        .text_xs()
                                        .text_color(t.muted_foreground)
                                        .child(format!("— {w}")),
                                )
                            }),
                    )
            }))
            .into_any_element()
    }
}

impl Render for AiSessionView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let back = Button::new("ais-back")
            .ghost()
            .small()
            .icon(IconName::ArrowLeft)
            .label("결과")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Nav::AiLog)));
        let Some(d) = self.d.clone() else {
            return v_flex()
                .gap_4()
                .child(h_flex().child(back))
                .child(card(cx).w_full().child(empty(
                    match &self.error {
                        Some(e) => format!("불러오지 못함: {e}"),
                        None => "불러오는 중…".into(),
                    },
                    cx,
                )))
                .into_any_element();
        };
        let issues_n = f64_of(d.get("issues")).unwrap_or(0.) as i64;
        let report = d.get_str("report").map(String::from);
        let steps = strs(d.get("stepList"));
        let saved = strs(d.get("saved"));
        let issue_list = d
            .get("issueList")
            .and_then(Json::as_list)
            .cloned()
            .unwrap_or_default();
        let evs_n = d
            .get("events")
            .and_then(Json::as_list)
            .map(|l| l.len())
            .unwrap_or(0);
        let rows_n = d
            .get("rows")
            .and_then(Json::as_list)
            .map(|l| l.len())
            .unwrap_or(0);
        let meta: Vec<String> = [
            Some(ai_when(d.get_str("started"))),
            f64_of(d.get("seconds")).map(|s| ai_secs(Some(s))),
            Some(format!(
                "{} · {}",
                d.get_str("client").unwrap_or("AI"),
                d.get_str("via").unwrap_or("MCP")
            )),
            Some(format!(
                "도구 {}번{}",
                d.get("calls").map(Json::py_str).unwrap_or_default(),
                match f64_of(d.get("failed")) {
                    Some(f) if f > 0. => format!(" (실패 {})", f as i64),
                    _ => String::new(),
                }
            )),
            f64_of(d.get("turns")).map(|n| format!("AI 응답 {}번", n as i64)),
            f64_of(d.get("cost")).map(|c| format!("${c:.3} 상당")),
            Some(format!("results/{}", self.dir)),
        ]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect();
        let dir_path = self.path();
        let tab = self.tab;
        let tab_btn = |id: &'static str, label: String, me: Tab, cx: &mut Context<Self>| {
            Button::new(id)
                .xsmall()
                .label(label)
                .when(tab == me, |b| b.primary())
                .when(tab != me, |b| b.ghost())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = me;
                    cx.notify();
                }))
                .into_any_element()
        };
        let tabs = h_flex()
            .gap_0p5()
            .child(tab_btn(
                "ais-events",
                format!("진행 {evs_n}"),
                Tab::Events,
                cx,
            ))
            .child(tab_btn(
                "ais-rows",
                format!("도구 기록 {rows_n}"),
                Tab::Rows,
                cx,
            ));
        v_flex()
            .gap_2()
            .child(h_flex().child(back))
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(d.get_str("goal").unwrap_or("AI QA (터미널에서 연결)").to_string()),
                    )
                    .child(if issues_n > 0 {
                        badge(format!("문제 {issues_n}"), BadgeTone::Bad, cx).into_any_element()
                    } else if report.is_some() {
                        badge("문제 없음", BadgeTone::Muted, cx).into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .child(div().flex_1())
                    .when(report.is_some() || !steps.is_empty(), |h| {
                        h.child(
                            Button::new("ais-make-scenario")
                                .primary()
                                .small()
                                .icon(IconName::Bot)
                                .label("이 결과로 시나리오 만들기")
                                .tooltip("이 결과를 바탕으로 AI가 화면·앱 소스를 보며 시나리오를 만든다")
                                .loading(self.starting)
                                .disabled(self.watch.is_none())
                                .on_click(cx.listener(|this, _, w, cx| this.scenario_from_session(w, cx))),
                        )
                    }),
            )
            .child(
                h_flex()
                    .mb_4()
                    .gap_x_5()
                    .flex_wrap()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .children(meta),
            )
            .when_some(self.error.clone(), |v, e| v.child(div().text_xs().text_color(t.danger).child(e)))
            .child(
                h_flex()
                    .flex_wrap()
                    .items_start()
                    .gap_5()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(420.))
                            .gap_5()
                            .child(
                                card(cx)
                                    .child(card_head(
                                        h_flex().gap_1p5().child(Icon::new(IconName::FileText).small()).child("보고서"),
                                        if report.is_some() {
                                            vec![self.file_btn("ais-report-md", "report.md")]
                                        } else {
                                            vec![]
                                        },
                                        cx,
                                    ))
                                    .child(match &report {
                                        Some(r) => div()
                                            .p_4()
                                            .text_sm()
                                            .line_height(px(22.))
                                            .child(SharedString::from(r.clone()))
                                            .into_any_element(),
                                        None => empty("보고서 없음 — 터미널의 AI가 연결했거나, 끝나기 전에 멈췄습니다", cx)
                                            .into_any_element(),
                                    }),
                            )
                            .child(
                                card(cx)
                                    .child(card_head(tabs, vec![], cx))
                                    .child(
                                        div()
                                            .id("ais-log")
                                            .max_h(px(480.))
                                            .overflow_y_scroll()
                                            .p_4()
                                            .child(match tab {
                                                Tab::Events => self.render_events(&d, cx),
                                                Tab::Rows => self.render_rows(&d, cx),
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .w(px(380.))
                            .flex_shrink_0()
                            .gap_5()
                            .child(
                                card(cx)
                                    .child(card_head(
                                        h_flex()
                                            .gap_1p5()
                                            .child(lucide("bug").small())
                                            .child(format!("문제 {}", issue_list.len())),
                                        if issue_list.is_empty() {
                                            vec![]
                                        } else {
                                            vec![self.file_btn("ais-issues-md", "issues.md")]
                                        },
                                        cx,
                                    ))
                                    .child(if issue_list.is_empty() {
                                        empty("AI가 보고한 문제가 없습니다", cx).into_any_element()
                                    } else {
                                        v_flex()
                                            .children(issue_list.iter().enumerate().map(|(i, x)| {
                                                let sev = x.get_str("severity").unwrap_or_default().to_string();
                                                let tone = match sev.as_str() {
                                                    "높음" => BadgeTone::Bad,
                                                    "중간" => BadgeTone::Warn,
                                                    _ => BadgeTone::Muted,
                                                };
                                                let shot = x.get_str("screenshot").map(|s| dir_path.join(s));
                                                let video = x.get_str("video").map(|s| dir_path.join(s));
                                                v_flex()
                                                    .gap_2()
                                                    .p_4()
                                                    .when(i > 0, |v| v.border_t_1().border_color(t.border))
                                                    .child(
                                                        h_flex()
                                                            .gap_2()
                                                            .child(badge(sev, tone, cx))
                                                            .child(
                                                                div()
                                                                    .text_sm()
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .child(x.get_str("title").unwrap_or_default().to_string()),
                                                            ),
                                                    )
                                                    .child(v_flex().gap_0p5().children(
                                                        strs(x.get("steps")).into_iter().enumerate().map(|(j, s)| {
                                                            h_flex()
                                                                .gap_1()
                                                                .items_start()
                                                                .text_xs()
                                                                .child(format!("{}.", j + 1))
                                                                .child(mono(s, cx))
                                                        }),
                                                    ))
                                                    .child(
                                                        div().text_xs().child(format!(
                                                            "기대  {}",
                                                            x.get_str("expected").unwrap_or_default()
                                                        )),
                                                    )
                                                    .child(
                                                        div().text_xs().child(format!(
                                                            "실제  {}",
                                                            x.get_str("actual").unwrap_or_default()
                                                        )),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .gap_2()
                                                            .items_start()
                                                            .when_some(shot.filter(|p| p.exists()), |h, p| {
                                                                let p2 = p.clone();
                                                                h.child(
                                                                    div()
                                                                        .id(("ais-shot", i))
                                                                        .w(px(144.))
                                                                        .h(px(300.))
                                                                        .p_1()
                                                                        .rounded_lg()
                                                                        .bg(gpui::black())
                                                                        .cursor_pointer()
                                                                        .on_click(move |_, _, cx| cx.open_with_system(&p2))
                                                                        .child(img(p).size_full().object_fit(ObjectFit::Contain)),
                                                                )
                                                            })
                                                            .when_some(video.filter(|p| p.exists()), |h, p| {
                                                                h.child(
                                                                    Button::new(("ais-video", i))
                                                                        .xsmall()
                                                                        .icon(IconName::Play)
                                                                        .label("보고 직전 영상")
                                                                        .on_click(move |_, _, cx| cx.open_with_system(&p)),
                                                                )
                                                            }),
                                                    )
                                            }))
                                            .into_any_element()
                                    }),
                            )
                            .child(
                                card(cx)
                                    .child(card_head(
                                        h_flex()
                                            .gap_1p5()
                                            .child(lucide("list-checks").small())
                                            .child(format!("AI가 통과한 단계 {}", steps.len())),
                                        vec![div()
                                            .text_xs()
                                            .text_color(t.muted_foreground)
                                            .child(if d.get("fromLaunch").is_some_and(Json::truthy) {
                                                "마지막 launch부터"
                                            } else {
                                                "launch 기록 없음"
                                            })
                                            .into_any_element()],
                                        cx,
                                    ))
                                    .child(if steps.is_empty() {
                                        empty("통과한 조작 단계가 없습니다", cx).into_any_element()
                                    } else {
                                        v_flex()
                                            .id("ais-steps")
                                            .max_h(px(224.))
                                            .overflow_y_scroll()
                                            .p_4()
                                            .gap_0p5()
                                            .children(steps.iter().enumerate().map(|(i, s)| {
                                                h_flex()
                                                    .gap_1p5()
                                                    .items_start()
                                                    .text_xs()
                                                    .child(
                                                        div()
                                                            .w(px(20.))
                                                            .text_right()
                                                            .text_color(t.muted_foreground)
                                                            .child(format!("{}.", i + 1)),
                                                    )
                                                    .child(mono(s.clone(), cx))
                                            }))
                                            .into_any_element()
                                    })
                                    .when(!saved.is_empty(), |c| {
                                        c.child(
                                            h_flex()
                                                .flex_wrap()
                                                .gap_1()
                                                .px_4()
                                                .py_2()
                                                .border_t_1()
                                                .border_color(t.border)
                                                .text_xs()
                                                .child("AI가 저장한 시나리오:")
                                                .children(saved.into_iter().enumerate().map(|(i, s)| {
                                                    let n = s.clone();
                                                    Button::new(("ais-saved", i))
                                                        .xsmall()
                                                        .ghost()
                                                        .label(s)
                                                        .on_click(cx.listener(move |_, _, _, cx| {
                                                            cx.emit(Nav::Edit { kind: "scenario", name: n.clone() })
                                                        }))
                                                })),
                                        )
                                    }),
                            )
                            .children(self.save.clone()),
                    ),
            )
            .into_any_element()
    }
}
