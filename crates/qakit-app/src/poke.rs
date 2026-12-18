//! 개발 빌드 전용 눈 확인 도구: `QAKIT_APP_POKE=<파일>`이면 그 파일에 적힌 줄을 0.1초마다 읽어
//! 창 안에서 마우스 · 키 이벤트를 일으켜요 (읽은 줄은 지워요).
//!
//! 바깥에서 보내는 이벤트(`CGEventPostToPid`)는 gpui 창에 누르기가 닿지 않고, 진짜 마우스는 사용자 커서를
//! 움직여요. 이 길은 창이 뒤에 있어도 되고 사용자 입력에 끼어들지 않아요.
//!
//! 줄 모양 (좌표는 창 내용 기준 점, 제목 줄 아래가 0):
//! - `win <제목 앞부분>`: 이후 줄을 보낼 창 (없으면 첫 창)
//! - `move <x> <y>` · `click <x> <y>` · `down <x> <y>` · `up <x> <y>`
//! - `key <키>`: gpui 키 표기 (`cmd-s` · `enter` · `backspace` · `escape` …)

use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    px, AnyWindowHandle, App, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PlatformInput, Point,
};

/// `QAKIT_APP_POKE`가 있으면 파일을 지켜봐요.
pub fn start(cx: &mut App) {
    let Ok(path) = std::env::var("QAKIT_APP_POKE") else {
        return;
    };
    let path = PathBuf::from(path);
    cx.spawn(async move |cx| {
        let mut target = String::new();
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            if text.trim().is_empty() {
                continue;
            }
            let _ = std::fs::write(&path, "");
            for line in text.lines() {
                let line = line.trim();
                if let Some(t) = line.strip_prefix("win ") {
                    target = t.to_string();
                    continue;
                }
                for event in parse(line) {
                    cx.update(|cx| {
                        if let Some(w) = pick(&target, cx) {
                            let _ = w.update(cx, |_, window, cx| window.dispatch_event(event, cx));
                        }
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(30))
                        .await;
                }
            }
        }
    })
    .detach();
}

fn pick(title: &str, cx: &mut App) -> Option<AnyWindowHandle> {
    let all = cx.windows();
    if title.is_empty() {
        return all.first().copied();
    }
    all.into_iter().find(|w| {
        w.update(cx, |_, window, _| window.window_title().starts_with(title))
            .unwrap_or(false)
    })
}

/// 한 줄 → 일으킬 이벤트들.
fn parse(line: &str) -> Vec<PlatformInput> {
    let mut it = line.split_whitespace();
    let cmd = it.next().unwrap_or("");
    let num = |s: Option<&str>| s.and_then(|v| v.parse::<f32>().ok());
    if cmd == "key" {
        let Some(k) = it.next() else { return vec![] };
        let Ok(keystroke) = Keystroke::parse(Box::leak(k.to_string().into_boxed_str())) else {
            return vec![];
        };
        return vec![PlatformInput::KeyDown(gpui::KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        })];
    }
    let (Some(x), Some(y)) = (num(it.next()), num(it.next())) else {
        return vec![];
    };
    let position = Point::new(px(x), px(y));
    let modifiers = Modifiers::default();
    let mv = |pressed_button| {
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button,
            modifiers,
        })
    };
    let down = PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count: 1,
        first_mouse: false,
    });
    let up = PlatformInput::MouseUp(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count: 1,
    });
    match cmd {
        "move" => vec![mv(None)],
        "click" => vec![mv(None), down, up],
        "down" => vec![mv(None), down],
        "up" => vec![mv(Some(MouseButton::Left)), up],
        _ => vec![],
    }
}
