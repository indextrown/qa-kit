//! 커버리지 (R17, 웹 `Coverage.tsx`): 앱 ID 중 시나리오가 쓰는 비율, 화면별 펼침, 빈 화면을 AI로 보내기.

use std::collections::BTreeSet;

use gpui::{
    div, prelude::*, px, AnyElement, Context, Entity, EventEmitter, FontWeight, SharedString,
    Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{h_flex, v_flex, ActiveTheme, Icon, IconName, Sizable};
use qakit_core::base::Workspace;

use super::model::{self, Coverage};
use super::{badge, bar, card, card_head, empty, mono, page_header, BadgeTone, Nav};

pub struct CoverageView {
    ws: Workspace,
    cov: Option<Result<Coverage, String>>,
    query: Entity<InputState>,
    only_gaps: bool,
    open: BTreeSet<String>,
}

impl EventEmitter<Nav> for CoverageView {}

impl CoverageView {
    pub fn new(ws: Workspace, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("화면·ID 검색"));
        cx.subscribe(&query, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let mut v = CoverageView {
            ws,
            cov: None,
            query,
            only_gaps: true,
            open: BTreeSet::new(),
        };
        v.reload(cx);
        v
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.cov = None;
        cx.notify();
        let ws = self.ws.clone();
        let task = cx.background_executor().spawn(async move {
            qakit_core::run::coverage(&ws)
                .map(|v| Coverage::from_json(&v))
                .map_err(|f| f.msg)
        });
        cx.spawn(async move |this, cx| {
            let cov = task.await;
            let _ = this.update(cx, |this, cx| {
                this.cov = Some(cov);
                cx.notify();
            });
        })
        .detach();
    }

    fn stat(
        label: &str,
        big: String,
        small: String,
        extra: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        card(cx).flex_1().child(
            v_flex()
                .p_4()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(SharedString::from(label.to_string())),
                )
                .child(
                    h_flex()
                        .mt_1()
                        .gap_1p5()
                        .items_baseline()
                        .child(
                            div()
                                .text_2xl()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(big),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(small),
                        ),
                )
                .children(extra),
        )
    }
}

impl Render for CoverageView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = page_header(
            "커버리지",
            "앱 ID(자동 ID — 화면타입.프로퍼티) 중 시나리오가 쓰는 것. 빈 화면은 AI QA로 보내 탐색하고 시나리오로 남길 수 있습니다.",
            vec![Button::new("refresh")
                .icon(IconName::RefreshCw)
                .label("새로고침")
                .on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
                .into_any_element()],
            cx,
        );
        let cov = match &self.cov {
            None => {
                return v_flex()
                    .child(header)
                    .child(card(cx).child(empty("불러오는 중…", cx)))
            }
            Some(Err(e)) => {
                return v_flex()
                    .child(header)
                    .child(card(cx).child(empty(format!("불러오지 못함: {e}"), cx)))
            }
            Some(Ok(c)) => c.clone(),
        };
        let query = self.query.read(cx).value().to_string();
        let muted = cx.theme().muted_foreground;
        let p = model::pct(cov.used, cov.total);
        let fg = cx.theme().foreground.opacity(0.7);
        let stats = h_flex()
            .mb_4()
            .gap_3()
            .items_stretch()
            .child(Self::stat(
                "앱 ID 중 시나리오가 쓰는 것",
                format!("{p}%"),
                format!("{} / {}", cov.used, cov.total),
                Some(
                    div()
                        .mt_2()
                        .child(bar(p as f32 / 100.0, fg, px(220.), cx))
                        .into_any_element(),
                ),
                cx,
            ))
            .child(Self::stat(
                "화면 (시나리오가 하나라도 닿음)",
                cov.touched().to_string(),
                format!("/ {}", cov.screens.len()),
                None,
                cx,
            ))
            .child(Self::stat(
                "시나리오 · 앱이 직접 붙인 ID",
                cov.scenarios.to_string(),
                format!("· {}개 (전체 수는 알 수 없음)", cov.extra.len()),
                None,
                cx,
            ));
        let filters = h_flex()
            .mb_3()
            .gap_3()
            .child(
                div().w(px(260.)).child(
                    Input::new(&self.query)
                        .small()
                        .prefix(Icon::new(IconName::Search).small()),
                ),
            )
            .child(
                Checkbox::new("only-gaps")
                    .checked(self.only_gaps)
                    .label("빈 곳이 있는 화면만")
                    .on_click(cx.listener(|this, v: &bool, _, cx| {
                        this.only_gaps = *v;
                        cx.notify();
                    })),
            );
        let rows = model::filter_screens(&cov, self.only_gaps, &query);
        let list: AnyElement = if rows.is_empty() {
            empty("맞는 화면이 없습니다", cx).into_any_element()
        } else {
            v_flex()
                .children(rows.into_iter().enumerate().map(|(i, s)| {
                    let open = self.open.contains(&s.screen);
                    let key = s.screen.clone();
                    let color = if s.used == s.total {
                        cx.theme().success
                    } else if s.used > 0 {
                        cx.theme().warning
                    } else {
                        cx.theme().danger.opacity(0.6)
                    };
                    let frac = (model::pct(s.used, s.total).max(4)) as f32 / 100.0;
                    let (h1, h2) = (model::handoff(s, true), model::handoff(s, false));
                    v_flex()
                        .when(i > 0, |v| v.border_t_1().border_color(cx.theme().border))
                        .child(
                            h_flex()
                                .gap_3()
                                .px_4()
                                .py_2p5()
                                .child(
                                    h_flex()
                                        .id(SharedString::from(format!("screen-{}", s.screen)))
                                        .flex_1()
                                        .min_w_0()
                                        .gap_2()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !this.open.remove(&key) {
                                                this.open.insert(key.clone());
                                            }
                                            cx.notify();
                                        }))
                                        .child(
                                            Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight })
                                                .small()
                                                .text_color(muted),
                                        )
                                        .child(mono(s.screen.clone(), cx).truncate()),
                                )
                                .child(bar(frac, color, px(112.), cx))
                                .child(mono(format!("{}/{}", s.used, s.total), cx).w(px(56.)).text_right().text_color(muted))
                                .child(if s.used < s.total {
                                    h_flex()
                                        .w(px(210.))
                                        .gap_0p5()
                                        .child(
                                            Button::new(SharedString::from(format!("ai-sc-{}", s.screen)))
                                                .ghost()
                                                .small()
                                                .icon(IconName::Bot)
                                                .label("AI로 시나리오")
                                                .tooltip("이 화면의 빈 요소를 확인하는 시나리오를 AI로 만들기")
                                                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::Ai(Some(h1.clone()))))),
                                        )
                                        .child(
                                            Button::new(SharedString::from(format!("ai-qa-{}", s.screen)))
                                                .ghost()
                                                .small()
                                                .label("AI QA")
                                                .tooltip("이 화면의 빈 요소를 AI QA 목표로")
                                                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Nav::Ai(Some(h2.clone()))))),
                                        )
                                        .into_any_element()
                                } else {
                                    div().w(px(210.)).into_any_element()
                                }),
                        )
                        .when(open, |v| {
                            v.child(
                                v_flex()
                                    .gap_1()
                                    .px_11()
                                    .py_2p5()
                                    .bg(cx.theme().muted.opacity(0.3))
                                    .children(s.ids.iter().map(|x| {
                                        h_flex()
                                            .flex_wrap()
                                            .gap_2()
                                            .child(div().size_2().flex_shrink_0().rounded_full().bg(if x.scenarios.is_empty() {
                                                cx.theme().border
                                            } else {
                                                cx.theme().success
                                            }))
                                            .child(mono(x.id.clone(), cx))
                                            .children(x.scenarios.iter().map(|n| {
                                                let name = n.clone();
                                                mono(n.clone(), cx)
                                                    .id(SharedString::from(format!("use-{}-{n}", x.id)))
                                                    .text_color(cx.theme().primary)
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |_, _, _, cx| {
                                                        cx.emit(Nav::Edit { kind: "scenario", name: name.clone() })
                                                    }))
                                            }))
                                            .when(x.scenarios.is_empty(), |h| {
                                                h.child(div().text_xs().text_color(muted).child("시나리오 없음"))
                                            })
                                    })),
                            )
                        })
                }))
                .into_any_element()
        };
        v_flex()
            .child(header)
            .child(stats)
            .child(filters)
            .child(card(cx).child(list))
            .when(!cov.extra.is_empty(), |v| {
                v.child(
                    card(cx)
                        .mt_4()
                        .child(card_head(
                            "그 밖에 시나리오가 쓰는 ID (앱이 직접 붙인 것)",
                            vec![badge(cov.extra.len().to_string(), BadgeTone::Muted, cx)
                                .into_any_element()],
                            cx,
                        ))
                        .child(v_flex().p_4().gap_1().children(cov.extra.iter().map(|x| {
                            h_flex().gap_2().child(mono(x.id.clone(), cx)).child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(format!("{}개 시나리오", x.scenarios.len())),
                            )
                        }))),
                )
            })
    }
}
