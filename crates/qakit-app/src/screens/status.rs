//! 화면 전체의 상태 다섯 가지 — 색 · 말 · 표시를 여기서만 정해요 (Tern · Orca 참고).
//!
//! | 상태 | 색 | 표시 | 언제 |
//! |---|---|---|---|
//! | 실행 중 | 파랑 | 도는 원 | 실행기 · AI · 녹화 · 화면 읽기처럼 기계가 일하는 동안 |
//! | 사람 필요 | 노랑 | 느낌표 원 | 사람이 보거나 고쳐야 다음으로 감 (실행 환경·설정 문제 · 불안정 · 저장 안 됨 · 로그인) |
//! | 통과 | 초록 | 체크 원 | 실행 · 단계 · 재생이 통과 (잘 됨: 기기 켜짐 · 실시간 · 문제 없음도 초록) |
//! | 실패 | 빨강 | X 원 | 앱 판정 실패 · 오류 · 찾은 문제 |
//! | 쉼 | 회색 | 빈 원 | 도는 것이 없음 · 멈춤 · 끝남 · 기록 없음 |
//!
//! - 빨강은 실패 · 잘못됨에만, 초록은 통과 · 잘 됨에만 써요. 녹화 · 모드(대화 · 시나리오로 · 맡기기) 같은
//!   상태가 아닌 표시는 이 색을 쓰지 않아요 (녹화도 기계가 하는 일이라 파랑). 멈추기 같은 위험 버튼 모양은 따로예요.
//! - 실패는 점이 아니라 X로 그려 다른 점과 헷갈리지 않게 해요 (Orca).
//! - 글은 `상태 말 · 자세히` 꼴이에요 (예: `실행 중 · 12초`, `실패 3`). 버튼은 상태 말을 쓰지 않아요 (`멈추기`).

use std::time::Duration;

use gpui::{
    div, prelude::*, svg, AnyElement, App, Div, FontWeight, Hsla, SharedString,
    TimedTransformation, Transformation,
};
use gpui_component::{h_flex, ActiveTheme, Icon, IconName, IconNamed, Sizable};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    NeedsYou,
    Passed,
    Failed,
    Idle,
}

impl State {
    /// 상태 말.
    pub fn word(self) -> &'static str {
        match self {
            State::Running => "실행 중",
            State::NeedsYou => "사람 필요",
            State::Passed => "통과",
            State::Failed => "실패",
            State::Idle => "쉼",
        }
    }

    /// 실행 결과 (`Passed` · `Failed` · `unknown` …).
    pub fn of_result(result: &str) -> State {
        match result {
            "Passed" => State::Passed,
            "Failed" => State::Failed,
            _ => State::Idle,
        }
    }

    /// `qakit run` 종료 코드: 0 통과 · 1 앱 판정 실패 · 2 실행 환경·설정 문제(사람이 고침) · 멈춤은 쉼.
    pub fn of_exit(code: i64) -> State {
        match code {
            0 => State::Passed,
            2 => State::NeedsYou,
            -2 | -15 | 130 => State::Idle,
            _ => State::Failed,
        }
    }

    /// 도는 작업: 도는 중이면 실행 중, 끝났으면 종료 코드로.
    pub fn of_job(running: bool, code: Option<i64>) -> State {
        if running {
            State::Running
        } else {
            State::of_exit(code.unwrap_or(-1))
        }
    }

    pub fn color(self, cx: &App) -> Hsla {
        let t = cx.theme();
        match self {
            State::Running => t.blue,
            State::NeedsYou => t.warning,
            State::Passed => t.success,
            State::Failed => t.danger,
            State::Idle => t.muted_foreground,
        }
    }
}

/// 상태 표시 (도는 원 · 느낌표 원 · 체크 원 · X 원 · 빈 원).
pub fn mark(s: State, cx: &App) -> AnyElement {
    let c = s.color(cx);
    let icon = match s {
        State::Running => return spinning(c),
        State::NeedsYou => Icon::new(IconName::CircleAlert),
        State::Passed => Icon::new(IconName::CircleCheck),
        State::Failed => Icon::new(IconName::CircleX),
        State::Idle => super::lucide("circle"),
    };
    icon.xsmall().text_color(c).into_any_element()
}

/// 도는 원. 컴포넌트 Spinner는 도는 동안 매 프레임(120Hz) 창 전체를 다시 배치 · 그려서, 실행 중에
/// 사이드바 · 알약에 하나만 있어도 CPU를 30% 넘게 쓰고 실행기 커서 · 실시간 화면이 버벅였어요.
/// 이건 한 번 그린 아이콘을 GPU가 돌려요 (창은 다시 그리지 않고, 초당 30장까지만).
fn spinning(c: Hsla) -> AnyElement {
    svg()
        .path(IconName::LoaderCircle.path())
        .size_3()
        .flex_shrink_0()
        .text_color(c)
        .with_timed_transformation(
            TimedTransformation::rotation(Duration::from_millis(900), Transformation::default())
                .with_max_fps(30.),
        )
        .into_any_element()
}

/// 켜져 있는 동안의 작은 점 (기록 중 · 녹화 중처럼 도는 표시가 어수선할 때).
pub fn dot(s: State, cx: &App) -> Div {
    div()
        .size_2()
        .flex_shrink_0()
        .rounded_full()
        .bg(s.color(cx))
}

/// 표시 + 글, 배경 없이 줄 안에서.
pub fn line(s: State, label: impl Into<SharedString>, cx: &App) -> Div {
    h_flex()
        .gap_1p5()
        .min_w_0()
        .text_xs()
        .text_color(s.color(cx))
        .child(mark(s, cx))
        .child(label.into())
}

/// 상태 알약: 표시 + 글 (비우면 상태 말).
pub fn pill(s: State, label: impl Into<SharedString>, cx: &App) -> Div {
    let c = s.color(cx);
    let label: SharedString = label.into();
    let label = if label.is_empty() {
        SharedString::from(s.word())
    } else {
        label
    };
    h_flex()
        .flex_shrink_0()
        .gap_1()
        .px_2()
        .py_0p5()
        .rounded_full()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(c)
        .bg(c.opacity(0.1))
        .child(mark(s, cx))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::State::*;
    use super::*;

    #[test]
    fn words_are_the_five() {
        let words: Vec<_> = [Running, NeedsYou, Passed, Failed, Idle]
            .iter()
            .map(|s| s.word())
            .collect();
        assert_eq!(words, ["실행 중", "사람 필요", "통과", "실패", "쉼"]);
    }

    #[test]
    fn exit_codes_map_to_states() {
        assert_eq!(State::of_exit(0), Passed);
        assert_eq!(State::of_exit(1), Failed);
        // 실행 환경·설정 문제는 앱 실패가 아니라 사람이 고칠 일
        assert_eq!(State::of_exit(2), NeedsYou);
        for c in [-2, -15, 130] {
            assert_eq!(State::of_exit(c), Idle, "{c}");
        }
        assert_eq!(State::of_exit(-1), Failed);
        assert_eq!(State::of_job(true, Some(1)), Running);
        assert_eq!(State::of_job(false, None), Failed);
        assert_eq!(State::of_result("Passed"), Passed);
        assert_eq!(State::of_result("Failed"), Failed);
        assert_eq!(State::of_result("unknown"), Idle);
    }
}
