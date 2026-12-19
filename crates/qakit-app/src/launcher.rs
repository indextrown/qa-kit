//! 처음 화면 (R14, Swift `LauncherView`): 최근 작업공간(최대 10개)과 폴더 열기, 새 버전 · 환경 점검 알림.

use std::path::Path;

use gpui::{div, prelude::*, px, Context, FontWeight, SharedString, Window};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{h_flex, v_flex, ActiveTheme, Icon, IconName, Sizable};

use crate::state::{model, SettingsTab};
use crate::{shell, OpenFolder, OpenRecent};

pub struct LauncherView;

impl LauncherView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.observe(&model(cx), |_, _, cx| cx.notify()).detach();
        LauncherView
    }
}

impl Render for LauncherView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let m = model(cx).read(cx);
        let recents = m.settings.recents.clone();
        let (problems, unknowns) = (m.checks.problems(), m.checks.unknowns());
        let update = m
            .updater
            .has_update()
            .then(|| m.updater.latest.as_ref().map(|r| r.version.clone()))
            .flatten();
        let muted = cx.theme().muted_foreground;
        let has_kit = crate::kit::has_qakit();

        let banner = |id: &'static str, text: String, color, tab: SettingsTab| {
            Button::new(id)
                .ghost()
                .small()
                .text_color(color)
                .label(text)
                .on_click(move |_, _, cx| crate::show_settings(tab, cx))
        };

        let list = if recents.is_empty() {
            div()
                .px_7()
                .pt_2()
                .text_sm()
                .text_color(muted)
                .child("아직 연 작업공간이 없습니다.\n아래 \"폴더 열기\"로 qakit.yml이 있는 폴더를 고르세요.")
                .into_any_element()
        } else {
            v_flex()
                .id("recents")
                .flex_1()
                .overflow_y_scroll()
                .px_4()
                .gap_0p5()
                .children(
                    recents
                        .into_iter()
                        .enumerate()
                        .map(|(i, path)| recent_row(i, path, cx).into_any_element()),
                )
                .into_any_element()
        };

        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                v_flex()
                    .px_7()
                    .pt_9()
                    .pb_4()
                    .gap_1()
                    .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child("QA Kit"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(if has_kit { muted } else { cx.theme().danger })
                            .child(if has_kit {
                                format!("qakit {}", crate::kit::version())
                            } else {
                                "도구 폴더를 찾지 못했습니다 (Resources/kit)".into()
                            }),
                    ),
            )
            .child(
                v_flex()
                    .px_5()
                    .pb_3()
                    .items_start()
                    .when_some(update, |v, ver| {
                        v.child(banner(
                            "update",
                            format!("새 버전 {ver}이 있습니다 — 설정에서 업데이트"),
                            cx.theme().primary,
                            SettingsTab::General,
                        ))
                    })
                    .when(problems > 0, |v| {
                        v.child(banner(
                            "problems",
                            format!("필수 도구 {problems}개가 없습니다 — 환경 점검 보기"),
                            cx.theme().warning,
                            SettingsTab::Check,
                        ))
                    })
                    .when(problems == 0 && unknowns > 0, |v| {
                        v.child(banner(
                            "unknowns",
                            format!("환경 점검 {unknowns}개 항목을 확인하지 못했습니다 — 환경 점검 보기"),
                            cx.theme().warning,
                            SettingsTab::Check,
                        ))
                    }),
            )
            .child(
                div()
                    .px_7()
                    .pb_1p5()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted)
                    .child("최근 작업공간"),
            )
            .child(div().flex_1().min_h_0().flex().flex_col().child(list))
            .child(
                h_flex()
                    .px_5()
                    .py_3p5()
                    .gap_3()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(muted)
                            .child("작업공간이 없으면 터미널에서 qakit init <앱 프로젝트> --worktree"),
                    )
                    .child(
                        Button::new("open-folder")
                            .primary()
                            .label("폴더 열기…")
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(OpenFolder), cx)),
                    ),
            )
    }
}

fn recent_row(i: usize, path: String, cx: &mut Context<LauncherView>) -> impl IntoElement {
    let p = Path::new(&path);
    let exists = p.join("qakit.yml").exists();
    let title = shell::workspace_title(p);
    let sub = format!("{}{}", shell::tilde(p), if exists { "" } else { " — 없음" });
    let muted = cx.theme().muted_foreground;
    let hover_bg = cx.theme().muted;
    let (open_path, finder_path, remove_path) = (path.clone(), path.clone(), path.clone());
    h_flex()
        .id(("recent", i))
        .group("recent-row")
        .gap_2p5()
        .px_3()
        .py_2()
        .rounded_lg()
        .when(!exists, |r| r.opacity(0.5))
        .when(exists, |r| {
            r.cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_, window, cx| {
                    window.dispatch_action(
                        Box::new(OpenRecent {
                            path: open_path.clone(),
                        }),
                        cx,
                    )
                })
        })
        .child(Icon::new(IconName::Folder).text_color(cx.theme().primary))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .truncate()
                        .child(SharedString::from(sub)),
                ),
        )
        .child(
            h_flex()
                .gap_1()
                .invisible()
                .group_hover("recent-row", |s| s.visible())
                .child(
                    Button::new(("finder", i))
                        .ghost()
                        .xsmall()
                        .icon(IconName::FolderOpen)
                        .tooltip("Finder에서 보기")
                        .on_click(move |_, _, cx| cx.reveal_path(Path::new(&finder_path))),
                )
                .child(
                    Button::new(("remove", i))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .tooltip("목록에서 빼기")
                        .on_click(move |_, _, cx| {
                            let path = remove_path.clone();
                            model(cx).update(cx, |m, cx| {
                                m.remove_recent(&path);
                                cx.notify();
                            });
                            crate::rebuild_menus(cx);
                        }),
                ),
        )
        .min_h(px(44.))
}
