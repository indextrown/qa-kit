//! 결과 상세 (R17, 웹 `RunDetail.tsx`): 요약 · 단계별 시간 · 로그 끝 400줄(비밀값 가림) · 스크린샷 · 화면 구조 파일,
//! 녹화 영상은 "영상 열기"로 맥 기본 플레이어에서 열어요(Q7).

use std::path::PathBuf;

use gpui::{
    div, img, prelude::*, px, AnyElement, Context, EventEmitter, FontWeight, ObjectFit,
    SharedString, Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{h_flex, v_flex, ActiveTheme, Icon, IconName, Sizable};
use qakit_core::base::Workspace;
use qakit_core::py::Json;
use qakit_core::ui_data::UiFile;

use super::model::{self, RunRow, Timing};
use super::{card, card_head, empty, mono, pre, status_badge, Nav};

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

pub struct RunDetailView {
    ws: Workspace,
    dir: String,
    folder: Option<PathBuf>,
    detail: Option<Result<Detail, String>>,
    meta: Option<RunRow>,
    file: Option<(String, String)>,
}

impl EventEmitter<Nav> for RunDetailView {}

fn list(v: &Json, k: &str) -> Vec<String> {
    v.get(k)
        .and_then(Json::as_list)
        .map(|l| l.iter().map(Json::py_str).collect())
        .unwrap_or_default()
}

impl RunDetailView {
    pub fn new(ws: Workspace, dir: String, cx: &mut Context<Self>) -> Self {
        let mut v = RunDetailView {
            folder: qakit_core::ui_data::ui_safe_dir(&ws, &dir),
            ws,
            dir,
            detail: None,
            meta: None,
            file: None,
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
            (detail, meta)
        });
        cx.spawn(async move |this, cx| {
            let (detail, meta) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.detail = Some(detail.ok_or_else(|| "결과 폴더가 없습니다".to_string()));
                this.meta = meta;
                cx.notify();
            });
        })
        .detach();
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
            .child("재현 결과")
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
                let left =
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_5()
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
