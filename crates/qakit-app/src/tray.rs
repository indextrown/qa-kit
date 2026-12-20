//! 메뉴 막대 아이콘 (R21, D-12, Swift `StatusBar`): 열린 작업공간과 지금 도는 것(시나리오 · AI · 녹화).
//!
//! gpui 본체에는 트레이 API가 없어서 `tray-icon`을 써요(1단계에서 함께 도는 것을 확인했어요).
//! 아이콘과 메뉴는 메인 스레드에서만 만들고 바꿔요.

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::Duration;

use gpui::App;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{TrayIcon, TrayIconBuilder};

use crate::state::{model, SettingsTab};
use crate::{shell, OpenFolder, Quit, ShowLauncher};

#[derive(Clone)]
enum Item {
    Focus(PathBuf),
    Update,
    OpenFolder,
    Launcher,
    Settings,
    Quit,
}

thread_local! {
    static TRAY: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
    static ITEMS: RefCell<Vec<(MenuId, Item)>> = const { RefCell::new(Vec::new()) };
}

/// 설정(보이기) · 열린 작업공간 · 도는 것에 맞춰 아이콘과 메뉴를 다시 만들어요.
pub fn sync(cx: &mut App) {
    let m = model(cx).read(cx);
    if !m.settings.show_status_item {
        TRAY.with(|t| t.borrow_mut().take());
        return;
    }
    let busy = !m.busy.is_empty();
    let mut items: Vec<(MenuId, Item)> = Vec::new();
    let menu = Menu::new();
    let disabled = |text: &str| MenuItem::new(text, false, None);
    let mut add = |menu: &Menu, text: &str, item: Item| {
        let mi = MenuItem::new(text, true, None);
        items.push((mi.id().clone(), item));
        let _ = menu.append(&mi);
    };
    let open = m.windows.entries();
    if open.is_empty() {
        let _ = menu.append(&disabled("열린 작업공간 없음"));
    } else {
        let _ = menu.append(&disabled("열린 작업공간"));
        for (path, _) in open {
            let b = m.busy.get(&path).cloned();
            let mark = if b.is_some() { "● " } else { "○ " };
            add(
                &menu,
                &format!("{mark}{}", shell::tilde(&path)),
                Item::Focus(path.clone()),
            );
            if let Some(b) = b {
                let _ = menu.append(&disabled(&format!("    {b}")));
            }
        }
    }
    let _ = menu.append(&PredefinedMenuItem::separator());
    if m.updater.has_update() {
        if let Some(v) = m.updater.latest.as_ref().map(|r| r.version.clone()) {
            add(&menu, &format!("새 버전 {v} 업데이트…"), Item::Update);
        }
    }
    add(&menu, "작업공간 열기…", Item::OpenFolder);
    add(&menu, "작업공간 목록", Item::Launcher);
    add(&menu, "설정…", Item::Settings);
    let _ = menu.append(&PredefinedMenuItem::separator());
    add(&menu, "QA Kit 종료", Item::Quit);
    let title = if busy { "QA 실행 중" } else { "QA" };

    TRAY.with(|t| {
        let mut t = t.borrow_mut();
        match t.as_ref() {
            Some(tray) => {
                tray.set_menu(Some(Box::new(menu)));
                tray.set_title(Some(title));
            }
            None => {
                match TrayIconBuilder::new()
                    .with_menu(Box::new(menu))
                    .with_title(title)
                    .with_tooltip("QA Kit")
                    .build()
                {
                    Ok(tray) => *t = Some(tray),
                    Err(e) => eprintln!("메뉴 막대 아이콘을 띄우지 못했어요: {e}"),
                }
            }
        }
    });
    ITEMS.with(|i| *i.borrow_mut() = items);
}

/// 메뉴 막대 메뉴를 고른 것을 받아요 (앱이 끝날 때까지).
pub fn start(cx: &mut App) {
    cx.observe(&model(cx), |_, cx| sync(cx)).detach();
    sync(cx);
    cx.spawn(async move |cx| loop {
        cx.background_executor()
            .timer(Duration::from_millis(150))
            .await;
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            let item = ITEMS.with(|i| {
                i.borrow()
                    .iter()
                    .find(|(id, _)| *id == event.id)
                    .map(|(_, item)| item.clone())
            });
            if let Some(item) = item {
                cx.update(|cx| handle(item, cx));
            }
        }
    })
    .detach();
}

fn handle(item: Item, cx: &mut App) {
    match item {
        Item::Focus(path) => crate::focus_workspace(&path, cx),
        Item::Update => crate::show_settings(SettingsTab::General, cx),
        Item::OpenFolder => cx.dispatch_action(&OpenFolder),
        Item::Launcher => cx.dispatch_action(&ShowLauncher),
        Item::Settings => crate::show_settings(SettingsTab::General, cx),
        Item::Quit => cx.dispatch_action(&Quit),
    }
}
