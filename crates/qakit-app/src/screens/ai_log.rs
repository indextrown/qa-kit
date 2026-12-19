//! AI 기록: AI가 한 대화 · QA · 시나리오 만들기 (`results/ai/`). 행을 누르면 세션 상세(보고서 · 문제 · 통과 단계 → 시나리오로 저장).
//!
//! 웹에서는 AI 화면 아래 "지난 대화·작업"과 실행 기록에 섞여 있던 것을 한곳에 모았어요.

use gpui::{div, prelude::*, px, AnyElement, Context, Entity, EventEmitter, SharedString, Window};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{h_flex, v_flex, ActiveTheme, Icon, IconName, Sizable};
use qakit_core::base::Workspace;
use qakit_core::py::Json;

use super::ai::{ai_secs, ai_when};
use super::{badge, card, empty, page_header, BadgeTone, Nav};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiFilter {
    All,
    Issues,
    Saved,
}

/// 세션 한 줄 (`ai_sessions` 요약).
#[derive(Clone, Debug, PartialEq)]
pub struct AiLogRow {
    pub dir: String,
    pub goal: Option<String>,
    pub mode: String,
    pub client: String,
    pub started: Option<String>,
    pub seconds: Option<f64>,
    pub calls: i64,
    pub issues: i64,
    pub saved: usize,
    pub steps: i64,
    pub report: bool,
}

fn num(v: Option<&Json>) -> Option<f64> {
    match v {
        Some(Json::Float(f)) => Some(*f),
        Some(Json::Int(s)) => s.parse().ok(),
        _ => None,
    }
}

impl AiLogRow {
    pub fn from_json(s: &Json) -> Option<AiLogRow> {
        Some(AiLogRow {
            dir: s.get_str("dir")?.to_string(),
            goal: s
                .get_str("goal")
                .filter(|g| !g.is_empty())
                .map(String::from),
            mode: s.get_str("mode").unwrap_or("qa").to_string(),
            client: s.get_str("client").unwrap_or("AI").to_string(),
            started: s.get_str("started").map(String::from),
            seconds: num(s.get("seconds")),
            calls: num(s.get("calls")).unwrap_or(0.) as i64,
            issues: num(s.get("issues")).unwrap_or(0.) as i64,
            saved: s
                .get("saved")
                .and_then(Json::as_list)
                .map(|l| l.len())
                .unwrap_or(0),
            steps: num(s.get("steps")).unwrap_or(0.) as i64,
            report: s.get("report").is_some_and(Json::truthy),
        })
    }

    pub fn mode_label(&self) -> &'static str {
        match self.mode.as_str() {
            "scenario" => "시나리오 만들기",
            "chat" => "대화",
            "heal" => "시나리오 고치기",
            _ => "AI QA",
        }
    }
}

/// 필터 · 검색 (목표 · 모드 글).
pub fn filter_rows<'a>(rows: &'a [AiLogRow], filter: AiFilter, query: &str) -> Vec<&'a AiLogRow> {
    let q = query.to_lowercase();
    rows.iter()
        .filter(|r| match filter {
            AiFilter::All => true,
            AiFilter::Issues => r.issues > 0,
            AiFilter::Saved => r.saved > 0,
        })
        .filter(|r| {
            q.is_empty()
                || r.goal.as_deref().unwrap_or("").to_lowercase().contains(&q)
                || r.mode_label().contains(q.as_str())
        })
        .collect()
}

pub struct AiLogView {
    ws: Workspace,
    rows: Option<Vec<AiLogRow>>,
    filter: AiFilter,
    query: Entity<InputState>,
    /// 결과 화면 안에 들어가면 머리(제목 · 새로고침)를 그리지 않아요.
    pub embedded: bool,
}

impl EventEmitter<Nav> for AiLogView {}

impl AiLogView {
    pub fn new(ws: Workspace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("목표"));
        cx.subscribe(&query, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let mut v = AiLogView {
            ws,
            rows: None,
            filter: AiFilter::All,
            query,
            embedded: false,
        };
        v.reload(cx);
        v
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let ws = self.ws.clone();
        let task = cx.background_executor().spawn(async move {
            qakit_core::ai::ai_sessions(&ws)
                .iter()
                .filter_map(AiLogRow::from_json)
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let rows = task.await;
            let _ = this.update(cx, |this, cx| {
                this.rows = Some(rows);
                cx.notify();
            });
        })
        .detach();
    }

    fn row(&self, i: usize, r: &AiLogRow, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.theme().clone();
        let dir = r.dir.clone();
        let mut meta = vec![r.client.clone(), format!("도구 {}번", r.calls)];
        if let Some(s) = r.seconds {
            meta.push(ai_secs(Some(s)));
        }
        if r.steps > 0 {
            meta.push(format!("통과 단계 {}", r.steps));
        }
        if r.saved > 0 {
            meta.push(format!("시나리오 {}개 저장", r.saved));
        }
        h_flex()
            .id(("ai-log-row", i))
            .gap_3()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(t.border)
            .cursor_pointer()
            .hover(|d| d.bg(t.muted.opacity(0.5)))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::AiSession(dir.clone()))))
            .child(
                div()
                    .w(px(96.))
                    .flex_shrink_0()
                    .font_family(t.mono_font_family.clone())
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(ai_when(r.started.as_deref())),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                Icon::new(IconName::Bot)
                                    .small()
                                    .text_color(t.muted_foreground),
                            )
                            .child(
                                div().truncate().text_sm().child(
                                    r.goal
                                        .clone()
                                        .unwrap_or_else(|| "(터미널에서 연결한 AI)".into()),
                                ),
                            )
                            .child(badge(r.mode_label(), BadgeTone::Muted, cx)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(meta.join(" · ")),
                    ),
            )
            .child(if r.issues > 0 {
                badge(format!("문제 {}", r.issues), BadgeTone::Bad, cx).into_any_element()
            } else if r.report {
                badge("문제 없음", BadgeTone::Muted, cx).into_any_element()
            } else {
                div().into_any_element()
            })
            .into_any_element()
    }
}

impl Render for AiLogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = if self.embedded {
            div().into_any_element()
        } else {
            page_header(
            "AI 기록",
            "AI가 한 대화 · QA · 시나리오 만들기 (results/ai/). 터미널의 Claude Code · Codex가 qakit mcp로 한 것도 쌓입니다. 행을 누르면 보고서 · 문제 · 통과한 단계를 보고 시나리오로 저장합니다.",
            vec![Button::new("ai-log-refresh")
                .icon(IconName::RefreshCw)
                .label("새로고침")
                .on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
                .into_any_element()],
            cx,
        )
            .into_any_element()
        };
        let Some(rows) = self.rows.clone() else {
            return v_flex()
                .child(header)
                .child(card(cx).child(empty("불러오는 중…", cx)));
        };
        let query = self.query.read(cx).value().to_string();
        let shown = filter_rows(&rows, self.filter, &query);
        let labels = [
            (AiFilter::All, format!("전체 {}", rows.len())),
            (
                AiFilter::Issues,
                format!("문제 있음 {}", rows.iter().filter(|r| r.issues > 0).count()),
            ),
            (
                AiFilter::Saved,
                format!(
                    "시나리오 저장 {}",
                    rows.iter().filter(|r| r.saved > 0).count()
                ),
            ),
        ];
        let body: AnyElement = if rows.is_empty() {
            empty(
                "아직 없습니다 — 시나리오 → 새 시나리오 → AI로 기록에서 시키거나, 터미널의 AI가 qakit mcp를 쓰면 여기에 쌓입니다",
                cx,
            )
            .into_any_element()
        } else if shown.is_empty() {
            empty("맞는 기록이 없습니다", cx).into_any_element()
        } else {
            v_flex()
                .children(shown.iter().enumerate().map(|(i, r)| self.row(i, r, cx)))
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
                                Button::new(SharedString::from(format!("ai-filter-{f:?}")))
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
            .child(card(cx).child(body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(goal: &str, mode: &str, issues: i64, saved: usize) -> AiLogRow {
        AiLogRow {
            dir: format!("ai/{goal}"),
            goal: Some(goal.into()),
            mode: mode.into(),
            client: "claude".into(),
            started: None,
            seconds: None,
            calls: 0,
            issues,
            saved,
            steps: 0,
            report: false,
        }
    }

    #[test]
    fn ai_log_filters_and_search() {
        let rows = vec![
            row("로그인 확인", "qa", 2, 0),
            row("설정 흐름", "scenario", 0, 1),
            row("뭐가 보여?", "chat", 0, 0),
        ];
        assert_eq!(filter_rows(&rows, AiFilter::All, "").len(), 3);
        assert_eq!(
            filter_rows(&rows, AiFilter::Issues, "")[0].goal.as_deref(),
            Some("로그인 확인")
        );
        assert_eq!(filter_rows(&rows, AiFilter::Saved, "")[0].mode, "scenario");
        assert_eq!(filter_rows(&rows, AiFilter::All, "설정").len(), 1);
        // 모드 글로도 찾아요
        assert_eq!(filter_rows(&rows, AiFilter::All, "대화").len(), 1);
        let j = Json::loads(r#"{"dir":"ai/x","mode":"scenario","calls":4,"issues":0,"saved":["a"],"steps":3,"report":true}"#).unwrap();
        let r = AiLogRow::from_json(&j).unwrap();
        assert_eq!(
            (r.calls, r.saved, r.steps, r.mode_label()),
            (4, 1, 3, "시나리오 만들기")
        );
    }
}
