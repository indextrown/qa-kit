//! 설정 창 (R22, Swift `SettingsView`): 일반(화면 크기 · 테마 · 메뉴 막대 · 닫기 확인 · 업데이트) · 명령줄 · 스킬 · 환경 점검.

use std::path::{Path, PathBuf};

use gpui::{
    div, prelude::*, px, ClipboardItem, Context, FontWeight, PromptLevel, SharedString, Window,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::switch::Switch;
use gpui_component::tab::{Tab, TabBar};
use gpui_component::{h_flex, v_flex, ActiveTheme, Disableable, Icon, IconName, Sizable};

use crate::state::{model, zoom_in, zoom_out, Check, SettingsTab, ThemeChoice};
use crate::updater::{self, Phase};

const TABS: [(SettingsTab, &str); 4] = [
    (SettingsTab::General, "일반"),
    (SettingsTab::Cli, "명령줄"),
    (SettingsTab::Skills, "스킬"),
    (SettingsTab::Check, "환경 점검"),
];

/// `install-skill`이 만드는 심볼릭 링크의 상태.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkState {
    /// 이 앱(도구 폴더)을 가리켜요.
    App,
    /// 다른 곳(git으로 설치한 qakit 등)을 가리켜요.
    Other(PathBuf),
    Missing,
    /// 링크가 아닌 파일이에요 (직접 확인).
    NotLink,
}

pub fn link_targets() -> [(&'static str, PathBuf, SettingsTab); 3] {
    let home = qakit_core::base::home_dir();
    [
        (
            "qakit 명령",
            home.join(".local/bin/qakit"),
            SettingsTab::Cli,
        ),
        (
            "Claude Code 스킬",
            home.join(".claude/skills/qa-kit"),
            SettingsTab::Skills,
        ),
        (
            "Codex 스킬",
            home.join(".agents/skills/qa-kit"),
            SettingsTab::Skills,
        ),
    ]
}

pub fn link_state(link: &Path, kit: &Path) -> LinkState {
    let kit = kit.canonicalize().unwrap_or_else(|_| kit.to_path_buf());
    match std::fs::read_link(link) {
        Ok(dest) => {
            let abs = link.parent().unwrap_or(Path::new("/")).join(dest);
            let abs = abs.canonicalize().unwrap_or(abs);
            if abs.starts_with(&kit) {
                LinkState::App
            } else {
                LinkState::Other(abs)
            }
        }
        Err(_) if link.exists() => LinkState::NotLink,
        Err(_) => LinkState::Missing,
    }
}

pub struct SettingsView {
    output: String,
    working: bool,
}

impl SettingsView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.observe(&model(cx), |_, _, cx| cx.notify()).detach();
        SettingsView {
            output: String::new(),
            working: false,
        }
    }

    fn install(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kit = crate::kit::dir().to_path_buf();
        let other = link_targets()
            .iter()
            .any(|(_, p, _)| matches!(link_state(p, &kit), LinkState::Other(_)));
        if other {
            let answer = window.prompt(
                PromptLevel::Warning,
                "다른 qakit 설치를 이 앱으로 바꿀까요?",
                Some("지금 연결은 다른 도구 폴더(git 설치 등)를 가리킵니다. 바꾸면 터미널의 qakit과 AI 스킬이 이 앱 안 도구를 씁니다."),
                &["바꾸기", "취소"],
                cx,
            );
            cx.spawn_in(window, async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update(cx, |this, cx| this.run_install(cx));
                }
            })
            .detach();
        } else {
            self.run_install(cx);
        }
    }

    fn run_install(&mut self, cx: &mut Context<Self>) {
        self.working = true;
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { crate::kit::capture(&["install-skill"]) });
        cx.spawn(async move |this, cx| {
            let (out, err, _) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.working = false;
                this.output = format!("{out}{err}").trim().to_string();
                cx.notify();
            });
        })
        .detach();
    }

    /// 이 앱을 가리키는 링크만 지워요 (git 설치 등 다른 곳 링크는 그대로).
    fn remove_app_links(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        let kit = crate::kit::dir().to_path_buf();
        let mut gone: Vec<&str> = Vec::new();
        for (name, p, t) in link_targets() {
            if t == tab
                && link_state(&p, &kit) == LinkState::App
                && std::fs::remove_file(&p).is_ok()
            {
                gone.push(name);
            }
        }
        // 앞서 연결할 때의 "설치됨" 기록이 남아 있으면 지금 상태(없음)와 어긋나 보여요 → 푼 것을 적어요.
        self.output = if gone.is_empty() {
            String::new()
        } else {
            format!("연결을 풀었어요: {}", gone.join(", "))
        };
        cx.notify();
    }

    fn general(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let m = model(cx).read(cx);
        let s = m.settings.clone();
        let up = &m.updater;
        let muted = cx.theme().muted_foreground;
        let status = up.status();
        let phase = up.phase.clone();
        let has_update = up.has_update();
        let can_install = updater::can_install();
        let last = s.update_last_checked.map(|t| {
            let (y, mo, d, h, mi, _) = qakit_core::base::local_time(t as i64);
            format!("마지막 확인 {y}-{mo:02}-{d:02} {h:02}:{mi:02}")
        });
        let theme_button = |id: &'static str, label: &'static str, choice: ThemeChoice| {
            Button::new(id)
                .small()
                .label(label)
                .when(s.theme == choice, |b| b.primary())
                .on_click(move |_, _, cx| crate::set_theme(choice, cx))
        };
        v_flex()
            .gap_5()
            .child(section(
                "화면",
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().w(px(72.)).child("화면 크기"))
                            .child(Button::new("zoom-out").small().label("축소").on_click(|_, _, cx| {
                                crate::set_zoom(zoom_out(model(cx).read(cx).settings.zoom), cx)
                            }))
                            .child(Button::new("zoom-reset").small().label("100%").on_click(|_, _, cx| crate::set_zoom(1.0, cx)))
                            .child(Button::new("zoom-in").small().label("확대").on_click(|_, _, cx| {
                                crate::set_zoom(zoom_in(model(cx).read(cx).settings.zoom), cx)
                            }))
                            .child(div().w(px(48.)).text_right().child(format!("{}%", (s.zoom * 100.0).round() as i32)))
                            .child(div().ml_auto().text_xs().text_color(muted).child("⌘− · ⌘0 · ⌘+")),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().w(px(72.)).child("테마"))
                            .child(theme_button("t-light", "밝게", ThemeChoice::Light))
                            .child(theme_button("t-dark", "어둡게", ThemeChoice::Dark))
                            .child(theme_button("t-system", "시스템", ThemeChoice::System)),
                    )
                    .child(div().text_xs().text_color(muted).child(
                        "모든 창의 글자 · 화면 크기입니다. 작거나 크면 바꾸세요.",
                    )),
            ))
            .child(section(
                "업데이트",
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .child(div().font_weight(FontWeight::MEDIUM).child(SharedString::from(status)))
                                    .when_some(last, |v, l| v.child(div().text_xs().text_color(muted).child(l))),
                            )
                            .when(
                                has_update && !matches!(phase, Phase::Downloading(_) | Phase::Installing),
                                |h| {
                                    h.child(if can_install {
                                        Button::new("install")
                                            .small()
                                            .primary()
                                            .label("업데이트하고 다시 켜기")
                                            .on_click(|_, _, cx| updater::install(cx))
                                    } else {
                                        Button::new("release-page")
                                            .small()
                                            .label("릴리스 페이지")
                                            .on_click(|_, _, cx| updater::open_release_page(cx))
                                    })
                                },
                            )
                            .child(
                                Button::new("check-update")
                                    .small()
                                    .label("새 버전 확인")
                                    .loading(matches!(phase, Phase::Checking))
                                    .disabled(matches!(phase, Phase::Downloading(_) | Phase::Installing))
                                    .on_click(|_, _, cx| updater::check(cx)),
                            ),
                    )
                    .when(has_update && !can_install, |v| {
                        v.child(div().text_xs().text_color(muted).child(
                            "이 앱은 저장소에서 만든 개발용이라 자동으로 바꾸지 않습니다. 릴리스의 DMG로 설치한 앱만 바꿉니다.",
                        ))
                    })
                    .child(toggle("auto-check", "켤 때 새 버전 확인 (하루 한 번)", s.update_auto_check, |s, v| {
                        s.update_auto_check = v
                    })),
            ))
            .child(section(
                "창",
                v_flex()
                    .gap_2()
                    .child(toggle(
                        "status-item",
                        "메뉴 막대에 아이콘 보이기 (열린 작업공간 · 실행 중 표시)",
                        s.show_status_item,
                        |s, v| s.show_status_item = v,
                    ))
                    .child(toggle(
                        "confirm-busy",
                        "시나리오 · AI · 녹화가 도는 중이면 창을 닫거나 끄기 전에 묻기",
                        s.confirm_when_busy,
                        |s, v| s.confirm_when_busy = v,
                    )),
            ))
            .child(section(
                "정보",
                v_flex()
                    .gap_1()
                    .text_sm()
                    .child(info_row("qakit", crate::kit::version()))
                    .child(info_row(
                        "도구 폴더",
                        crate::shell::tilde(crate::kit::dir()),
                    ))
                    .child(info_row(
                        "빌드 결과",
                        crate::shell::tilde(qakit_core::base::work_dir()),
                    )),
            ))
    }

    fn links(&self, tab: SettingsTab, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = crate::kit::dir().to_path_buf();
        let muted = cx.theme().muted_foreground;
        let rows: Vec<(&str, PathBuf, LinkState)> = link_targets()
            .into_iter()
            .filter(|(_, _, t)| *t == tab)
            .map(|(l, p, _)| {
                let st = link_state(&p, &kit);
                (l, p, st)
            })
            .collect();
        let any_app = rows.iter().any(|r| r.2 == LinkState::App);
        let any_other = rows.iter().any(|r| matches!(r.2, LinkState::Other(_)));
        let intro = if tab == SettingsTab::Cli {
            "터미널의 `qakit` 명령이 이 앱 안 도구를 쓰게 연결합니다. 앱을 업데이트하면 따라 바뀝니다."
        } else {
            "Claude Code · Codex 스킬(/qa-kit, $qa-kit)이 이 앱 안 도구를 쓰게 연결합니다. 앱을 업데이트하면 따라 바뀝니다."
        };
        v_flex()
            .gap_3()
            .child(div().text_sm().text_color(muted).child(intro))
            .child(v_flex().children(rows.into_iter().map(|(label, path, st)| {
                let (icon, color, text) = match &st {
                    LinkState::App => (IconName::CircleCheck, cx.theme().success, "이 앱".to_string()),
                    LinkState::Other(p) => (
                        IconName::TriangleAlert,
                        cx.theme().warning,
                        format!("다른 곳: {}", crate::shell::tilde(p)),
                    ),
                    LinkState::Missing => (IconName::Minus, muted, "없음".into()),
                    LinkState::NotLink => (
                        IconName::CircleX,
                        cx.theme().danger,
                        "링크가 아닌 파일 (직접 확인)".into(),
                    ),
                };
                h_flex()
                    .gap_2p5()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(Icon::new(icon).text_color(color))
                    .child(
                        v_flex()
                            .flex_1()
                            .child(div().font_weight(FontWeight::MEDIUM).child(label))
                            .child(div().text_xs().text_color(muted).child(crate::shell::tilde(&path))),
                    )
                    .child(div().max_w(px(260.)).text_xs().text_color(muted).truncate().child(text))
            })))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("link-install")
                            .small()
                            .primary()
                            .label(if self.working { "연결하는 중…" } else { "이 앱으로 연결" })
                            .disabled(self.working || !crate::kit::has_qakit())
                            .on_click(cx.listener(|this, _, window, cx| this.install(window, cx))),
                    )
                    .child(
                        Button::new("link-remove")
                            .small()
                            .label("이 앱 연결 풀기")
                            .disabled(!any_app)
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_app_links(tab, cx))),
                    ),
            )
            .when(tab == SettingsTab::Skills, |v| {
                v.child(div().text_xs().text_color(muted).child(
                    "연결은 qakit install-skill로 명령줄과 스킬을 함께 만듭니다.",
                ))
            })
            .when(any_other, |v| {
                v.child(div().text_xs().text_color(cx.theme().warning).child(
                    "다른 곳(git으로 설치한 qakit 등)을 가리키는 연결이 있습니다. \"이 앱으로 연결\"을 누르면 앱 쪽으로 바뀝니다 — 되돌리려면 그 도구 폴더에서 bin/qakit install-skill.",
                ))
            })
            .when(!self.output.is_empty(), |v| {
                v.child(
                    div()
                        .p_2()
                        .rounded_md()
                        .bg(cx.theme().muted)
                        .text_xs()
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(SharedString::from(self.output.clone())),
                )
            })
    }

    fn checks(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let checks = model(cx).read(cx).checks.clone();
        let muted = cx.theme().muted_foreground;
        let (problems, unknowns) = (checks.problems(), checks.unknowns());
        let summary = if checks.running {
            "점검하는 중…".to_string()
        } else if checks.rows.is_empty() && checks.error.is_none() {
            "아직 점검하지 않음".into()
        } else if problems > 0 {
            format!(
                "필수 도구 {problems}개가 없습니다{}",
                if unknowns > 0 {
                    format!(" · {unknowns}개 확인 못 함")
                } else {
                    String::new()
                }
            )
        } else if unknowns > 0 {
            format!("필수 항목 {unknowns}개를 확인하지 못했습니다 — 다시 점검해 보세요")
        } else {
            "필수 도구가 모두 있습니다".into()
        };
        let mut groups = Vec::new();
        for (need, title) in [
            ("필수", "필수 (iOS QA)"),
            ("AI", "AI QA (쓸 때만)"),
            ("안드로이드", "안드로이드 (쓸 때만)"),
        ] {
            let rows: Vec<Check> = checks
                .rows
                .iter()
                .filter(|r| r.need == need)
                .cloned()
                .collect();
            if rows.is_empty() {
                continue;
            }
            groups.push(
                v_flex()
                    .child(
                        div()
                            .pt_2p5()
                            .pb_1()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(muted)
                            .child(title),
                    )
                    .children(
                        rows.into_iter()
                            .map(|r| check_row(r, cx).into_any_element()),
                    ),
            );
        }
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::MEDIUM)
                            .child(summary),
                    )
                    .child(
                        Button::new("recheck")
                            .small()
                            .label("다시 점검")
                            .loading(checks.running)
                            .disabled(checks.running)
                            .on_click(|_, _, cx| crate::run_checks(false, cx)),
                    ),
            )
            .when_some(checks.error.clone(), |v, e| {
                v.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .font_family(cx.theme().mono_font_family.clone())
                        .child(SharedString::from(e)),
                )
            })
            .children(groups)
    }
}

fn section(title: &'static str, body: impl IntoElement) -> impl IntoElement {
    v_flex()
        .gap_2()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(body)
}

fn info_row(label: &'static str, value: String) -> impl IntoElement {
    h_flex()
        .gap_2()
        .child(div().w(px(72.)).child(label))
        .child(div().truncate().child(SharedString::from(value)))
}

fn toggle(
    id: &'static str,
    label: &'static str,
    on: bool,
    set: fn(&mut crate::state::Settings, bool),
) -> impl IntoElement {
    Switch::new(id)
        .checked(on)
        .label(label)
        .on_click(move |v, _, cx| {
            let v = *v;
            model(cx).update(cx, |m, cx| {
                set(&mut m.settings, v);
                m.settings.save();
                cx.notify();
            });
            crate::tray::sync(cx);
        })
}

fn check_row(r: Check, cx: &mut Context<SettingsView>) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    let required = r.need == "필수";
    let (icon, color) = if r.ok {
        (IconName::CircleCheck, cx.theme().success)
    } else if r.unknown {
        (IconName::CircleAlert, cx.theme().warning)
    } else if required {
        (IconName::CircleX, cx.theme().danger)
    } else {
        (IconName::Minus, muted)
    };
    let hint = r.hint.clone();
    h_flex()
        .items_start()
        .gap_2p5()
        .py_1p5()
        .child(Icon::new(icon).text_color(color))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().font_weight(FontWeight::MEDIUM).child(r.name.clone()))
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .truncate()
                        .child(r.detail.clone()),
                )
                .when(!hint.is_empty(), |v| {
                    v.child(
                        h_flex()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .child(SharedString::from(hint.clone())),
                            )
                            .child(
                                Button::new(SharedString::from(format!("copy-{}", r.key)))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Copy)
                                    .tooltip("복사")
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            hint.clone(),
                                        ))
                                    }),
                            ),
                    )
                }),
        )
}

impl Render for SettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = model(cx).read(cx).settings_tab;
        let index = TABS.iter().position(|(t, _)| *t == tab).unwrap_or(0);
        let body = match tab {
            SettingsTab::General => self.general(cx).into_any_element(),
            SettingsTab::Cli | SettingsTab::Skills => self.links(tab, cx).into_any_element(),
            SettingsTab::Check => self.checks(cx).into_any_element(),
        };
        if tab == SettingsTab::Check {
            let m = model(cx).read(cx);
            if m.checks.rows.is_empty() && !m.checks.running && m.checks.error.is_none() {
                cx.defer(|cx| crate::run_checks(false, cx));
            }
        }
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                TabBar::new("settings-tabs")
                    .px_4()
                    .pt_2()
                    .underline()
                    .selected_index(index)
                    .children(TABS.iter().map(|(_, label)| Tab::new().label(*label)))
                    .on_click(|i, _, cx| {
                        let tab = TABS[*i].0;
                        model(cx).update(cx, |m, cx| {
                            m.settings_tab = tab;
                            cx.notify();
                        })
                    }),
            )
            .child(
                div()
                    .id("settings-body")
                    .flex_1()
                    .overflow_y_scroll()
                    .p_5()
                    .child(body),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_states() {
        let dir = std::env::temp_dir().join(format!("qakit-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let kit = dir.join("kit");
        let other = dir.join("other");
        std::fs::create_dir_all(kit.join("bin")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(kit.join("bin/qakit"), "").unwrap();
        std::os::unix::fs::symlink(kit.join("bin/qakit"), dir.join("app-link")).unwrap();
        std::os::unix::fs::symlink(&other, dir.join("other-link")).unwrap();
        std::fs::write(dir.join("plain"), "").unwrap();
        assert_eq!(link_state(&dir.join("app-link"), &kit), LinkState::App);
        assert!(matches!(
            link_state(&dir.join("other-link"), &kit),
            LinkState::Other(_)
        ));
        assert_eq!(link_state(&dir.join("plain"), &kit), LinkState::NotLink);
        assert_eq!(link_state(&dir.join("none"), &kit), LinkState::Missing);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
