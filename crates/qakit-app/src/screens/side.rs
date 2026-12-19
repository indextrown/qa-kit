//! 사이드바 시나리오 묶음 · 두 줄 행 (Tern · Orca 참고).
//!
//! - 묶음은 시나리오 화면과 같아요: 이름의 첫 `-` 앞 (`login-01` → `login`). `first-`(처음부터) 묶음은 맨 위.
//! - 묶음 머리: 접기 표시 · 이름 · 개수 · 오른쪽에 `실행 1` `실패 2` `환경 문제 1` (0인 것은 빼요, 시나리오 화면과 같은 말).
//! - 행 두 줄: 1줄은 상태 표시 + 이름 + 오른쪽 지난 시간(`3분`), 2줄은 작은 회색 글 `통과 · 12초 · 불안정`
//!   (Tern은 모노지만 한글은 고정폭 글꼴에서 벌어져 보여서 보통 글꼴).
//!   실패 · 환경 문제 · 실행 중일 때만 2줄을 상태 색으로 칠해요 (Orca: 손볼 것만 칠하기).
//! - 손볼 것(실행 중 · 실패 · 환경 문제)이 있는 묶음은 처음에 펼치고, 모두 괜찮으면 접어 둬요.
//! - 행을 누르면 마지막 실행 결과(없으면 편집기)로 가요.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{div, prelude::*, px, AnyElement, App, ElementId, FontWeight, SharedString, Window};
use gpui_component::sidebar::SidebarItem;
use gpui_component::{h_flex, v_flex, ActiveTheme, Collapsible, Icon, IconName, Sizable};
use qakit_core::py::Json;

use super::model::{self, ScenarioRow};
use super::status::{self, State};

#[derive(Clone, Debug, PartialEq)]
pub struct SideRow {
    pub name: String,
    pub state: State,
    /// 2줄: `통과 · 12초 · 불안정`
    pub meta: String,
    /// 1줄 오른쪽: 마지막 실행에서 지난 시간 (`방금` · `3분` · `2시간` · `4일`)
    pub age: String,
    /// 마지막 실행 결과 폴더 (누르면 여기로)
    pub dir: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SideGroup {
    pub name: String,
    pub rows: Vec<SideRow>,
}

impl SideGroup {
    fn count(&self, s: State) -> usize {
        self.rows.iter().filter(|r| r.state == s).count()
    }

    /// 손볼 것이 있으면 처음에 펼쳐요.
    pub fn open_by_default(&self) -> bool {
        self.rows
            .iter()
            .any(|r| matches!(r.state, State::Running | State::Failed | State::NeedsYou))
    }

    /// 머리 오른쪽 개수 (0인 것은 빼요).
    pub fn counts(&self) -> Vec<(State, String)> {
        [
            (State::Running, "실행"),
            (State::Failed, "실패"),
            (State::NeedsYou, "환경 문제"),
        ]
        .into_iter()
        .filter_map(|(s, w)| {
            let n = self.count(s);
            (n > 0).then(|| (s, format!("{w} {n}")))
        })
        .collect()
    }

    pub fn label(&self) -> String {
        if self.name == "first" {
            "first · 처음부터".into()
        } else {
            self.name.clone()
        }
    }
}

/// 행 상태: 실행 중 > 환경 문제(사람 필요) > 마지막 결과 > 기록 없음(쉼).
pub fn row_state(r: &ScenarioRow, running: bool) -> State {
    if running {
        return State::Running;
    }
    match &r.last {
        None => State::Idle,
        Some(_) if r.last_env() => State::NeedsYou,
        Some(l) => State::of_result(&l.result),
    }
}

/// 2줄 글.
pub fn row_meta(r: &ScenarioRow, state: State) -> String {
    let mut parts: Vec<String> = Vec::new();
    match (state, &r.last) {
        (State::Running, _) => parts.push(state.word().into()),
        (_, None) => parts.push("기록 없음".into()),
        (State::NeedsYou, _) => parts.push("환경 문제".into()),
        (State::Idle, Some(_)) => parts.push("알 수 없음".into()),
        (s, Some(l)) => {
            parts.push(s.word().into());
            let secs = super::ai::ai_secs(l.seconds);
            if !secs.is_empty() {
                parts.push(secs);
            }
        }
    }
    if r.flaky {
        parts.push("불안정".into());
    }
    parts.join(" · ")
}

/// `YYYY-MM-DDTHH:MM:SS` → 지역 시각 그대로 센 초 (두 시각의 차만 써요).
fn naive_secs(iso: &str) -> Option<i64> {
    let n = |a: usize, b: usize| iso.get(a..b)?.parse::<i64>().ok();
    let (y, mo, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (h, mi) = (n(11, 13)?, n(14, 16)?);
    let s = n(17, 19).unwrap_or(0);
    // 그레고리력 날짜 → 날 수 (1970-01-01 = 0)
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * ((mo + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + h * 3600 + mi * 60 + s)
}

/// 마지막 실행에서 지난 시간 (`방금` · `3분` · `2시간` · `4일`).
pub fn age(at: &str, now: &str) -> String {
    let (Some(a), Some(n)) = (naive_secs(at), naive_secs(now)) else {
        return String::new();
    };
    match (n - a).max(0) {
        d if d < 60 => "방금".into(),
        d if d < 3600 => format!("{}분", d / 60),
        d if d < 86400 => format!("{}시간", d / 3600),
        d => format!("{}일", d / 86400),
    }
}

/// 도는 실행의 시나리오 이름 (`jobs.busy()`의 `runArgs`: `run` 뒤 `-`로 시작하지 않는 것).
/// 옵션 값이 섞여도 시나리오 이름과 견줄 때만 써서 괜찮아요.
pub fn running_names(busy: &Json) -> Vec<String> {
    if !busy.get("run").is_some_and(Json::truthy) {
        return Vec::new();
    }
    match busy.get("runArgs") {
        Some(Json::List(items)) => items
            .iter()
            .skip(1)
            .filter_map(Json::as_str)
            .filter(|a| !a.starts_with('-'))
            .map(String::from)
            .collect(),
        _ => Vec::new(),
    }
}

/// 시나리오 목록 → 사이드바 묶음.
pub fn side_groups(rows: &[ScenarioRow], running: &[String], now: &str) -> Vec<SideGroup> {
    let all: Vec<&ScenarioRow> = rows.iter().collect();
    let mut out: Vec<SideGroup> = model::groups(&all)
        .into_iter()
        .map(|(name, items)| SideGroup {
            name,
            rows: items
                .into_iter()
                .map(|r| {
                    let state = row_state(r, running.contains(&r.name));
                    SideRow {
                        name: r.name.clone(),
                        state,
                        meta: row_meta(r, state),
                        age: if state == State::Running {
                            String::new()
                        } else {
                            r.last.as_ref().map(|l| age(&l.at, now)).unwrap_or_default()
                        },
                        dir: r.last.as_ref().and_then(|l| l.dir.clone()),
                    }
                })
                .collect(),
        })
        .collect();
    // 처음부터(first-) 묶음을 맨 위로 (나머지 순서는 그대로)
    out.sort_by_key(|g| g.name != "first");
    out
}

// ─────────────────────────────── 그리기 ───────────────────────────────

/// 묶음 이름 · 지금 펼쳐져 있나
type OnToggle = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;
type OnOpen = Rc<dyn Fn(&SideRow, &mut Window, &mut App)>;
/// 목록 전체를 지금 펼쳐 두었나
type OnList = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// 사이드바에 넣는 시나리오 묶음 칸 (메뉴 묶음과 같은 목록에 들어가요).
#[derive(Clone)]
pub struct SideTree {
    pub groups: Vec<SideGroup>,
    /// 사람이 펼치거나 접은 묶음 (없으면 `open_by_default`)
    pub open: HashMap<String, bool>,
    pub on_toggle: OnToggle,
    pub on_open: OnOpen,
    /// 목록 전체 펼침 (접으면 "시나리오 N개" 줄만, 누르면 펼쳐요)
    list_open: bool,
    on_list: Option<OnList>,
    collapsed: bool,
}

impl SideTree {
    pub fn new(
        groups: Vec<SideGroup>,
        open: HashMap<String, bool>,
        on_toggle: impl Fn(&str, bool, &mut Window, &mut App) + 'static,
        on_open: impl Fn(&SideRow, &mut Window, &mut App) + 'static,
    ) -> Self {
        SideTree {
            groups,
            open,
            on_toggle: Rc::new(on_toggle),
            on_open: Rc::new(on_open),
            list_open: true,
            on_list: None,
            collapsed: false,
        }
    }

    /// 목록 전체를 접고 펼 수 있게 해요. 시나리오가 쌓이면 사이드바가 끝없이 길어져서 기본은 접어 둬요.
    pub fn list(
        mut self,
        open: bool,
        on_list: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.list_open = open;
        self.on_list = Some(Rc::new(on_list));
        self
    }

    /// 접혀 있을 때 "시나리오 N개" 옆에 보일 것: 모든 묶음의 실행 · 실패 · 환경 문제 수
    fn totals(&self) -> Vec<(State, String)> {
        [
            (State::Running, "실행"),
            (State::Failed, "실패"),
            (State::NeedsYou, "환경 문제"),
        ]
        .into_iter()
        .filter_map(|(s, w)| {
            let n: usize = self.groups.iter().map(|g| g.count(s)).sum();
            (n > 0).then(|| (s, format!("{w} {n}")))
        })
        .collect()
    }

    fn is_open(&self, g: &SideGroup) -> bool {
        self.open
            .get(&g.name)
            .copied()
            .unwrap_or_else(|| g.open_by_default())
    }

    fn render_row(&self, gi: usize, ri: usize, r: &SideRow, cx: &App) -> AnyElement {
        let t = cx.theme();
        let muted = t.muted_foreground;
        let loud = matches!(r.state, State::Running | State::Failed | State::NeedsYou);
        let on_open = self.on_open.clone();
        let row = r.clone();
        v_flex()
            .id(ElementId::NamedInteger(
                "side-row".into(),
                (gi * 10_000 + ri) as u64,
            ))
            .px_2()
            .py_1()
            .gap_0p5()
            .rounded_md()
            .cursor_pointer()
            .hover(|s| s.bg(t.sidebar_accent))
            .child(
                h_flex()
                    .gap_1p5()
                    .min_w_0()
                    .child(status::mark(r.state, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(SharedString::from(r.name.clone())),
                    )
                    .when(!r.age.is_empty(), |h| {
                        h.child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(muted)
                                .child(SharedString::from(r.age.clone())),
                        )
                    }),
            )
            .child(
                div()
                    .pl(px(18.))
                    .truncate()
                    .text_size(px(11.))
                    .text_color(if loud { r.state.color(cx) } else { muted })
                    .child(SharedString::from(r.meta.clone())),
            )
            .on_click(move |_, window, cx| on_open(&row, window, cx))
            .into_any_element()
    }
}

impl Collapsible for SideTree {
    fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }

    fn is_collapsed(&self) -> bool {
        self.collapsed
    }
}

impl SidebarItem for SideTree {
    fn render(
        self,
        id: impl Into<ElementId>,
        _window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        // 아이콘만 남긴 사이드바에서는 숨겨요.
        if self.collapsed {
            return div().id(id.into()).into_any_element();
        }
        let t = cx.theme().clone();
        let total: usize = self.groups.iter().map(|g| g.rows.len()).sum();
        let open_all = self.list_open || self.on_list.is_none();
        let on_list = self.on_list.clone();
        let mut col = v_flex().id(id.into()).gap_0p5().child(
            h_flex()
                .id("side-list")
                .h_8()
                .px_2()
                .gap_1()
                .rounded_md()
                .text_xs()
                .text_color(t.sidebar_foreground.opacity(0.7))
                .when(on_list.is_some(), |h| {
                    h.cursor_pointer().hover(|s| s.bg(t.sidebar_accent)).child(
                        Icon::new(if open_all {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .xsmall()
                        .text_color(t.muted_foreground),
                    )
                })
                .child(format!("시나리오 {total}개"))
                .when(!open_all, |h| {
                    h.child(div().flex_1())
                        .children(self.totals().into_iter().map(|(s, label)| {
                            div()
                                .flex_shrink_0()
                                .text_color(s.color(cx))
                                .child(SharedString::from(label))
                        }))
                })
                .when_some(on_list, |h, f| {
                    h.on_click(move |_, window, cx| f(open_all, window, cx))
                }),
        );
        if !open_all {
            return col.into_any_element();
        }
        for (gi, g) in self.groups.iter().enumerate() {
            let open = self.is_open(g);
            let toggle = self.on_toggle.clone();
            let name = g.name.clone();
            let counts = g.counts();
            col = col.child(
                h_flex()
                    .id(ElementId::NamedInteger("side-group".into(), gi as u64))
                    .h_7()
                    .px_2()
                    .gap_1()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(|s| s.bg(t.sidebar_accent))
                    .text_xs()
                    .child(
                        Icon::new(if open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .xsmall()
                        .text_color(t.muted_foreground),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(SharedString::from(g.label())),
                    )
                    .child(
                        div()
                            .text_color(t.muted_foreground)
                            .child(format!("{}", g.rows.len())),
                    )
                    .child(div().flex_1())
                    .children(counts.into_iter().map(|(s, label)| {
                        div()
                            .flex_shrink_0()
                            .text_color(s.color(cx))
                            .child(SharedString::from(label))
                    }))
                    .on_click(move |_, window, cx| toggle(&name, open, window, cx)),
            );
            if open {
                for (ri, r) in g.rows.iter().enumerate() {
                    col = col.child(self.render_row(gi, ri, r, cx));
                }
            }
        }
        col.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::parse_scenarios;

    fn rows() -> Vec<ScenarioRow> {
        let v = Json::loads(
            r#"[
            {"name":"login-01","title":"","description":"","tags":[],"recent":["pass","pass"],
             "last":{"result":"Passed","at":"2026-12-18T10:00:00","seconds":12.4,"dir":"r/1"},"flaky":false},
            {"name":"login-02","title":"","description":"","tags":[],"recent":["pass","fail"],
             "last":{"result":"Failed","at":"2026-12-18T09:57:00","seconds":75},"flaky":true},
            {"name":"first-login","title":"","description":"","tags":[],"recent":["env"],
             "last":{"result":"Failed","at":"2026-12-17T10:00:00"},"flaky":false},
            {"name":"home-01","title":"","description":"","tags":[],"recent":[],"last":null,"flaky":false}
        ]"#,
        )
        .unwrap();
        parse_scenarios(v.as_list().unwrap())
    }

    #[test]
    fn groups_rows_states_and_first_on_top() {
        let now = "2026-12-18T10:00:30";
        let g = side_groups(&rows(), &["home-01".into()], now);
        let names: Vec<_> = g.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["first", "login", "home"]);
        assert_eq!(g[0].label(), "first · 처음부터");

        let login = &g[1];
        assert_eq!(login.rows[0].state, State::Passed);
        assert_eq!(login.rows[0].meta, "통과 · 12초");
        assert_eq!(login.rows[0].age, "방금");
        assert_eq!(login.rows[0].dir.as_deref(), Some("r/1"));
        assert_eq!(login.rows[1].state, State::Failed);
        assert_eq!(login.rows[1].meta, "실패 · 1분 15초 · 불안정");
        assert_eq!(login.rows[1].age, "3분");
        assert_eq!(login.counts(), [(State::Failed, "실패 1".to_string())]);
        assert!(login.open_by_default());

        // 환경 문제는 실패가 아니라 사람 필요
        assert_eq!(g[0].rows[0].state, State::NeedsYou);
        assert_eq!(g[0].rows[0].meta, "환경 문제");
        assert_eq!(g[0].rows[0].age, "1일");
        assert_eq!(
            g[0].counts(),
            [(State::NeedsYou, "환경 문제 1".to_string())]
        );

        // 도는 시나리오는 기록이 없어도 실행 중, 지난 시간은 비워요
        assert_eq!(g[2].rows[0].state, State::Running);
        assert_eq!(g[2].rows[0].meta, "실행 중");
        assert_eq!(g[2].rows[0].age, "");
        assert_eq!(g[2].counts(), [(State::Running, "실행 1".to_string())]);
    }

    #[test]
    fn quiet_groups_start_folded_and_no_record_is_idle() {
        let g = side_groups(&rows(), &[], "2026-12-18T10:00:30");
        let home = g.iter().find(|g| g.name == "home").unwrap();
        assert_eq!(home.rows[0].state, State::Idle);
        assert_eq!(home.rows[0].meta, "기록 없음");
        assert!(!home.open_by_default());
        assert!(home.counts().is_empty());
    }

    #[test]
    fn age_crosses_month_and_year() {
        assert_eq!(age("2026-12-31T23:59:00", "2027-01-01T00:01:00"), "2분");
        assert_eq!(age("2026-02-28T12:00:00", "2026-03-01T12:00:00"), "1일");
        assert_eq!(
            age("2026-12-18T08:00:00.123", "2026-12-18T10:30:00"),
            "2시간"
        );
        assert_eq!(age("", "2026-12-18T10:30:00"), "");
    }

    #[test]
    fn running_names_from_busy() {
        let busy = Json::loads(
            r#"{"run":true,"runArgs":["run","login-01","home-01","--serve","--reuse-app"]}"#,
        )
        .unwrap();
        assert_eq!(running_names(&busy), ["login-01", "home-01"]);
        let idle = Json::loads(r#"{"run":false,"runArgs":null}"#).unwrap();
        assert!(running_names(&idle).is_empty());
    }
}
