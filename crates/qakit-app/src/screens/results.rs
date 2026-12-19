//! 결과: 시나리오 실행과 AI 세션을 한 화면에서 (사용자 결정, 9단계 뒤 사이드바 다시 짜기의 다음).
//! 위의 "시나리오 실행 · AI 세션"으로 종류를 고르고, 아래는 각 목록의 필터(통과 · 실패 / 문제 있음 · 시나리오 저장)를 그대로 써요.

use gpui::{div, prelude::*, Context, Entity, Window};
use gpui_component::button::Button;
use gpui_component::tab::{Tab, TabBar};
use gpui_component::{v_flex, IconName, Sizable};

use super::ai_log::AiLogView;
use super::page_header;
use super::runs::RunsView;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultKind {
    Runs,
    Ai,
}

pub struct ResultsView {
    runs: Entity<RunsView>,
    ai: Entity<AiLogView>,
    pub kind: ResultKind,
}

impl ResultsView {
    pub fn new(runs: Entity<RunsView>, ai: Entity<AiLogView>, cx: &mut Context<Self>) -> Self {
        runs.update(cx, |v, _| v.embedded = true);
        ai.update(cx, |v, _| v.embedded = true);
        ResultsView {
            runs,
            ai,
            kind: ResultKind::Runs,
        }
    }

    /// 종류를 고르고 그 목록을 새로 읽어요.
    pub fn show(&mut self, kind: ResultKind, cx: &mut Context<Self>) {
        self.kind = kind;
        self.reload(cx);
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        match self.kind {
            ResultKind::Runs => self.runs.update(cx, |v, cx| v.reload(cx)),
            ResultKind::Ai => self.ai.update(cx, |v, cx| v.reload(cx)),
        }
        cx.notify();
    }
}

impl Render for ResultsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = page_header(
            "결과",
            match self.kind {
                ResultKind::Runs => "돌린 시나리오 (results/ · history.jsonl). 행을 누르면 원인 · 스크린샷 · 단계별 시간을 봅니다.",
                ResultKind::Ai => "AI가 한 대화 · QA · 시나리오 만들기 (results/ai/). 터미널의 Claude Code · Codex가 qakit mcp로 한 것도 쌓입니다. 행을 누르면 보고서 · 문제 · 통과한 단계를 보고 시나리오로 저장합니다.",
            },
            vec![Button::new("results-refresh")
                .icon(IconName::RefreshCw)
                .label("새로고침")
                .on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
                .into_any_element()],
            cx,
        );
        let index = match self.kind {
            ResultKind::Runs => 0,
            ResultKind::Ai => 1,
        };
        v_flex()
            .child(header)
            .child(
                div().mb_4().child(
                    TabBar::new("result-kind")
                        .segmented()
                        .small()
                        .selected_index(index)
                        .child(Tab::new().label("시나리오 실행"))
                        .child(Tab::new().label("AI 세션"))
                        .on_click(cx.listener(|this, i: &usize, _, cx| {
                            let kind = if *i == 0 {
                                ResultKind::Runs
                            } else {
                                ResultKind::Ai
                            };
                            this.show(kind, cx);
                        })),
                ),
            )
            .child(match self.kind {
                ResultKind::Runs => self.runs.clone().into_any_element(),
                ResultKind::Ai => self.ai.clone().into_any_element(),
            })
    }
}
