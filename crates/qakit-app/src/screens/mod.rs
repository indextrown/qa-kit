//! 시나리오 · 편집기 · 결과 · 커버리지 화면 (8단계, R15 · R16 · R17).
//!
//! 웹 화면 `Scenarios.tsx` · `Editor.tsx` · `Runs.tsx` · `RunDetail.tsx` · `Coverage.tsx`가 하던 일을 해요.
//! 데이터는 HTTP 없이 `qakit-core`를 백그라운드 스레드에서 불러 받아요(D-8).

pub mod ai;
pub mod ai_activity;
pub mod ai_log;
pub mod ai_session;
pub mod coverage;
pub mod device;
pub mod editor;
pub mod hand;
pub mod live;
pub mod model;
pub mod panels;
pub mod pick;
pub mod results;
pub mod run_detail;
pub mod runs;
pub mod scenarios;

use std::sync::mpsc::Receiver;

use gpui::{
    div, prelude::*, px, AnyElement, App, AsyncApp, Div, FontWeight, Hsla, SharedString, WeakEntity,
};
use gpui_component::{h_flex, v_flex, ActiveTheme};
use qakit_core::jobs::JobEvent;

pub use model::Handoff;

/// 화면 사이 이동 (작업공간 창이 받아 화면을 바꿔요).
#[derive(Clone, Debug, PartialEq)]
pub enum Nav {
    Live,
    /// AI 화면 (넘겨줄 모드 · 글)
    Ai(Option<Handoff>),
    /// AI QA 세션 상세 (9단계 화면)
    AiSession(String),
    /// 결과의 AI 세션 목록
    AiLog,
    Scenarios,
    /// 편집기 (파일을 고르지 않고)
    Files,
    /// 편집기에서 새 시나리오 만들기 (이름 칸에 커서) — "새 시나리오 → 코드로 쓰기"
    NewScenario,
    Edit {
        kind: &'static str,
        name: String,
    },
    Runs,
    Run(String),
}

// ─────────────────────────────── 공통 모양 ───────────────────────────────

/// `IconName`에 없는 Lucide 아이콘 (`gpui-kit-assets`가 모두 담고 있어요).
pub fn lucide(name: &str) -> gpui_component::Icon {
    gpui_component::Icon::empty().path(format!("icons/{name}.svg"))
}

pub fn page_header(
    title: &str,
    description: &str,
    actions: Vec<AnyElement>,
    cx: &App,
) -> impl IntoElement {
    h_flex()
        .mb_6()
        .gap_3()
        .items_end()
        .justify_between()
        .flex_wrap()
        .child(
            v_flex()
                .min_w_0()
                .gap_1p5()
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(SharedString::from(title.to_string())),
                )
                .when(!description.is_empty(), |v| {
                    v.child(
                        div()
                            .max_w(px(760.))
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(SharedString::from(description.to_string())),
                    )
                }),
        )
        .child(h_flex().gap_2().children(actions))
}

/// 둥근 테두리 칸.
pub fn card(cx: &App) -> Div {
    v_flex()
        .rounded_xl()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().background)
        .overflow_hidden()
}

/// 칸 머리 (제목 · 오른쪽 단추).
pub fn card_head(title: impl IntoElement, actions: Vec<AnyElement>, cx: &App) -> impl IntoElement {
    h_flex()
        .min_h(px(42.))
        .px_4()
        .py_2()
        .gap_2()
        .justify_between()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(h_flex().gap_1p5().children(actions))
}

pub fn empty(text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    div()
        .px_4()
        .py_10()
        .w_full()
        .text_center()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

#[derive(Clone, Copy, PartialEq)]
pub enum BadgeTone {
    Muted,
    Warn,
    Bad,
    Good,
}

pub fn badge(text: impl Into<SharedString>, tone: BadgeTone, cx: &App) -> impl IntoElement {
    let t = cx.theme();
    let (fg, bg) = match tone {
        BadgeTone::Muted => (t.muted_foreground, t.muted),
        BadgeTone::Warn => (t.warning, t.warning.opacity(0.15)),
        BadgeTone::Bad => (t.danger, t.danger.opacity(0.12)),
        BadgeTone::Good => (t.success, t.success.opacity(0.12)),
    };
    div()
        .flex_shrink_0()
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .text_xs()
        .text_color(fg)
        .bg(bg)
        .when(tone != BadgeTone::Muted, |d| {
            d.font_weight(FontWeight::MEDIUM)
        })
        .child(text.into())
}

/// 통과 · 실패 · 알 수 없음 배지.
pub fn status_badge(result: &str, cx: &App) -> impl IntoElement {
    let t = cx.theme();
    let (label, color): (String, Hsla) = match result {
        "Passed" => ("통과".into(), t.success),
        "Failed" => ("실패".into(), t.danger),
        "unknown" => ("알 수 없음".into(), t.muted_foreground),
        other => (other.to_string(), t.muted_foreground),
    };
    h_flex()
        .flex_shrink_0()
        .gap_1p5()
        .px_2()
        .py_0p5()
        .rounded_full()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .bg(color.opacity(0.1))
        .child(div().size_1p5().rounded_full().bg(color))
        .child(label)
}

/// 고정폭 글 상자 (로그 · 요약 · 파일).
pub fn pre(text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    div()
        .w_full()
        .p_3()
        .rounded_md()
        .bg(cx.theme().muted)
        .font_family(cx.theme().mono_font_family.clone())
        .text_xs()
        .line_height(px(19.))
        .child(text.into())
}

pub fn mono(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .font_family(cx.theme().mono_font_family.clone())
        .text_xs()
        .child(text.into())
}

/// 막대 (0~1).
pub fn bar(fraction: f32, color: Hsla, width: gpui::Pixels, cx: &App) -> impl IntoElement {
    div()
        .w(width)
        .h_1p5()
        .flex_shrink_0()
        .rounded_full()
        .bg(cx.theme().muted)
        .child(
            div()
                .h_1p5()
                .rounded_full()
                .bg(color)
                .w(width * fraction.clamp(0.0, 1.0)),
        )
}

// ─────────────────────────────── 작업 알림 ───────────────────────────────

/// `Jobs::subscribe` 채널을 받는 대로 화면에 알려요. 화면이 사라지거나 채널이 닫히면 멈춰요.
pub fn follow_jobs<V: 'static>(
    rx: Receiver<JobEvent>,
    view: WeakEntity<V>,
    cx: &mut AsyncApp,
    on_event: impl Fn(&mut V, JobEvent, &mut gpui::Context<V>) + 'static,
) -> gpui::Task<()> {
    let bg = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        let mut rx = rx;
        loop {
            let (back, ev) = bg
                .spawn(async move {
                    let ev = rx.recv();
                    (rx, ev)
                })
                .await;
            rx = back;
            let Ok(ev) = ev else { break };
            if view.update(cx, |v, cx| on_event(v, ev, cx)).is_err() {
                break;
            }
        }
    })
}
