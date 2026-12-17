//! 실행 기록 (R17, 웹 `Runs.tsx`): 시나리오 실행과 AI QA 세션을 함께, 전체 · 실패 · 통과 필터와 이름 검색.

use gpui::{
    div, prelude::*, px, AnyElement, Context, Entity, EventEmitter, FontWeight, SharedString,
    Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{h_flex, v_flex, ActiveTheme, Icon, IconName, Sizable};
use qakit_core::base::Workspace;

use super::model::{self, AiRow, Row, RunFilter, RunRow};
use super::{badge, card, empty, mono, page_header, status_badge, BadgeTone, Nav};

pub struct RunsView {
    ws: Workspace,
    data: Option<(Vec<RunRow>, Vec<AiRow>)>,
    filter: RunFilter,
    query: Entity<InputState>,
}

impl EventEmitter<Nav> for RunsView {}

/// 열 너비: 결과 · 시나리오 · 종류 · 시작 · 시간 · 경로
const COLS: [f32; 6] = [130., 0., 110., 140., 80., 120.];

impl RunsView {
    pub fn new(ws: Workspace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("시나리오 이름"));
        cx.subscribe(&query, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let mut v = RunsView {
            ws,
            data: None,
            filter: RunFilter::All,
            query,
        };
        v.reload(cx);
        v
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let ws = self.ws.clone();
        let task = cx.background_executor().spawn(async move {
            let runs: Vec<RunRow> = qakit_core::ui_data::ui_runs(&ws, 300)
                .as_list()
                .map(|l| l.iter().filter_map(RunRow::from_json).collect())
                .unwrap_or_default();
            let ai: Vec<AiRow> = qakit_core::ai::ai_sessions(&ws)
                .iter()
                .filter_map(AiRow::from_json)
                .collect();
            (runs, ai)
        });
        cx.spawn(async move |this, cx| {
            let data = task.await;
            let _ = this.update(cx, |this, cx| {
                this.data = Some(data);
                cx.notify();
            });
        })
        .detach();
    }

    fn cell(i: usize, child: impl IntoElement) -> gpui::Div {
        let d = div().px_4().py_2p5().min_w_0().whitespace_nowrap();
        let d = if COLS[i] == 0. {
            d.flex_1()
        } else {
            d.w(px(COLS[i])).flex_shrink_0()
        };
        d.child(child)
    }

    fn run_row(&self, i: usize, r: &RunRow, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let dir = r.dir.clone();
        h_flex()
            .id(("run", i))
            .border_b_1()
            .border_color(cx.theme().border)
            .cursor_pointer()
            .hover(|s| s.bg(gpui::black().opacity(0.04)))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::Run(dir.clone()))))
            .child(Self::cell(
                0,
                h_flex()
                    .gap_1p5()
                    .child(status_badge(&r.result, cx))
                    .when(r.screenshot, |h| {
                        h.child(super::lucide("camera").small().text_color(muted))
                    }),
            ))
            .child(Self::cell(
                1,
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(r.name.clone()),
                    )
                    .when_some(r.device.clone(), |h, d| {
                        h.child(badge(d, BadgeTone::Muted, cx))
                    }),
            ))
            .child(Self::cell(
                2,
                div().text_sm().text_color(muted).child(r.kind.clone()),
            ))
            .child(Self::cell(
                3,
                mono(model::when(&r.start), cx).text_color(muted),
            ))
            .child(Self::cell(4, mono(model::secs(r.seconds), cx).text_right()))
            .child(Self::cell(
                5,
                div()
                    .truncate()
                    .text_xs()
                    .text_color(muted)
                    .child(r.via.clone().unwrap_or_default()),
            ))
            .into_any_element()
    }

    fn ai_row(&self, i: usize, s: &AiRow, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let dir = s.dir.clone();
        h_flex()
            .id(("ai", i))
            .border_b_1()
            .border_color(cx.theme().border)
            .cursor_pointer()
            .hover(|st| st.bg(gpui::black().opacity(0.04)))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::AiSession(dir.clone()))))
            .child(Self::cell(
                0,
                badge(
                    s.verdict(),
                    if s.issues > 0 {
                        BadgeTone::Bad
                    } else {
                        BadgeTone::Muted
                    },
                    cx,
                ),
            ))
            .child(Self::cell(
                1,
                h_flex()
                    .gap_1p5()
                    .min_w_0()
                    .child(Icon::new(IconName::Bot).small().text_color(muted))
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(
                                s.goal
                                    .clone()
                                    .unwrap_or_else(|| "(터미널에서 연결한 AI)".into()),
                            ),
                    ),
            ))
            .child(Self::cell(
                2,
                div().text_sm().text_color(muted).child("AI QA"),
            ))
            .child(Self::cell(
                3,
                mono(
                    s.started.as_deref().map(model::when).unwrap_or_default(),
                    cx,
                )
                .text_color(muted),
            ))
            .child(Self::cell(4, mono(model::secs(s.seconds), cx).text_right()))
            .child(Self::cell(
                5,
                div()
                    .text_xs()
                    .text_color(muted)
                    .child(s.client.clone().unwrap_or_else(|| "AI".into())),
            ))
            .into_any_element()
    }
}

impl Render for RunsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.query.read(cx).value().to_string();
        let header = page_header(
            "실행 기록",
            "results/ 폴더와 실행 기록(history.jsonl). 행을 누르면 원인·스크린샷·단계별 시간을 봅니다.",
            vec![Button::new("refresh")
                .icon(IconName::RefreshCw)
                .label("새로고침")
                .on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
                .into_any_element()],
            cx,
        );
        let Some((runs, ai)) = self.data.clone() else {
            return v_flex()
                .child(header)
                .child(card(cx).child(empty("불러오는 중…", cx)));
        };
        let labels = model::filter_labels(&runs, &ai);
        let rows = model::merge_rows(&runs, &ai, self.filter, &query);
        let muted = cx.theme().muted_foreground;
        let head = h_flex()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(muted)
            .children(
                ["결과", "시나리오", "종류", "시작", "시간", "경로"]
                    .iter()
                    .enumerate()
                    .map(|(i, l)| Self::cell(i, *l).py_2()),
            );
        let table: AnyElement = if rows.is_empty() {
            empty("맞는 실행이 없습니다", cx).into_any_element()
        } else {
            v_flex()
                .child(head)
                .children(rows.iter().enumerate().map(|(i, r)| match r {
                    Row::Run(r) => self.run_row(i, r, cx),
                    Row::Ai(s) => self.ai_row(i, s, cx),
                }))
                .into_any_element()
        };
        v_flex()
            .child(header)
            .child(
                h_flex()
                    .mb_4()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_0p5()
                            .p_0p5()
                            .rounded_md()
                            .border_1()
                            .border_color(cx.theme().border)
                            .children(labels.into_iter().map(|(f, label)| {
                                Button::new(SharedString::from(format!("filter-{f:?}")))
                                    .small()
                                    .label(label)
                                    .when(self.filter == f, |b| b.primary())
                                    .when(self.filter != f, |b| b.ghost())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.filter = f;
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        div().w(px(260.)).child(
                            Input::new(&self.query)
                                .small()
                                .prefix(Icon::new(IconName::Search).small()),
                        ),
                    ),
            )
            .child(card(cx).child(table))
    }
}
