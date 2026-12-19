//! 결과 상세 (R17, 웹 `RunDetail.tsx`): 요약 · 단계별 시간 · 로그 끝 400줄(비밀값 가림) · 스크린샷 · 화면 구조 파일,
//! 녹화 영상은 "영상 열기"로 맥 기본 플레이어에서 열어요(Q7).

use std::path::PathBuf;

use gpui::{
    div, img, prelude::*, px, AnyElement, Context, Entity, EventEmitter, FontWeight, ObjectFit,
    PromptLevel, SharedString, Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{h_flex, v_flex, ActiveTheme, Disableable, Icon, IconName, Sizable};
use qakit_core::base::Workspace;
use qakit_core::py::Json;
use qakit_core::ui_data::UiFile;

use super::model::{self, RunRow, Timing};
use super::panels::JobWatch;
use super::{badge, card, card_head, empty, mono, pre, status_badge, BadgeTone, Nav};
use crate::state::model as app_model;

/// 스크린샷 칸 안의 그림 너비 (오른쪽 칸 320 − 여백).
const SHOT_W: f32 = 276.;

/// PNG 머리에서 높이 ÷ 너비.
fn png_ratio(path: &std::path::Path) -> Option<f32> {
    use std::io::Read;
    let mut head = [0u8; 24];
    std::fs::File::open(path).ok()?.read_exact(&mut head).ok()?;
    if &head[1..4] != b"PNG" {
        return None;
    }
    let w = u32::from_be_bytes(head[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(head[20..24].try_into().ok()?);
    (w > 0).then(|| h as f32 / w as f32)
}

struct Detail {
    summary: Option<String>,
    log: String,
    timing_head: Option<String>,
    timings: Vec<Timing>,
    images: Vec<String>,
    videos: Vec<String>,
    dumps: Vec<String>,
}

/// AI가 고친 초안 (`.qakit/drafts/<이름>.qa.yml` + 옆 `<이름>.fix.json`, MCP `propose_fix`).
#[derive(Clone)]
struct Fix {
    changes: String,
    /// AI가 남길 때 새로 켠 앱에서 재생이 통과했나
    passed: bool,
    /// 고친 AI 세션 (결과 폴더 기준)
    session: Option<String>,
    diff: Vec<(char, String)>,
}

fn fix_meta_path(ws: &Workspace, name: &str) -> PathBuf {
    qakit_core::ui_data::draft_path(ws, name)
        .with_extension("")
        .with_extension("fix.json")
}

fn load_fix(ws: &Workspace, name: &str) -> Option<Fix> {
    let read = |p: &std::path::Path| qakit_core::py::read_text(p).ok();
    let meta = Json::loads(&read(&fix_meta_path(ws, name))?)?;
    let new = read(&qakit_core::ui_data::draft_path(ws, name))?;
    let old = read(&ws.root.join("scenarios").join(format!("{name}.qa.yml"))).unwrap_or_default();
    Some(Fix {
        changes: meta.get_str("changes").unwrap_or_default().to_string(),
        passed: meta.get("passed").is_some_and(Json::truthy),
        session: meta.get_str("session").map(String::from),
        diff: model::line_diff(&old, &new),
    })
}

pub struct RunDetailView {
    ws: Workspace,
    dir: String,
    folder: Option<PathBuf>,
    detail: Option<Result<Detail, String>>,
    meta: Option<RunRow>,
    file: Option<(String, String)>,
    watch: Option<Entity<JobWatch>>,
    /// 실패한 시나리오가 아직 scenarios/에 있나 (AI로 고치기를 보일지)
    has_scenario: bool,
    fix: Option<Fix>,
    /// 고치기 · 재생 확인 · 원본 바꾸기를 하는 중
    working: bool,
    msg: Option<(bool, String)>,
}

impl EventEmitter<Nav> for RunDetailView {}

fn list(v: &Json, k: &str) -> Vec<String> {
    v.get(k)
        .and_then(Json::as_list)
        .map(|l| l.iter().map(Json::py_str).collect())
        .unwrap_or_default()
}

impl RunDetailView {
    pub fn new(
        ws: Workspace,
        dir: String,
        watch: Option<Entity<JobWatch>>,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(w) = &watch {
            cx.observe(w, |_, _, cx| cx.notify()).detach();
        }
        let mut v = RunDetailView {
            folder: qakit_core::ui_data::ui_safe_dir(&ws, &dir),
            ws,
            dir,
            detail: None,
            meta: None,
            file: None,
            watch,
            has_scenario: false,
            fix: None,
            working: false,
            msg: None,
        };
        v.load(cx);
        v
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let (ws, dir) = (self.ws.clone(), self.dir.clone());
        let task = cx.background_executor().spawn(async move {
            let detail = qakit_core::ui_data::ui_run_detail(&ws, &dir).map(|v| Detail {
                summary: v.get_str("summary").map(String::from),
                log: v.get_str("log").unwrap_or("").to_string(),
                timing_head: v.get_str("timingHead").map(String::from),
                timings: model::parse_timings(v.get("timings")),
                images: list(&v, "images"),
                videos: list(&v, "videos"),
                dumps: list(&v, "dumps"),
            });
            let meta = qakit_core::ui_data::ui_runs(&ws, 300)
                .as_list()
                .and_then(|l| {
                    l.iter()
                        .filter_map(RunRow::from_json)
                        .find(|r| r.dir == dir)
                });
            let name = meta.as_ref().map(|m| m.name.clone()).unwrap_or_default();
            let has = !name.is_empty()
                && ws
                    .root
                    .join("scenarios")
                    .join(format!("{name}.qa.yml"))
                    .exists();
            let fix = has.then(|| load_fix(&ws, &name)).flatten();
            (detail, meta, has, fix)
        });
        cx.spawn(async move |this, cx| {
            let (detail, meta, has, fix) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.detail = Some(detail.ok_or_else(|| "결과 폴더가 없습니다".to_string()));
                this.meta = meta;
                this.has_scenario = has;
                this.fix = fix;
                cx.notify();
            });
        })
        .detach();
    }

    /// 기기 · 작업이 이 화면보다 늦게 준비되면 그때 받아요 (재생 확인 · AI로 고치기).
    pub fn set_watch(&mut self, watch: Entity<JobWatch>, cx: &mut Context<Self>) {
        // 초안 재생이 돌고 끝나는 것을 보여 줘요.
        cx.observe(&watch, |_, _, cx| cx.notify()).detach();
        self.watch = Some(watch);
        cx.notify();
    }

    fn scenario_name(&self) -> Option<String> {
        self.meta.as_ref().map(|m| m.name.clone())
    }

    /// 실패한 시나리오를 AI가 고친 초안으로 (원본은 그대로, 사람이 비교 · 재생 확인 뒤 바꿔요).
    fn heal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(w), Some(name)) = (self.watch.clone(), self.scenario_name()) else {
            return;
        };
        let answer = window.prompt(
            PromptLevel::Info,
            &format!("AI가 {name}을(를) 고쳐 볼까요?"),
            Some(
                "실패한 까닭을 보고, 앱이 바뀌어 대상이나 경로가 달라졌으면 고친 초안을 만듭니다. \
                 원본은 그대로 두고, 여기서 비교하고 재생해 본 뒤 바꿉니다. 앱 버그로 보이면 고치지 않고 보고합니다. \
                 AI 계정 사용량이 듭니다.",
            ),
            &["시작", "취소"],
            cx,
        );
        let s = app_model(cx).read(cx).settings.clone();
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let mut body = vec![
                (
                    "goal",
                    Json::str(format!("실패하는 시나리오 {name} 고치기")),
                ),
                ("mode", Json::str("heal")),
                ("name", Json::str(&name)),
                ("readSource", Json::Bool(s.ai_read_source)),
                ("engine", Json::str("claude")),
                ("minutes", Json::int(s.ai_minutes)),
                ("turns", Json::int(80)),
            ];
            if !s.ai_model.is_empty() {
                body.push(("model", Json::str(&s.ai_model)));
            }
            if !s.ai_effort.is_empty() {
                body.push(("effort", Json::str(&s.ai_effort)));
            }
            let body = Json::from_pairs(body);
            let _ = this.update(cx, |this, cx| {
                this.working = true;
                cx.notify();
            });
            let Ok(jobs) = cx.update(|_, cx| w.read(cx).jobs.clone()) else {
                return;
            };
            let r = cx
                .background_executor()
                .spawn(async move { jobs.ai_start(&body) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.working = false;
                match r {
                    Ok(_) => cx.emit(Nav::Ai(None)),
                    Err(e) => this.msg = Some((false, e)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 고친 초안 다루기: 재생 확인(`verify`) · 원본 바꾸기(`publish`) · 버리기(`discard`).
    fn fix_action(&mut self, what: &'static str, cx: &mut Context<Self>) {
        let Some(name) = self.scenario_name() else {
            return;
        };
        if what == "discard" {
            let _ = std::fs::remove_file(qakit_core::ui_data::draft_path(&self.ws, &name));
            let _ = std::fs::remove_file(fix_meta_path(&self.ws, &name));
            self.fix = None;
            self.msg = Some((true, "고친 초안을 버렸어요".into()));
            cx.notify();
            return;
        }
        let Some(w) = self.watch.clone() else { return };
        let jobs = w.read(cx).jobs.clone();
        let ws = self.ws.clone();
        self.working = true;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            if what == "verify" {
                // 재생 중 · 통과 · 실패는 칸 머리 표시가 따라가요 (글은 남기지 않아요)
                jobs.verify_draft(&name).map(|_| String::new())
            } else {
                jobs.publish_draft(&name, true).map(|_| {
                    let _ = std::fs::remove_file(fix_meta_path(&ws, &name));
                    format!("scenarios/{name}.qa.yml을 고친 초안으로 바꿨어요")
                })
            }
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, cx| {
                this.working = false;
                if what == "publish" && r.is_ok() {
                    this.fix = None;
                }
                this.msg = match r {
                    Ok(m) if m.is_empty() => None,
                    Ok(m) => Some((true, m)),
                    Err(e) => Some((false, e)),
                };
                cx.notify();
            });
        })
        .detach();
    }

    /// 실패한 결과 위 칸: AI로 고치기, 고친 초안이 있으면 비교 · 재생 확인 · 원본 바꾸기.
    fn render_heal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let meta = self.meta.as_ref()?;
        if meta.kind != "run"
            || (meta.result == "Passed" && self.fix.is_none())
            || !self.has_scenario
        {
            return None;
        }
        let t = cx.theme().clone();
        let name = meta.name.clone();
        let (run_draft, run_running, run_code) = self
            .watch
            .as_ref()
            .map(|w| {
                let r = &w.read(cx).run;
                (r.draft.clone(), r.running, r.code)
            })
            .unwrap_or_default();
        let ai_busy = self.watch.as_ref().is_some_and(|w| w.read(cx).ai_running);
        let msg = self.msg.clone().map(|(ok, m)| {
            div()
                .text_xs()
                .text_color(if ok { t.muted_foreground } else { t.danger })
                .child(m)
        });
        let card_el = match &self.fix {
            None => card(cx)
                .child(card_head(
                    "AI로 고치기",
                    vec![Button::new("heal")
                        .small()
                        .primary()
                        .icon(IconName::Bot)
                        .label("AI로 고치기")
                        .disabled(self.working || self.watch.is_none() || ai_busy)
                        .tooltip(if ai_busy { "AI가 다른 일을 하는 중" } else { "AI 계정 사용량이 듭니다" })
                        .on_click(cx.listener(|this, _, w, cx| this.heal(w, cx)))
                        .into_any_element()],
                    cx,
                ))
                .child(
                    v_flex()
                        .p_4()
                        .gap_2()
                        .text_sm()
                        .text_color(t.muted_foreground)
                        .child(
                            "앱이 바뀌어 대상(ID · 라벨)이나 지나가는 화면이 달라져 실패했으면 AI가 고친 초안을 만들어요. \
                             원본은 그대로 두고, 여기서 비교하고 재생해 본 뒤 바꿔요. 앱 버그로 보이면 고치지 않고 보고해요.",
                        )
                        .children(msg),
                ),
            Some(f) => {
                let verified = run_draft.as_deref() == Some(name.as_str()) && !run_running && run_code == Some(0);
                let verifying = run_draft.as_deref() == Some(name.as_str()) && run_running;
                let verify_failed = run_draft.as_deref() == Some(name.as_str())
                    && !run_running
                    && run_code.is_some_and(|c| c != 0);
                let state = if verifying {
                    badge("재생 중…", BadgeTone::Muted, cx).into_any_element()
                } else if verified {
                    badge("재생 통과 — 바꿀 수 있어요", BadgeTone::Muted, cx).into_any_element()
                } else if verify_failed {
                    badge("재생 실패", BadgeTone::Bad, cx).into_any_element()
                } else if f.passed {
                    badge("AI 재생 통과", BadgeTone::Muted, cx).into_any_element()
                } else {
                    badge("AI 재생 실패", BadgeTone::Warn, cx).into_any_element()
                };
                let session = f.session.clone();
                card(cx)
                    .child(card_head("AI가 고친 초안", vec![state], cx))
                    .child(
                        v_flex()
                            .p_4()
                            .gap_3()
                            .when(!f.changes.is_empty(), |v| {
                                v.child(div().text_sm().child(f.changes.clone()))
                            })
                            .child(
                                v_flex()
                                    .p_2()
                                    .rounded_md()
                                    .bg(t.muted)
                                    .font_family(t.mono_font_family.clone())
                                    .text_xs()
                                    .children(f.diff.iter().map(|(m, line)| {
                                        let color = match m {
                                            '+' => t.success,
                                            '-' => t.danger,
                                            _ => t.muted_foreground,
                                        };
                                        div()
                                            .text_color(color)
                                            .child(SharedString::from(format!("{m} {line}")))
                                    })),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .flex_wrap()
                                    .child(
                                        Button::new("fix-verify")
                                            .small()
                                            .icon(IconName::Play)
                                            .label("재생 확인")
                                            .disabled(self.working || verifying || self.watch.is_none())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.fix_action("verify", cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("fix-publish")
                                            .small()
                                            .primary()
                                            .label("원본 바꾸기")
                                            .disabled(self.working || !verified)
                                            .tooltip("재생 확인이 통과해야 바꿀 수 있어요")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.fix_action("publish", cx)
                                            })),
                                    )
                                    .child(
                                        Button::new("fix-discard")
                                            .small()
                                            .ghost()
                                            .label("초안 버리기")
                                            .disabled(self.working || verifying)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.fix_action("discard", cx)
                                            })),
                                    )
                                    .when_some(session, |h, s| {
                                        h.child(
                                            Button::new("fix-session")
                                                .small()
                                                .ghost()
                                                .label("AI 보고서")
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    cx.emit(Nav::AiSession(s.clone()))
                                                })),
                                        )
                                    }),
                            )
                            .children(msg),
                    )
            }
        };
        Some(card_el.into_any_element())
    }

    fn open_file(&mut self, name: String, cx: &mut Context<Self>) {
        let text = match qakit_core::ui_data::ui_file(&self.ws, &self.dir, &name) {
            Some(UiFile::Text(t)) => t,
            Some(_) => "(글 파일이 아닙니다)".into(),
            None => "(파일을 열지 못함)".into(),
        };
        self.file = Some((name, text));
        cx.notify();
    }

    fn timings(&self, d: &Detail, cx: &mut Context<Self>) -> AnyElement {
        if d.timings.is_empty() {
            return empty(
                "단계별 시간이 없습니다 (상주 실행기로 돈 실행에만 남음)",
                cx,
            )
            .into_any_element();
        }
        let max = d.timings.iter().map(|t| t.seconds).fold(1.0_f64, f64::max);
        let muted = cx.theme().muted_foreground;
        v_flex()
            .p_4()
            .gap_1()
            .children(d.timings.iter().map(|t| {
                let color = if t.name.starts_with('앱') {
                    cx.theme().warning
                } else {
                    cx.theme().foreground.opacity(0.7)
                };
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        mono(format!("{:.1}s", t.seconds), cx)
                            .w(px(56.))
                            .text_right()
                            .text_color(muted),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .pl(px(t.depth as f32 * 14.))
                            .child(
                                h_flex()
                                    .gap_1()
                                    .min_w_0()
                                    .child(
                                        mono(t.name.clone(), cx)
                                            .truncate()
                                            .when(t.name.starts_with('▸'), |d| {
                                                d.font_weight(FontWeight::MEDIUM)
                                            }),
                                    )
                                    .when(t.interrupts > 0.0, |h| {
                                        h.child(
                                            div().text_xs().text_color(muted).child(format!(
                                                "(끼어드는 화면 {}s)",
                                                t.interrupts
                                            )),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .mt_0p5()
                                    .h_1()
                                    .rounded_full()
                                    .bg(cx.theme().muted)
                                    .child(
                                        div()
                                            .h_1()
                                            .rounded_full()
                                            .bg(color)
                                            .w(gpui::relative((t.seconds / max) as f32)),
                                    ),
                            ),
                    )
            }))
            .into_any_element()
    }
}

impl Render for RunDetailView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let back = h_flex()
            .id("back")
            .mb_4()
            .gap_1()
            .text_sm()
            .text_color(muted)
            .cursor_pointer()
            .child(Icon::new(IconName::ArrowLeft).small())
            .child("결과")
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Nav::Runs)));
        let meta = self.meta.clone();
        let title = h_flex()
            .mb_6()
            .gap_3()
            .child(
                div().text_2xl().font_weight(FontWeight::SEMIBOLD).child(
                    meta.as_ref()
                        .map(|m| m.name.clone())
                        .unwrap_or_else(|| self.dir.clone()),
                ),
            )
            .when_some(meta.as_ref().map(|m| m.result.clone()), |h, r| {
                h.child(status_badge(&r, cx))
            });
        let mut facts: Vec<String> = Vec::new();
        if let Some(m) = &meta {
            facts.push(model::when(&m.start));
            if m.seconds.is_some() {
                facts.push(model::secs(m.seconds));
            }
            if let Some(v) = &m.via {
                facts.push(v.clone());
            }
            if let Some(b) = &m.branch {
                facts.push(format!("{b}@{}", m.commit.clone().unwrap_or_default()));
            }
            if let Some(k) = &m.kit {
                facts.push(format!("qakit {k}"));
            }
        }
        facts.push(format!("results/{}", self.dir));
        let facts = h_flex()
            .mb_6()
            .flex_wrap()
            .gap_x_5()
            .gap_y_1()
            .children(facts.into_iter().map(|f| mono(f, cx).text_color(muted)));

        let body: AnyElement = match &self.detail {
            None => card(cx).child(empty("불러오는 중…", cx)).into_any_element(),
            Some(Err(e)) => card(cx)
                .child(empty(format!("불러오지 못함: {e}"), cx))
                .into_any_element(),
            Some(Ok(d)) => {
                let folder = self.folder.clone();
                let heal = self.render_heal(cx);
                let left =
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_5()
                        .children(heal)
                        .child(card(cx).child(card_head("요약", vec![], cx)).child(
                            div().p_4().child(pre(
                                d.summary.clone().unwrap_or_else(|| "(요약 없음)".into()),
                                cx,
                            )),
                        ))
                        .child(
                            card(cx)
                                .child(card_head(
                                    "단계별 시간",
                                    d.timing_head
                                        .clone()
                                        .map(|h| {
                                            div()
                                                .text_xs()
                                                .text_color(muted)
                                                .child(h)
                                                .into_any_element()
                                        })
                                        .into_iter()
                                        .collect(),
                                    cx,
                                ))
                                .child(self.timings(d, cx)),
                        )
                        .when_some(self.file.clone(), |v, (name, text)| {
                            v.child(
                                card(cx)
                                    .child(card_head(
                                        mono(name, cx),
                                        vec![Button::new("close-file")
                                            .ghost()
                                            .small()
                                            .label("닫기")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.file = None;
                                                cx.notify();
                                            }))
                                            .into_any_element()],
                                        cx,
                                    ))
                                    .child(div().p_4().child(pre(text, cx))),
                            )
                        })
                        .child(
                            card(cx)
                                .child(card_head("로그 (끝 400줄)", vec![], cx))
                                .child(div().p_4().child(pre(
                                    if d.log.is_empty() {
                                        "(로그 없음)".to_string()
                                    } else {
                                        d.log.clone()
                                    },
                                    cx,
                                ))),
                        );
                let right = v_flex()
                    .w(px(320.))
                    .flex_shrink_0()
                    .gap_5()
                    .when(!d.videos.is_empty(), |v| {
                        v.child(
                            card(cx).child(card_head("영상", vec![], cx)).child(
                                v_flex()
                                    .p_4()
                                    .gap_2()
                                    .children(d.videos.iter().enumerate().map(|(i, n)| {
                                        let path = folder.as_ref().map(|f| f.join(n));
                                        h_flex()
                                            .gap_2()
                                            .child(
                                                Icon::new(IconName::Play).small().text_color(muted),
                                            )
                                            .child(mono(n.clone(), cx).flex_1().truncate())
                                            .child(
                                                Button::new(("video", i))
                                                    .small()
                                                    .label("영상 열기")
                                                    .tooltip("맥 기본 플레이어에서 열기")
                                                    .on_click(move |_, _, cx| {
                                                        if let Some(p) = &path {
                                                            cx.open_with_system(p);
                                                        }
                                                    }),
                                            )
                                    })),
                            ),
                        )
                    })
                    .child(card(cx).child(card_head("스크린샷", vec![], cx)).child(
                        if d.images.is_empty() {
                            empty("없음", cx).into_any_element()
                        } else {
                            v_flex()
                                .p_4()
                                .gap_3()
                                .children(d.images.iter().enumerate().filter_map(|(i, n)| {
                                    let path = folder.as_ref()?.join(n);
                                    let open = path.clone();
                                    Some(
                                        div()
                                            .id(("shot", i))
                                            .p_1p5()
                                            .rounded_xl()
                                            .bg(gpui::black())
                                            .cursor_pointer()
                                            .on_click(move |_, _, cx| cx.open_with_system(&open))
                                            .child({
                                                // 너비만 주면 원래 높이로 잡혀 그림이 가운데(화면 밖)에 그려져요: 비율로 높이를 정해요.
                                                let h = png_ratio(&path)
                                                    .map(|r| SHOT_W * r)
                                                    .unwrap_or(420.);
                                                img(path)
                                                    .w(px(SHOT_W))
                                                    .h(px(h.min(1200.)))
                                                    .object_fit(ObjectFit::Contain)
                                                    .rounded_lg()
                                            })
                                            .child(
                                                div()
                                                    .pt_1()
                                                    .text_xs()
                                                    .text_color(gpui::white().opacity(0.7))
                                                    .child(n.clone()),
                                            ),
                                    )
                                }))
                                .into_any_element()
                        },
                    ))
                    .child(
                        card(cx)
                            .child(card_head("화면 구조 · 파일", vec![], cx))
                            .child(if d.dumps.is_empty() {
                                empty("없음", cx).into_any_element()
                            } else {
                                v_flex()
                                    .p_2()
                                    .children(d.dumps.iter().map(|n| {
                                        let name = n.clone();
                                        let active = self.file.as_ref().is_some_and(|f| &f.0 == n);
                                        h_flex()
                                            .id(SharedString::from(format!("dump-{n}")))
                                            .gap_2()
                                            .px_2()
                                            .py_1p5()
                                            .rounded_md()
                                            .cursor_pointer()
                                            .when(active, |h| h.bg(cx.theme().muted))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_file(name.clone(), cx)
                                            }))
                                            .child(
                                                Icon::new(IconName::FileText)
                                                    .small()
                                                    .text_color(muted),
                                            )
                                            .child(mono(n.clone(), cx))
                                    }))
                                    .into_any_element()
                            }),
                    );
                h_flex()
                    .items_start()
                    .gap_5()
                    .child(left)
                    .child(right)
                    .into_any_element()
            }
        };
        v_flex().child(back).child(title).child(facts).child(body)
    }
}
