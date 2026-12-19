//! QA Kit 맥 앱 (gpui) — 7단계 셸: 런처 · 작업공간 창 · 앱 메뉴 · 메뉴 막대 · 설정 · 업데이트.
//!
//! Swift `AppDelegate`가 하던 일이에요. 화면 본문(라이브 · 시나리오 · 결과)은 8 · 9단계에서 채워요.
//! `--synthetic` · `--spike <UDID>`는 1단계 실험(실시간 화면 60fps)을 그대로 띄워요.

mod device_card;
mod kit;
mod launcher;
mod live;
#[cfg(debug_assertions)]
mod poke;
mod screens;
mod settings_view;
mod shell;
mod spike;
mod state;
mod tray;
mod updater;
mod workspace;

use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use gpui::{
    actions, point, prelude::*, px, size, Action, AnyWindowHandle, App, Bounds, KeyBinding, Menu,
    MenuItem, OsAction, PathPromptOptions, PromptLevel, QuitMode, SharedString, TitlebarOptions,
    WindowBounds, WindowKind, WindowOptions,
};
use gpui_component::{Root, Theme, ThemeMode};
use gpui_platform::application;
use qakit_core::app_open::{take_request, REQUEST_MAX_AGE};

use crate::launcher::LauncherView;
use crate::settings_view::SettingsView;
use crate::state::{model, AppModel, Checks, Model, SettingsTab, ThemeChoice};
use crate::workspace::WorkspaceView;

actions!(
    qakit_app,
    [
        About,
        OpenSettings,
        OpenFolder,
        ShowLauncher,
        CloseWindow,
        Minimize,
        ZoomWindow,
        ToggleFullScreen,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        ToggleSidebar,
        CheckForUpdates,
        OpenDocs,
        OpenReleases,
        Hide,
        HideOthers,
        ShowAll,
        Quit,
    ]
);

/// 최근 작업공간 열기 (메뉴 · 런처 · 사이드바 바꾸기).
#[derive(Clone, PartialEq, Action)]
#[action(namespace = qakit_app, no_json)]
pub struct OpenRecent {
    pub path: String,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--synthetic") => return spike::run("--synthetic".into()),
        Some("--spike") => {
            return spike::run(args.get(1).cloned().unwrap_or_else(|| "--synthetic".into()))
        }
        _ => {}
    }
    // 스레드를 띄우기 전에: Finder에서 켜면 PATH가 /usr/bin:/bin뿐이라 로그인 셸 것을 읽어요 (R33).
    kit::apply_login_env();
    let start_paths = shell::paths_from_args(&args);

    // 앱이 켜지기 전 · 켜진 뒤의 열기 요청(Finder · `open -a` · `qakit ui`)을 함께 받아요.
    let (url_tx, url_rx) = mpsc::channel::<Vec<String>>();
    let app = application().with_assets(AppAssets);
    app.on_open_urls(move |urls| {
        let _ = url_tx.send(urls);
    });
    app.on_reopen(|cx| {
        if model(cx).read(cx).windows.is_empty() {
            show_launcher(cx);
        }
    });
    app.run(move |cx| {
        gpui_component::init(cx);
        let app_model = cx.new(|_| AppModel::new());
        cx.set_global(Model(app_model));
        cx.set_quit_mode(QuitMode::Explicit);
        bind_keys(cx);
        screens::editor::bind_keys(cx);
        screens::live::bind_keys(cx);
        register_actions(cx);
        apply_zoom(cx);
        apply_look(cx);
        rebuild_menus(cx);
        tray::start(cx);

        cx.on_window_closed(window_closed).detach();
        cx.on_app_quit(|cx| {
            // 도는 실행 · AI · 터치 도우미를 멈추고(R24), 받아 둔 업데이트가 있으면 끝난 뒤 바꿔요.
            let m = model(cx).read(cx);
            let jobs: Vec<_> = m.jobs.values().cloned().collect();
            let devices: Vec<_> = m.devices.values().cloned().collect();
            let pending = m.updater.pending.clone();
            // 기기 화면 줄기(simscreen · screenrecord)와 녹화도 끝내요 (D-24). 녹화는 파일을 닫을 때까지 기다려요.
            for d in &devices {
                d.stop();
            }
            for j in &jobs {
                j.shutdown();
            }
            if let Some(new_app) = pending {
                updater::launch_pending_swap(&new_app);
            }
            async {}
        })
        .detach();

        let mut opened = false;
        for p in start_paths.iter() {
            open_workspace(p, cx);
            opened = true;
        }
        // 켜질 때 함께 온 열기 요청은 바로, 뒤에 오는 것은 받는 대로.
        while let Ok(urls) = url_rx.try_recv() {
            opened |= open_urls(urls, cx);
        }
        if !opened {
            show_launcher(cx);
        }
        // 개발 빌드에서 정리 확인용: `QAKIT_APP_QUIT_AFTER=<초>`면 그만큼 뒤 ⌘Q와 같은 길로 꺼요.
        #[cfg(debug_assertions)]
        poke::start(cx);
        #[cfg(debug_assertions)]
        if let Some(secs) = std::env::var("QAKIT_APP_QUIT_AFTER")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
        {
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(secs))
                    .await;
                cx.update(quit);
            })
            .detach();
        }
        cx.spawn(async move |cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            while let Ok(urls) = url_rx.try_recv() {
                cx.update(|cx| {
                    open_urls(urls, cx);
                });
            }
        })
        .detach();

        run_checks(true, cx);
        updater::check_if_due(cx);
        cx.activate(true);
    });
}

fn open_urls(urls: Vec<String>, cx: &mut App) -> bool {
    let mut opened = false;
    for url in urls {
        if let Some(p) = shell::path_from_url(&url) {
            open_workspace(&p, cx);
            opened = true;
        }
    }
    opened
}

// 기본 아이콘(`Assets`)에 없는 Lucide 아이콘 중 화면이 쓰는 것만 더 담아요 (`screens::lucide`).
gpui_kit_assets::icon_assets!(
    ExtraIcons,
    [
        Tag,
        Save,
        Pencil,
        Camera,
        FileCode,
        Layers,
        SquareCheck,
        SquareX,
        Radio,
        Image,
        RotateCcw,
        ScanLine,
        MousePointer2,
        MousePointerClick,
        SquareMousePointer,
        Zap,
        Circle,
        Hand,
        Timer,
        Keyboard,
        ListChecks,
        Bug,
        Send,
        MessageSquare,
        MessageSquarePlus,
        ClipboardList,
        FileCheck,
        Wrench,
        MonitorSmartphone,
        Clock,
        Trash,
        TriangleAlert,
        CircleCheck,
        FolderOpen
    ]
);

/// AI · 실행기 커서 (`device::Robot`): 채운 화살표와 그보다 조금 큰 테두리. 끝이 (3,2)예요.
const CURSOR_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M3 2 L3 18.5 L7.2 14.6 L10.1 21 L12.9 19.8 L10.1 13.5 L16 13.5 Z" fill="black"/></svg>"#;
const CURSOR_EDGE_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M3 2 L3 18.5 L7.2 14.6 L10.1 21 L12.9 19.8 L10.1 13.5 L16 13.5 Z" fill="black" stroke="black" stroke-width="2.6" stroke-linejoin="round"/></svg>"#;

/// 기본 아이콘 + 더 담은 아이콘.
struct AppAssets;

impl gpui::AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        match path {
            "icons/qakit-cursor.svg" => return Ok(Some(CURSOR_SVG.as_bytes().into())),
            "icons/qakit-cursor-edge.svg" => return Ok(Some(CURSOR_EDGE_SVG.as_bytes().into())),
            _ => {}
        }
        match ExtraIcons.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => gpui_kit_assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let mut all = gpui_kit_assets::Assets.list(path)?;
        all.extend(ExtraIcons.list(path)?);
        Ok(all)
    }
}

fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-o", OpenFolder, None),
        KeyBinding::new("cmd-shift-l", ShowLauncher, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
        KeyBinding::new("cmd-=", ZoomIn, None),
        KeyBinding::new("cmd-+", ZoomIn, None),
        KeyBinding::new("cmd--", ZoomOut, None),
        KeyBinding::new("cmd-0", ZoomReset, None),
        KeyBinding::new("cmd-\\", ToggleSidebar, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
    ]);
}

fn register_actions(cx: &mut App) {
    cx.on_action(|_: &About, cx| about(cx));
    cx.on_action(|_: &OpenSettings, cx| show_settings(SettingsTab::General, cx));
    cx.on_action(|_: &OpenFolder, cx| choose_folder(cx));
    cx.on_action(|_: &ShowLauncher, cx| show_launcher(cx));
    cx.on_action(|a: &OpenRecent, cx| open_workspace(Path::new(&a.path), cx));
    // ⌘W: 작업공간 창이면 빨간 단추처럼 닫기 확인을 거쳐요.
    cx.on_action(|_: &CloseWindow, cx| with_active_window(cx, workspace::try_close));
    cx.on_action(|_: &Minimize, cx| with_active_window(cx, |w, _| w.minimize_window()));
    cx.on_action(|_: &ZoomWindow, cx| with_active_window(cx, |w, _| w.zoom_window()));
    cx.on_action(|_: &ToggleFullScreen, cx| with_active_window(cx, |w, _| w.toggle_fullscreen()));
    cx.on_action(|_: &ZoomIn, cx| {
        let z = model(cx).read(cx).settings.zoom;
        set_zoom(state::zoom_in(z), cx)
    });
    cx.on_action(|_: &ZoomOut, cx| {
        let z = model(cx).read(cx).settings.zoom;
        set_zoom(state::zoom_out(z), cx)
    });
    cx.on_action(|_: &ZoomReset, cx| set_zoom(1.0, cx));
    cx.on_action(|_: &ToggleSidebar, cx| {
        model(cx).update(cx, |m, cx| {
            m.settings.sidebar_collapsed = !m.settings.sidebar_collapsed;
            m.settings.save();
            cx.notify();
        })
    });
    cx.on_action(|_: &CheckForUpdates, cx| {
        updater::check(cx);
        show_settings(SettingsTab::General, cx);
    });
    cx.on_action(|_: &OpenDocs, cx| cx.open_url("https://github.com/indextrown/qa-kit#readme"));
    cx.on_action(|_: &OpenReleases, cx| cx.open_url(qakit_core::app_open::RELEASES_URL));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Quit, cx| quit(cx));
}

fn with_active_window(cx: &mut App, f: impl FnOnce(&mut gpui::Window, &mut App)) {
    if let Some(h) = cx.active_window().or_else(|| cx.windows().first().copied()) {
        let _ = h.update(cx, |_, window, cx| f(window, cx));
    }
}

// ─────────────────────────────── 메뉴 ───────────────────────────────

/// 앱 메뉴 (최근 작업공간이 바뀌면 다시 만들어요).
pub fn rebuild_menus(cx: &mut App) {
    let recents = model(cx).read(cx).settings.recents.clone();
    let mut recent_items: Vec<MenuItem> = recents
        .iter()
        .map(|p| MenuItem::action(shell::tilde(Path::new(p)), OpenRecent { path: p.clone() }))
        .collect();
    if recent_items.is_empty() {
        recent_items.push(MenuItem::action("작업공간 목록", ShowLauncher));
    }
    use gpui_component::input as edit;
    cx.set_menus(vec![
        Menu {
            name: "QA Kit".into(),
            items: vec![
                MenuItem::action("QA Kit 정보", About),
                MenuItem::action("새 버전 확인…", CheckForUpdates),
                MenuItem::separator(),
                MenuItem::action("설정…", OpenSettings),
                MenuItem::separator(),
                MenuItem::action("QA Kit 가리기", Hide),
                MenuItem::action("기타 가리기", HideOthers),
                MenuItem::action("모두 보기", ShowAll),
                MenuItem::separator(),
                MenuItem::action("QA Kit 종료", Quit),
            ],
            disabled: false,
        },
        Menu {
            name: "파일".into(),
            items: vec![
                MenuItem::action("작업공간 열기…", OpenFolder),
                MenuItem::submenu(Menu {
                    name: "최근 작업공간".into(),
                    items: recent_items,
                    disabled: false,
                }),
                MenuItem::action("작업공간 목록", ShowLauncher),
                MenuItem::separator(),
                MenuItem::action("창 닫기", CloseWindow),
            ],
            disabled: false,
        },
        Menu {
            name: "편집".into(),
            items: vec![
                MenuItem::os_action("실행 취소", edit::Undo, OsAction::Undo),
                MenuItem::os_action("실행 복귀", edit::Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("오려두기", edit::Cut, OsAction::Cut),
                MenuItem::os_action("복사하기", edit::Copy, OsAction::Copy),
                MenuItem::os_action("붙여넣기", edit::Paste, OsAction::Paste),
                MenuItem::os_action("전체 선택", edit::SelectAll, OsAction::SelectAll),
            ],
            disabled: false,
        },
        Menu {
            name: "보기".into(),
            items: vec![
                MenuItem::action("크게", ZoomIn),
                MenuItem::action("작게", ZoomOut),
                MenuItem::action("실제 크기", ZoomReset),
                MenuItem::separator(),
                MenuItem::action("사이드바 접기 · 펼치기", ToggleSidebar),
                MenuItem::action("전체 화면", ToggleFullScreen),
            ],
            disabled: false,
        },
        Menu {
            name: "윈도우".into(),
            items: vec![
                MenuItem::action("최소화", Minimize),
                MenuItem::action("확대/축소", ZoomWindow),
            ],
            disabled: false,
        },
        Menu {
            name: "도움말".into(),
            items: vec![
                MenuItem::action("qakit 문서", OpenDocs),
                MenuItem::action("릴리스", OpenReleases),
            ],
            disabled: false,
        },
    ]);
}

// ─────────────────────────────── 창 ───────────────────────────────

fn centered(cx: &App, w: f32, h: f32) -> WindowBounds {
    WindowBounds::Windowed(Bounds::centered(None, size(px(w), px(h)), cx))
}

fn titled(title: &str) -> Option<TitlebarOptions> {
    Some(TitlebarOptions {
        title: Some(SharedString::from(title.to_string())),
        ..Default::default()
    })
}

/// 작업공간 창 열기 — 이미 열려 있으면 앞으로 (작업공간마다 창 하나, R14).
pub fn open_workspace(path: &Path, cx: &mut App) {
    let path = shell::normalize(path);
    if let Some(h) = model(cx).read(cx).windows.find(&path) {
        let _ = h.update(cx, |_, window, _| window.activate_window());
        // 열린 창에 `qakit ui` 요청이 와도 옵션은 처음 열 때 것을 써요.
        let _ = take_request(&path, REQUEST_MAX_AGE);
        return;
    }
    // `qakit ui --build release` 같은 전역 옵션은 요청 파일로 넘어와요 (R13).
    let overrides = take_request(&path, REQUEST_MAX_AGE)
        .map(|r| r.overrides())
        .unwrap_or_default();
    let title = shell::workspace_title(&path);
    let offset = model(cx).read(cx).windows.entries().len() as f32 * 24.0;
    let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
    let bounds = Bounds::new(
        point(bounds.origin.x + px(offset), bounds.origin.y + px(offset)),
        bounds.size,
    );
    let p = path.clone();
    let opened = cx.open_window(
        WindowOptions {
            titlebar: titled(&title),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(900.), px(600.))),
            kind: WindowKind::Normal,
            // 실시간 화면은 다른 앱을 보고 있어도 제 속도로 그려야 해서 비활성 창 제한을 꺼요 (D-23).
            inactive_frame_interval: None,
            app_id: Some(qakit_core::app_open::BUNDLE_ID.into()),
            ..Default::default()
        },
        move |window, cx| {
            let view = cx.new(|cx| WorkspaceView::new(p, overrides, window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        },
    );
    cx.spawn(async move |cx| match opened.await {
        Ok(handle) => cx.update(|cx| {
            let any: AnyWindowHandle = handle.into();
            model(cx).update(cx, |m, cx| {
                m.windows.insert(&path, any);
                cx.notify();
            });
            // 작업공간을 열면 런처는 닫아요 (Swift와 같아요).
            if let Some(l) = model(cx).read(cx).launcher {
                let _ = l.update(cx, |_, window, _| window.remove_window());
            }
        }),
        Err(e) => eprintln!("작업공간 창을 열지 못했어요: {e}"),
    })
    .detach();
}

pub fn focus_workspace(path: &Path, cx: &mut App) {
    if let Some(h) = model(cx).read(cx).windows.find(path) {
        let _ = h.update(cx, |_, window, _| window.activate_window());
        cx.activate(true);
    }
}

pub fn show_launcher(cx: &mut App) {
    if let Some(h) = model(cx).read(cx).launcher {
        if h.update(cx, |_, w, _| w.activate_window()).is_ok() {
            cx.activate(true);
            return;
        }
    }
    let opened = cx.open_window(
        WindowOptions {
            titlebar: titled("QA Kit"),
            window_bounds: Some(centered(cx, 520., 580.)),
            is_resizable: false,
            is_minimizable: true,
            kind: WindowKind::Normal,
            app_id: Some(qakit_core::app_open::BUNDLE_ID.into()),
            ..Default::default()
        },
        |window, cx| {
            let view = cx.new(LauncherView::new);
            cx.new(|cx| Root::new(view, window, cx))
        },
    );
    cx.spawn(async move |cx| {
        if let Ok(h) = opened.await {
            cx.update(|cx| {
                model(cx).update(cx, |m, _| m.launcher = Some(h.into()));
                cx.activate(true);
            });
        }
    })
    .detach();
}

pub fn show_settings(tab: SettingsTab, cx: &mut App) {
    model(cx).update(cx, |m, cx| {
        m.settings_tab = tab;
        cx.notify();
    });
    if let Some(h) = model(cx).read(cx).settings_window {
        if h.update(cx, |_, w, _| w.activate_window()).is_ok() {
            cx.activate(true);
            return;
        }
    }
    let opened = cx.open_window(
        WindowOptions {
            titlebar: titled("설정"),
            window_bounds: Some(centered(cx, 640., 660.)),
            window_min_size: Some(size(px(560.), px(480.))),
            kind: WindowKind::Normal,
            app_id: Some(qakit_core::app_open::BUNDLE_ID.into()),
            ..Default::default()
        },
        |window, cx| {
            let view = cx.new(SettingsView::new);
            cx.new(|cx| Root::new(view, window, cx))
        },
    );
    cx.spawn(async move |cx| {
        if let Ok(h) = opened.await {
            cx.update(|cx| {
                model(cx).update(cx, |m, _| m.settings_window = Some(h.into()));
                cx.activate(true);
            });
        }
    })
    .detach();
}

/// 창이 닫힌 뒤: 목록에서 빼고, 마지막 작업공간 창이었으면 런처를, 아무 창도 없으면 앱을 꺼요.
fn window_closed(cx: &mut App, id: gpui::WindowId) {
    let mut was_workspace = false;
    model(cx).update(cx, |m, cx| {
        workspace::forget(id);
        if let Some((_, h)) = m
            .windows
            .entries()
            .into_iter()
            .find(|(_, h)| h.window_id() == id)
        {
            m.windows.remove(&h);
            was_workspace = true;
        }
        if m.launcher.is_some_and(|h| h.window_id() == id) {
            m.launcher = None;
        }
        if m.settings_window.is_some_and(|h| h.window_id() == id) {
            m.settings_window = None;
        }
        cx.notify();
    });
    let m = model(cx).read(cx);
    let any_workspace = !m.windows.is_empty();
    let launcher = m.launcher.is_some();
    let settings = m.settings_window.is_some();
    let tray = m.settings.show_status_item;
    if was_workspace && !any_workspace && !launcher {
        show_launcher(cx);
    } else if !any_workspace && !launcher && !settings && !tray {
        // 메뉴 막대 아이콘이 없으면 다시 열 곳이 Dock뿐이라 꺼요.
        cx.quit();
    }
}

fn choose_folder(cx: &mut App) {
    let rx = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("열기".into()),
    });
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(paths))) = rx.await {
            if let Some(p) = paths.into_iter().next() {
                cx.update(|cx| {
                    if p.join("qakit.yml").exists() {
                        open_workspace(&p, cx)
                    } else {
                        alert(
                            "qakit.yml이 없는 폴더입니다",
                            &format!(
                                "{}\n\n터미널에서 qakit init <앱 프로젝트> --worktree로 작업공간을 만든 뒤 여세요.",
                                shell::tilde(&p)
                            ),
                            cx,
                        )
                    }
                });
            }
        }
    })
    .detach();
}

/// 열린 창 하나에 알림을 띄워요 (창이 없으면 런처를 먼저).
fn alert(title: &str, detail: &str, cx: &mut App) {
    let h = cx.active_window().or_else(|| cx.windows().first().copied());
    let Some(h) = h else {
        show_launcher(cx);
        return;
    };
    let (title, detail) = (title.to_string(), detail.to_string());
    let _ = h.update(cx, |_, window, cx| {
        drop(window.prompt(PromptLevel::Info, &title, Some(&detail), &["확인"], cx));
    });
}

fn about(cx: &mut App) {
    alert(
        "QA Kit",
        &format!(
            "qakit {}\n도구 폴더 {}",
            kit::version(),
            shell::tilde(kit::dir())
        ),
        cx,
    );
}

/// ⌘Q · 메뉴 막대 종료: 도는 작업이 있으면 먼저 묻기 (R24). Dock의 종료는 gpui가 막을 수 없어 바로 꺼요.
fn quit(cx: &mut App) {
    let m = model(cx).read(cx);
    let lines = m.busy_lines();
    if lines.is_empty() || !m.settings.confirm_when_busy {
        return cx.quit();
    }
    let h = cx.active_window().or_else(|| cx.windows().first().copied());
    let Some(h) = h else { return cx.quit() };
    let detail = format!("{}\n\n끄면 함께 멈춥니다.", lines.join("\n"));
    let answer = h.update(cx, |_, window, cx| {
        window.prompt(
            PromptLevel::Warning,
            "도는 작업이 있습니다. QA Kit을 끌까요?",
            Some(&detail),
            &["끄기", "취소"],
            cx,
        )
    });
    if let Ok(answer) = answer {
        cx.spawn(async move |cx| {
            if answer.await == Ok(0) {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    }
}

// ─────────────────────────────── 모양 ───────────────────────────────

pub fn set_theme(choice: ThemeChoice, cx: &mut App) {
    model(cx).update(cx, |m, cx| {
        m.settings.theme = choice;
        m.settings.save();
        cx.notify();
    });
    apply_look(cx);
}

/// 밝게 · 어둡게 · 시스템 (R14).
pub fn apply_look(cx: &mut App) {
    let mode = match model(cx).read(cx).settings.theme {
        ThemeChoice::Light => ThemeMode::Light,
        ThemeChoice::Dark => ThemeMode::Dark,
        ThemeChoice::System => cx.window_appearance().into(),
    };
    Theme::change(mode, None, cx);
    apply_zoom(cx);
}

pub fn set_zoom(zoom: f32, cx: &mut App) {
    model(cx).update(cx, |m, cx| {
        m.settings.zoom = zoom;
        m.settings.save();
        cx.notify();
    });
    apply_zoom(cx);
}

/// 화면 크기 50~200% (R22): 모든 창의 rem 크기를 바꿔요.
fn apply_zoom(cx: &mut App) {
    let zoom = model(cx).read(cx).settings.zoom;
    Theme::update(cx, |t| t.font_size = px(16.0 * zoom));
    cx.refresh_windows();
}

// ─────────────────────────────── 환경 점검 ───────────────────────────────

/// `qakit doctor --system --json`을 자식으로 돌려요. 켤 때 필수 도구가 없으면 환경 점검 탭을 열어요.
pub fn run_checks(startup: bool, cx: &mut App) {
    if model(cx).read(cx).checks.running {
        return;
    }
    if !kit::has_qakit() {
        model(cx).update(cx, |m, cx| {
            m.checks = Checks {
                running: false,
                rows: Vec::new(),
                error: Some(format!(
                    "도구 폴더에서 qakit을 찾지 못했습니다: {}",
                    kit::qakit().display()
                )),
            };
            cx.notify();
        });
        return;
    }
    model(cx).update(cx, |m, cx| {
        m.checks.running = true;
        cx.notify();
    });
    let task = cx
        .background_executor()
        .spawn(async { kit::capture(&["doctor", "--system", "--json"]) });
    cx.spawn(async move |cx| {
        let (out, err, code) = task.await;
        cx.update(|cx| {
            let rows = Checks::parse(&out);
            let problems = model(cx).update(cx, |m, cx| {
                m.checks = match rows {
                    Some(rows) => Checks {
                        running: false,
                        rows,
                        error: None,
                    },
                    None => Checks {
                        running: false,
                        rows: Vec::new(),
                        error: Some(format!(
                            "환경 점검 결과를 읽지 못했습니다 (종료 코드 {code})\n{}",
                            err.trim()
                        )),
                    },
                };
                cx.notify();
                m.checks.problems()
            });
            if startup && problems > 0 {
                show_settings(SettingsTab::Check, cx);
            }
        });
    })
    .detach();
}
