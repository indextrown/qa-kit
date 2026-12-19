//! 기기 화면 모양 (라이브 · AI 화면이 같이 써요): 폰 테두리 · 프레임 · 실행기 커서(`RobotCursor.tsx`) · 세로 도구 막대.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    div, img, prelude::*, px, AnyElement, App, Div, Hsla, ImageSource, ObjectFit, Pixels,
    RenderImage, SharedString,
};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::{h_flex, ActiveTheme, Icon, Selectable, Sizable};
use qakit_core::py::Json;

use super::lucide;

/// 세로 폰 화면 폭 · 가로(태블릿 · 가로 앱) 화면 폭.
pub const PORTRAIT_W: f32 = 330.;
pub const LANDSCAPE_W: f32 = 760.;

/// 화면 크기 (프레임 크기 → 화면 구조 크기 → 9:19.5) → (폭, 높이, 가로인가).
pub fn screen_size(frame: Option<(u32, u32)>, dump: Option<(i64, i64)>) -> (Pixels, Pixels, bool) {
    let (w, h) = match (frame, dump) {
        (Some((w, h)), _) if w > 0 && h > 0 => (w as f32, h as f32),
        (_, Some((w, h))) if w > 0 && h > 0 => (w as f32, h as f32),
        _ => (9., 19.5),
    };
    let landscape = w > h;
    let width = if landscape { LANDSCAPE_W } else { PORTRAIT_W };
    (px(width), px(width * h / w), landscape)
}

/// 창이 낮으면 폰이 창 안에 들어오게 줄여요 (너무 작아지지는 않게 360px까지).
pub fn fit_height(
    (w, h, landscape): (Pixels, Pixels, bool),
    max_h: Pixels,
) -> (Pixels, Pixels, bool) {
    let max_h = max_h.max(px(360.));
    if h <= max_h {
        return (w, h, landscape);
    }
    (w * (f32::from(max_h) / f32::from(h)), max_h, landscape)
}

/// 창에 맞춰 가장 크게: 화면 비율 그대로, 폭은 `max_w`(세로 폰은 440px까지), 높이는 `max_h`(360px 아래로는 안 줄임)까지.
/// 손으로 누를 때 작은 단추도 정확히 누르게 폰을 키워요.
pub fn fit_box(
    (w, h, landscape): (Pixels, Pixels, bool),
    max_h: Pixels,
    max_w: Pixels,
) -> (Pixels, Pixels, bool) {
    let ratio = f32::from(h) / f32::from(w).max(1.);
    let max_h = max_h.max(px(360.));
    let cap = if landscape { px(980.) } else { px(440.) };
    let mut width = max_w.min(cap).max(px(200.));
    if width * ratio > max_h {
        width = max_h / ratio;
    }
    (width, width * ratio, landscape)
}

/// 폰 테두리 안에 프레임과 겹쳐 그릴 것들.
pub fn phone(
    image: Option<Arc<RenderImage>>,
    (w, h, landscape): (Pixels, Pixels, bool),
    placeholder: &str,
    layers: Vec<AnyElement>,
) -> Div {
    let (outer, inner, pad) = if landscape {
        (px(30.), px(22.), px(9.))
    } else {
        (px(46.), px(36.), px(11.))
    };
    div()
        .flex_shrink_0()
        .p(pad)
        .rounded(outer)
        .bg(gpui::rgb(0x171717))
        .shadow_lg()
        .child(
            div()
                .relative()
                .w(w)
                .h(h)
                .rounded(inner)
                .overflow_hidden()
                .bg(gpui::black())
                .child(match image {
                    // gpui의 overflow_hidden은 네모로만 잘라서, 둥근 모서리는 그림에 따로 줘요.
                    Some(image) => img(ImageSource::from(image))
                        .w(w)
                        .h(h)
                        .rounded(inner)
                        .object_fit(ObjectFit::Fill)
                        .into_any_element(),
                    None => div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_4()
                        .text_sm()
                        .text_center()
                        .text_color(gpui::rgb(0xa3a3a3))
                        // 글을 폭이 있는 칸에 넣어야 줄을 바꿔요 (긴 오류 문구가 양끝에서 잘리지 않게).
                        .child(
                            div()
                                .w_full()
                                .child(SharedString::from(placeholder.to_string())),
                        )
                        .into_any_element(),
                })
                .children(layers),
        )
}

/// 요소 상자 하나 (기기 좌표 → 화면 px).
pub fn element_box(
    rect: (i64, i64, i64, i64),
    screen: (i64, i64),
    (w, h): (Pixels, Pixels),
    border: Hsla,
    fill: Option<Hsla>,
    dashed: bool,
    thick: bool,
) -> Div {
    let (sw, sh) = (screen.0.max(1) as f32, screen.1.max(1) as f32);
    div()
        .absolute()
        .left(w * (rect.0 as f32 / sw))
        .top(h * (rect.1 as f32 / sh))
        .w(w * (rect.2 as f32 / sw))
        .h(h * (rect.3 as f32 / sh))
        .rounded(px(3.))
        .border_color(border)
        .when(thick, |d| d.border_2())
        .when(!thick, |d| d.border_1())
        .when(dashed, |d| d.border_dashed())
        .when_some(fill, |d, f| d.bg(f))
}

pub fn sky() -> Hsla {
    gpui::rgb(0x38bdf8).into()
}
pub fn amber() -> Hsla {
    gpui::rgb(0xfbbf24).into()
}
pub fn rose() -> Hsla {
    gpui::rgb(0xf43f5e).into()
}

/// 세로 도구 막대 단추.
pub fn tool_btn(
    id: &'static str,
    icon: impl Into<Icon>,
    label: impl Into<SharedString>,
    active: bool,
    danger: bool,
) -> Button {
    let b = Button::new(id)
        .small()
        .icon(icon)
        .tooltip(label.into())
        .selected(active);
    if danger {
        b.danger()
    } else {
        b.ghost()
    }
}

pub fn tool_bar(children: Vec<AnyElement>, cx: &App) -> Div {
    gpui_component::v_flex()
        .flex_shrink_0()
        .gap_0p5()
        .p_1()
        .rounded_xl()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().background)
        .children(children)
}

pub fn tool_sep(cx: &App) -> AnyElement {
    div()
        .mx_1()
        .my_1()
        .h(px(1.))
        .bg(cx.theme().border)
        .into_any_element()
}

// ─────────────────────────────── 실행기 커서 ───────────────────────────────

/// 화면을 연 직후에도 이 초 안의 탭은 보여 줘요 (시나리오 실행을 누르고 넘어오는 사이).
const RECENT: f64 = 3.0;

#[derive(Clone, Debug, PartialEq)]
struct Mark {
    x: f32,
    y: f32,
    at: Instant,
}

#[derive(Clone, Debug)]
struct Move {
    from: (f32, f32),
    to: (f32, f32),
    kind: String,
    at: Instant,
    secs: f32,
}

/// 실행기가 누르는 자리(`.qakit/taps.jsonl`)로 움직이는 커서. 실행기는 누르기 직전(`tap` · `swipe-…`)과
/// 직후(`tap-done`)를 남겨요.
///
/// 탭은 tapflow(`dashboard/lib/touchMarks`)처럼 **기록이 오는 순간 그 자리에서 눌러요** — 미끄러져 가지 않아요.
/// 실제 터치는 직전 기록 약 0.07초 뒤에 닿아서(창 사진으로 봄), 미끄러진 뒤 누르면 화면보다 늦어 보여요
/// (tapflow도 누르기 전 커서를 먼저 보이면 기기 반응보다 300ms 늦었다고 뺐어요). `tap-done`은 화면 전환이
/// 끝난 뒤(실행기의 `waitAppIdle` 다음)에 와서 누름 표시에는 쓰지 않아요.
///
/// 누름 모양도 tapflow 값: 점이 0.11초(길게 누르기는 뗄 때까지, 3초까지) 있다가, 뗄 때 고리가 0.35초 동안
/// 커지며 사라져요. 오래 남는 점은 늦은 것처럼 보이고, 남아 있는 동안 창을 계속 다시 그려요.
#[derive(Default)]
pub struct Robot {
    pub offset: i64,
    started: bool,
    queue: Vec<(Json, Instant)>,
    robot: Option<Move>,
    ripples: Vec<Mark>,
    /// 누르고 있는 점 (`at` = 누른 때)
    dot: Option<Mark>,
    /// 점을 뗄 때. 길게 누르기는 `press-done`이 올 때까지 없어요.
    dot_up: Option<Instant>,
}

/// 탭 점이 있는 시간 (tapflow `TOUCH_MARK.tapMs`)
const TAP_HOLD: Duration = Duration::from_millis(110);
/// 뗄 때 고리 (tapflow `rippleMs`)
const RIPPLE: Duration = Duration::from_millis(350);
/// 길게 누르기 점이 가장 오래 있는 시간 (tapflow `maxGestureMs`)
const MAX_HOLD: Duration = Duration::from_secs(3);

/// 시각 (유닉스 초). f32로는 2^31 근처에서 128초 단위로 뭉개져서 따로 f64로 읽어요.
fn secs(t: &Json, k: &str) -> f64 {
    match t.get(k) {
        Some(Json::Int(s)) => s.parse().unwrap_or(0.),
        Some(Json::Float(f)) => *f,
        _ => 0.,
    }
}

fn num(t: &Json, k: &str) -> f32 {
    match t.get(k) {
        Some(Json::Int(s)) => s.parse().unwrap_or(0.),
        Some(Json::Float(f)) => *f as f32,
        _ => 0.,
    }
}

/// 탭 기록 → 화면 대비 자리 (0~1).
pub fn tap_at(t: &Json) -> (f32, f32) {
    let (sw, sh) = (num(t, "sw").max(1.), num(t, "sh").max(1.));
    (
        (num(t, "x") + num(t, "w") / 2.) / sw,
        (num(t, "y") + num(t, "h") / 2.) / sh,
    )
}

impl Robot {
    /// `taps_since` 결과를 받아요. 처음이면 최근 몇 초 것만. 새로 움직일 탭이 있으면 true.
    pub fn feed(&mut self, r: &Json) -> bool {
        if let Some(Json::Int(o)) = r.get("offset") {
            self.offset = o.parse().unwrap_or(self.offset);
        }
        let now_unix = qakit_core::base::unix_now();
        let taps: Vec<Json> = r
            .get("taps")
            .and_then(Json::as_list)
            .map(|l| l.to_vec())
            .unwrap_or_default();
        let fresh: Vec<Json> = if self.started {
            taps
        } else {
            taps.into_iter()
                .filter(|t| now_unix - secs(t, "t") < RECENT)
                .collect()
        };
        self.started = true;
        let skip = fresh.len().saturating_sub(6);
        let now = Instant::now();
        let any = !fresh.is_empty();
        for (i, t) in fresh.into_iter().skip(skip).enumerate() {
            self.queue
                .push((t, now + Duration::from_millis(120 * i as u64)));
        }
        any
    }

    /// 그 자리에서 눌러요. `hold`가 없으면(길게 누르기) `press-done`이 뗄 때까지.
    fn press(&mut self, p: (f32, f32), hold: Option<Duration>) {
        let now = Instant::now();
        self.release(now);
        self.dot = Some(Mark {
            x: p.0,
            y: p.1,
            at: now,
        });
        self.dot_up = hold.map(|h| now + h);
    }

    /// 점을 떼고 고리를 시작해요.
    fn release(&mut self, at: Instant) {
        if let Some(d) = self.dot.take() {
            self.ripples.push(Mark { at, ..d });
        }
        self.dot_up = None;
    }

    /// 커서를 그 자리에 바로 놓아요.
    fn jump(&mut self, p: (f32, f32), kind: &str) {
        self.robot = Some(Move {
            from: p,
            to: p,
            kind: kind.to_string(),
            at: Instant::now(),
            secs: 0.,
        });
    }

    fn here(&self) -> Option<(f32, f32)> {
        self.robot.as_ref().map(|m| m.pos())
    }

    /// 쓸기 · 끌기: 지금 자리에서 미끄러져 가요.
    fn go(&mut self, p: (f32, f32), kind: &str, secs: f32) {
        // 숨은 뒤(6초 넘게 쉼)에는 그 자리에 바로 나타나요. 지난 실행의 마지막 자리(예: 왼쪽 위 뒤로 단추)에서
        // 미끄러져 오면 엉뚱한 곳에서 튀어나오는 것처럼 보였어요.
        let from = self.here().unwrap_or(p);
        // 멀수록 조금 더 길게 (0.12 ~ 0.3초)
        let dist = ((p.0 - from.0).powi(2) + (p.1 - from.1).powi(2)).sqrt();
        let secs = secs.min(0.12 + dist * 0.4).clamp(0.08, 0.3);
        self.robot = Some(Move {
            from,
            to: p,
            kind: kind.to_string(),
            at: Instant::now(),
            secs,
        });
    }

    fn handle(&mut self, t: &Json) {
        let p = tap_at(t);
        let kind = t.get_str("kind").unwrap_or("tap");
        match kind {
            "tap" => {
                self.jump(p, kind);
                self.press(p, Some(TAP_HOLD));
            }
            "press" => {
                self.jump(p, kind);
                self.press(p, None);
            }
            // 직전 기록과 같은 자리면 이미 눌렀어요. 직전 기록 없이 온 것(놓친 것)만 여기서.
            "tap-done" | "press-done" => {
                let held = self.dot.is_some() && self.dot_up.is_none();
                if kind == "press-done" && held {
                    self.release(Instant::now());
                } else if self.here().is_none_or(|h| h != p) {
                    self.jump(p, "tap");
                    self.press(p, Some(TAP_HOLD));
                }
            }
            "drag-done" => self.go(p, "drag", 0.5),
            _ => self.go(p, kind, 0.3),
        }
    }

    /// 시간을 흘려요. 그릴 것이 있으면(움직이는 중) true.
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        let due: Vec<Json> = {
            let (ready, wait): (Vec<_>, Vec<_>) =
                self.queue.drain(..).partition(|(_, at)| *at <= now);
            self.queue = wait;
            ready.into_iter().map(|(t, _)| t).collect()
        };
        for t in &due {
            self.handle(t);
        }
        let held_too_long = self
            .dot
            .as_ref()
            .is_some_and(|d| now.duration_since(d.at) > MAX_HOLD);
        if self.dot_up.is_some_and(|up| now >= up) || held_too_long {
            let at = self.dot_up.unwrap_or(now).min(now);
            self.release(at);
        }
        self.ripples.retain(|m| now.duration_since(m.at) < RIPPLE);
        // 다음 탭까지 제자리에 있어요 (AI는 탭 사이에 몇 초 생각해요). 오래 쉬면 숨겨요.
        let had = self.robot.is_some();
        if self
            .robot
            .as_ref()
            .is_some_and(|m| now.duration_since(m.at) > Duration::from_secs(6))
        {
            self.robot = None;
        }
        let expired = had && self.robot.is_none();
        let moving = self
            .robot
            .as_ref()
            .is_some_and(|m| m.at.elapsed().as_secs_f32() < m.secs + 0.05);
        // 길게 누르는 점은 가만히 있어서 프레임이 필요 없어요 (떼는 때만 봐요 → 아래 dot_up).
        !due.is_empty() || moving || expired || !self.ripples.is_empty() || self.dot_up.is_some()
    }

    /// 화면 위에 겹쳐 그려요.
    pub fn render(&self, (w, h): (Pixels, Pixels), big: bool) -> AnyElement {
        let now = Instant::now();
        let at = |x: f32, y: f32| (w * x, h * y);
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .when_some(self.dot.as_ref(), |d, m| {
                let (x, y) = at(m.x, m.y);
                d.child(
                    div()
                        .absolute()
                        .left(x - px(6.))
                        .top(y - px(6.))
                        .size(px(12.))
                        .rounded_full()
                        .bg(rose())
                        .border_2()
                        .border_color(gpui::white().opacity(0.8)),
                )
            })
            .children(self.ripples.iter().map(|m| {
                // 점 크기에서 지름 52px만큼 커지며 사라져요 (tapflow rippleGrowPx 26)
                let t = (now.duration_since(m.at).as_secs_f32() / RIPPLE.as_secs_f32()).min(1.);
                let size = px(14.) + px(52.) * t;
                let (x, y) = at(m.x, m.y);
                div()
                    .absolute()
                    .left(x - size / 2.)
                    .top(y - size / 2.)
                    .size(size)
                    .rounded_full()
                    .border_2()
                    .border_color(rose().opacity(1. - t))
                    .bg(rose().opacity(0.25 * (1. - t)))
            }))
            .when_some(self.robot.as_ref(), |d, m| {
                let (px_, py_) = m.pos();
                let (x, y) = at(px_, py_);
                let size = if big { px(28.) } else { px(24.) };
                let tag = match m.kind.as_str() {
                    "press" => Some("길게 누르기".to_string()),
                    "drag" => Some("끌기".to_string()),
                    k if k.starts_with("swipe") => Some(format!(
                        "쓸기 {}",
                        match k {
                            "swipe-up" => "↑",
                            "swipe-down" => "↓",
                            "swipe-left" => "←",
                            "swipe-right" => "→",
                            _ => "",
                        }
                    )),
                    _ => None,
                };
                // 끝(왼쪽 위 3,2 / 24)이 누르는 자리에 오게. 흰 테두리 + 진한 몸통이라 밝은 앱 · 어두운 앱 둘 다 보여요.
                d.child(
                    div()
                        .absolute()
                        .left(x - size * (3. / 24.))
                        .top(y - size * (2. / 24.))
                        .size(size)
                        .child(
                            div().absolute().top_0().left_0().child(
                                lucide("qakit-cursor-edge")
                                    .size(size)
                                    .text_color(gpui::white()),
                            ),
                        )
                        .child(
                            div().absolute().top_0().left_0().child(
                                lucide("qakit-cursor")
                                    .size(size)
                                    .text_color(gpui::rgb(0x111111)),
                            ),
                        )
                        .when_some(tag, |d, t| {
                            d.child(
                                h_flex()
                                    .absolute()
                                    .left(size * 0.75)
                                    .top(size * 0.7)
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(gpui::rgb(0x171717).opacity(0.8))
                                    .text_color(gpui::white())
                                    .text_size(px(10.))
                                    .whitespace_nowrap()
                                    .child(t),
                            )
                        }),
                )
            })
            .into_any_element()
    }
}

trait Hex {
    fn opacity(self, o: f32) -> Hsla;
}
impl Hex for gpui::Rgba {
    fn opacity(self, o: f32) -> Hsla {
        Hsla::from(self).opacity(o)
    }
}

impl Move {
    fn pos(&self) -> (f32, f32) {
        let t = (self.at.elapsed().as_secs_f32() / self.secs.max(0.01)).min(1.);
        let e = 1. - (1. - t) * (1. - t); // ease-out
        (
            self.from.0 + (self.to.0 - self.from.0) * e,
            self.from.1 + (self.to.1 - self.from.1) * e,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tap(kind: &str, t: f64) -> Json {
        Json::loads(&format!(
            r#"{{"t": {t}, "kind": "{kind}", "x": 100, "y": 200, "w": 50, "h": 20, "sw": 400, "sh": 800}}"#
        ))
        .unwrap()
    }

    #[test]
    fn robot_appears_in_place_after_hiding() {
        let mut r = Robot::default();
        r.go((0.1, 0.1), "tap", 0.3);
        // 6초 넘게 쉬어 숨음
        r.robot.as_mut().unwrap().at = Instant::now() - Duration::from_secs(7);
        r.tick();
        assert!(r.robot.is_none());
        r.go((0.5, 0.8), "tap", 0.3);
        assert_eq!(r.robot.as_ref().unwrap().from, (0.5, 0.8));
        // 보이는 동안에는 지금 자리에서 미끄러져 가요
        r.go((0.2, 0.2), "tap", 0.3);
        assert_ne!(r.robot.as_ref().unwrap().from, (0.2, 0.2));
    }

    #[test]
    fn live_robot_cursor_marks() {
        assert_eq!(tap_at(&tap("tap", 0.)), (0.3125, 0.2625));
        let now = qakit_core::base::unix_now();
        let mut r = Robot::default();
        // 처음엔 최근 3초 것만
        r.feed(&Json::from_pairs([
            ("offset", Json::int(10)),
            (
                "taps",
                Json::List(vec![tap("tap", now - 60.), tap("tap-done", now)]),
            ),
        ]));
        assert_eq!(r.offset, 10);
        assert_eq!(r.queue.len(), 1);
        assert!(r.tick());
        // 직전 기록 없이 온 tap-done도 그 자리에서 눌러요
        assert!(r.robot.is_some() && r.dot.is_some() && r.ripples.is_empty());
        // 직전 기록(tap): 오는 순간 그 자리에서 눌러요 (미끄러지지 않음) — tapflow처럼
        let mut r = Robot {
            started: true,
            ..Default::default()
        };
        r.queue.push((tap("tap", now), Instant::now()));
        assert!(r.tick());
        assert!(r.dot.is_some() && r.here() == Some(tap_at(&tap("tap", now))));
        // 0.11초 뒤 떼고 고리
        r.dot_up = Some(Instant::now());
        r.tick();
        assert!(r.dot.is_none() && r.ripples.len() == 1);
        // 화면 전환 뒤에 오는 tap-done은 한 번 더 누르지 않아요
        r.queue.push((tap("tap-done", now), Instant::now()));
        r.tick();
        assert!(r.dot.is_none() && r.ripples.len() == 1);
        // 길게 누르기: press-done까지 점이 남아요
        r.queue.push((tap("press", now), Instant::now()));
        r.tick();
        assert!(r.dot.is_some() && r.dot_up.is_none());
        r.queue.push((tap("press-done", now), Instant::now()));
        r.tick();
        assert!(r.dot.is_none() && r.ripples.len() == 2);
        // 그다음부터는 모두
        r.feed(&Json::from_pairs([
            ("offset", Json::int(20)),
            ("taps", Json::List(vec![tap("swipe-up", now - 60.)])),
        ]));
        assert_eq!(r.queue.len(), 1);
    }

    #[test]
    fn live_fit_box_grows_and_fits() {
        let base = screen_size(Some((1206, 2622)), None);
        // 넓고 높은 창: 세로 폰은 440px까지 커져요
        let (w, h, _) = fit_box(base, px(2000.), px(900.));
        assert_eq!(w, px(440.));
        assert!((f32::from(h) - 440. * 2622. / 1206.).abs() < 0.5);
        // 낮은 창: 높이에 맞춰 줄어요
        let (_, h, _) = fit_box(base, px(600.), px(900.));
        assert!((f32::from(h) - 600.).abs() < 0.5);
        // 좁은 창: 폭에 맞춰요
        let (w, _, _) = fit_box(base, px(2000.), px(300.));
        assert_eq!(w, px(300.));
    }

    #[test]
    fn live_screen_size_orientation() {
        let (w, h, land) = screen_size(Some((390, 844)), None);
        assert!(
            !land && w == px(PORTRAIT_W) && (f32::from(h) - PORTRAIT_W * 844. / 390.).abs() < 0.01
        );
        let (_, _, land) = screen_size(None, Some((1280, 800)));
        assert!(land);
        let (w, _, _) = screen_size(None, None);
        assert_eq!(w, px(PORTRAIT_W));
    }
}
