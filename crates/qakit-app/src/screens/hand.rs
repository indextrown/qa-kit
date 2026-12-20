//! 사람 손 조작: 손짓 판정과 화면 위 터치 표시 (손으로 기록).
//!
//! tapflow 대시보드(`IOSViewer.tsx` · `lib/touchMarks/*`, MIT)를 따라 했어요.
//! - 판정: 누른 자리에서 화면 대비 0.02 넘게 움직이면 끌기, 아니면 0.5초 넘게 눌렀을 때 길게 누르기, 그 밖엔 탭.
//! - 표시는 기기 응답을 기다리지 않고 바로 그려요: 커서 원(15.5px) → 누르면 80ms 동안 13.5px로 작아짐 →
//!   떼면 고리가 350ms 동안 26px 넓어지며 사라짐. 끌기는 흐린 시작점 · 선 · 움직이는 점. 뗀 뒤 200ms 그대로 있다가 한 번에 사라져요
//!   (서서히 흐리게 했더니 느려 보였다는 tapflow 기록).
//! - 사람이 누른 것은 흰색(검은 그림자로 밝은 화면에서도 보임), 실행기 · AI는 [`super::device::Robot`]의 화살표예요.

use std::time::{Duration, Instant};

use gpui::{canvas, div, point, prelude::*, px, AnyElement, PathBuilder, Pixels};

/// 손짓 종류.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    Tap,
    Press,
    Swipe,
}

/// 끌기로 보는 거리 (화면 대비, 세로는 화면 비율로 맞춰요).
pub const DRAG_THRESHOLD: f64 = 0.02;
/// 길게 누르기로 보는 시간.
pub const PRESS_SECS: f64 = 0.5;
/// 끄는 동안 이동을 보내는 간격 (60fps).
pub const MOVE_EVERY: Duration = Duration::from_millis(16);

/// 누른 자리에서 얼마나 움직였는지 (가로 폭 기준 — 세로는 화면 비율 `ratio` = 높이/폭을 곱해요).
pub fn moved(start: (f32, f32), at: (f32, f32), ratio: f64) -> f64 {
    let dx = (at.0 - start.0) as f64;
    let dy = (at.1 - start.1) as f64 * ratio;
    (dx * dx + dy * dy).sqrt()
}

/// 손짓 판정. `dragged`는 누르는 동안 한 번이라도 기준을 넘었는지예요 (넘었다가 돌아와도 끌기).
pub fn classify(dragged: bool, held: f64) -> Gesture {
    if dragged {
        Gesture::Swipe
    } else if held >= PRESS_SECS {
        Gesture::Press
    } else {
        Gesture::Tap
    }
}

/// 지금 누르고 있는 손가락.
#[derive(Clone, Debug)]
pub struct Finger {
    pub start: (f32, f32),
    pub at: (f32, f32),
    pub t0: Instant,
    pub dragged: bool,
    pub last_sent: Instant,
    /// 끈 길 (표시용, 화면 대비)
    pub path: Vec<(f32, f32)>,
    /// 누른 자리 요소 (그때 화면 구조의 번호)와 그 구조가 지금 화면이었는지
    pub hit: Option<usize>,
    pub fresh: bool,
}

impl Finger {
    pub fn new(at: (f32, f32), hit: Option<usize>, fresh: bool) -> Finger {
        let now = Instant::now();
        Finger {
            start: at,
            at,
            t0: now,
            dragged: false,
            last_sent: now,
            path: vec![at],
            hit,
            fresh,
        }
    }

    /// 움직임. 이동을 보낼 차례면 `true` (끌기로 판정된 뒤 16ms마다).
    pub fn moved_to(&mut self, at: (f32, f32), ratio: f64) -> bool {
        self.at = at;
        if !self.dragged && moved(self.start, at, ratio) > DRAG_THRESHOLD {
            self.dragged = true;
        }
        if !self.dragged {
            return false;
        }
        if self
            .path
            .last()
            .is_none_or(|p| moved(*p, at, ratio) > 0.004)
        {
            self.path.push(at);
        }
        if self.last_sent.elapsed() >= MOVE_EVERY {
            self.last_sent = Instant::now();
            return true;
        }
        false
    }

    pub fn held(&self) -> f64 {
        self.t0.elapsed().as_secs_f64()
    }

    pub fn gesture(&self) -> Gesture {
        classify(self.dragged, self.held())
    }
}

/// 뗀 뒤 잠깐 남는 자국.
#[derive(Clone, Debug)]
struct Lift {
    at: (f32, f32),
    path: Vec<(f32, f32)>,
    t: Instant,
}

const RING_MS: f32 = 350.;
const HOLD_MS: u64 = 200;

/// 사람 손 터치 표시.
#[derive(Default)]
pub struct HandMarks {
    /// 마우스가 화면 위에 있는 자리 (누르지 않을 때 커서 원)
    pub hover: Option<(f32, f32)>,
    lifts: Vec<Lift>,
}

impl HandMarks {
    pub fn lift(&mut self, f: &Finger) {
        self.lifts.push(Lift {
            at: f.at,
            path: if f.dragged {
                f.path.clone()
            } else {
                Vec::new()
            },
            t: Instant::now(),
        });
    }

    /// 시간을 흘려요. 그릴 것이 움직이는 중이면 `true`.
    pub fn tick(&mut self) -> bool {
        let keep = Duration::from_millis(RING_MS as u64).max(Duration::from_millis(HOLD_MS));
        let before = self.lifts.len();
        self.lifts.retain(|l| l.t.elapsed() < keep);
        !self.lifts.is_empty() || before != self.lifts.len()
    }

    /// 화면 위에 겹쳐 그려요. `finger`는 지금 누르고 있는 손가락이에요.
    pub fn render(&self, (w, h): (Pixels, Pixels), finger: Option<&Finger>) -> AnyElement {
        let at = |p: (f32, f32)| (w * p.0, h * p.1);
        let white = gpui::white();
        let shadow = gpui::black().opacity(0.2);
        let circle = |p: (f32, f32), r: Pixels, fill: f32| {
            let (x, y) = at(p);
            div()
                .absolute()
                .left(x - r)
                .top(y - r)
                .size(r * 2.)
                .rounded_full()
                .border_1()
                .border_color(white.opacity(0.95))
                .bg(gpui::black().opacity(fill))
                .shadow(vec![gpui::BoxShadow {
                    color: shadow,
                    offset: point(px(0.), px(0.)),
                    blur_radius: px(3.),
                    spread_radius: px(1.),
                    inset: false,
                }])
        };
        let mut layer = div().absolute().top_0().left_0().size_full();
        // 끈 길 (누르는 중 + 뗀 뒤 잠깐)
        let mut paths: Vec<Vec<(f32, f32)>> = self
            .lifts
            .iter()
            .filter(|l| l.t.elapsed() < Duration::from_millis(HOLD_MS) && l.path.len() > 1)
            .map(|l| l.path.clone())
            .collect();
        if let Some(f) = finger.filter(|f| f.dragged && f.path.len() > 1) {
            let mut p = f.path.clone();
            p.push(f.at);
            paths.push(p);
        }
        if !paths.is_empty() {
            layer = layer.child(
                canvas(
                    move |_, _, _| paths,
                    move |bounds, paths, window, _| {
                        for path in paths {
                            for (width, color) in [
                                (px(4.), gpui::black().opacity(0.25)),
                                (px(2.), white.opacity(0.9)),
                            ] {
                                let mut b = PathBuilder::stroke(width);
                                for (i, p) in path.iter().enumerate() {
                                    let q = bounds.origin + point(w * p.0, h * p.1);
                                    if i == 0 {
                                        b.move_to(q);
                                    } else {
                                        b.line_to(q);
                                    }
                                }
                                if let Ok(built) = b.build() {
                                    window.paint_path(built, color);
                                }
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            );
        }
        // 뗀 자리 고리 (350ms 동안 넓어지며 사라짐)
        for l in &self.lifts {
            let t = (l.t.elapsed().as_secs_f32() * 1000. / RING_MS).min(1.);
            if t >= 1. {
                continue;
            }
            let r = px(15.5 + 26. * t);
            let (x, y) = at(l.at);
            layer = layer.child(
                div()
                    .absolute()
                    .left(x - r)
                    .top(y - r)
                    .size(r * 2.)
                    .rounded_full()
                    .border_2()
                    .border_color(white.opacity(0.9 * (1. - t))),
            );
        }
        match finger {
            Some(f) => {
                // 누르는 중: 80ms 동안 15.5 → 13.5px, 길게 누르기로 넘어가면 진해져요.
                let t = (f.t0.elapsed().as_secs_f32() / 0.08).min(1.);
                let r = px(15.5 - 2. * t);
                if f.dragged {
                    layer = layer.child(circle(f.start, px(5.), 0.25));
                }
                let fill = if !f.dragged && f.held() >= PRESS_SECS {
                    0.45
                } else {
                    0.3
                };
                layer = layer.child(circle(f.at, r, fill));
            }
            None => {
                if let Some(p) = self.hover {
                    layer = layer.child(circle(p, px(15.5), 0.08));
                }
            }
        }
        layer.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hand_gesture_classify() {
        // 폰 세로 비율(높이/폭 ≈ 2.17): 세로 0.01 움직임은 0.0217로 끌기
        assert!(moved((0.5, 0.5), (0.5, 0.51), 2.17) > DRAG_THRESHOLD);
        assert!(moved((0.5, 0.5), (0.51, 0.5), 2.17) < DRAG_THRESHOLD);
        assert_eq!(classify(false, 0.1), Gesture::Tap);
        assert_eq!(classify(false, 0.6), Gesture::Press);
        assert_eq!(classify(true, 0.1), Gesture::Swipe);
        assert_eq!(classify(true, 2.0), Gesture::Swipe);
    }

    #[test]
    fn hand_finger_latches_drag_and_throttles() {
        let mut f = Finger::new((0.5, 0.5), None, false);
        // 기준 안에서는 보내지 않아요
        assert!(!f.moved_to((0.505, 0.5), 2.0));
        assert!(!f.dragged);
        // 넘으면 끌기 — 16ms 안이면 아직 안 보내요
        f.last_sent = Instant::now();
        assert!(!f.moved_to((0.6, 0.5), 2.0));
        assert!(f.dragged);
        // 돌아와도 끌기는 그대로
        f.last_sent = Instant::now() - MOVE_EVERY;
        assert!(f.moved_to((0.5, 0.5), 2.0));
        assert_eq!(f.gesture(), Gesture::Swipe);
        assert!(f.path.len() >= 2);
    }

    #[test]
    fn hand_marks_expire() {
        let mut m = HandMarks::default();
        let f = Finger::new((0.2, 0.3), None, true);
        m.lift(&f);
        assert!(m.tick());
        m.lifts[0].t = Instant::now() - Duration::from_secs(1);
        m.tick();
        assert!(m.lifts.is_empty());
        assert!(!m.tick());
    }
}
