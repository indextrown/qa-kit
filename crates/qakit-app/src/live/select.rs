//! 화면 구조 요소 → 시나리오 단계 대상 (웹 `Live.tsx`의 `selectorFor` · `swipeStep` · `hit`).

use qakit_core::ui_data::{DumpElement, ParsedDump};

/// 덤프 종류 → 시나리오 대상 type.
fn type_name(t: &str) -> &'static str {
    match t {
        "Button" => "button",
        "StaticText" | "Text" => "text",
        "Image" => "image",
        "Cell" => "cell",
        "TextField" => "textfield",
        "SecureTextField" => "securetextfield",
        "Switch" => "switch",
        "Other" => "other",
        "CollectionView" => "collectionview",
        "ScrollView" => "scrollview",
        "Table" => "table",
        _ => "any",
    }
}

/// 누르기 좋은 종류 (겹치면 이것부터 골라요).
const PREFER: [&str; 7] = [
    "Button",
    "Cell",
    "TextField",
    "SecureTextField",
    "Switch",
    "Link",
    "SegmentedControl",
];
const SCROLLERS: [&str; 4] = ["ScrollView", "CollectionView", "Table", "WebView"];
/// 입력칸 종류 (글자 입력 칸을 보여 줘요).
pub const INPUTS: [&str; 4] = ["TextField", "SecureTextField", "SearchField", "TextView"];

/// 자동 ID(`_Tt…` Swift 내부 이름)는 ID로 치지 않아요.
pub fn has_id(e: &DumpElement) -> bool {
    e.id.as_deref().is_some_and(|i| !i.starts_with("_Tt"))
}

pub use qakit_core::yaml::yq;

fn label_raw(e: &DumpElement) -> &str {
    e.label_raw.as_deref().unwrap_or("")
}

/// 같은 줄(세로 가운데가 겹침)의 왼쪽에 있는 글자 — 안드로이드 `row:` 대상 (`rowLabel`).
/// 그 글자가 화면에 하나뿐일 때만이에요.
pub fn row_label(i: usize, all: &[DumpElement]) -> Option<String> {
    let e = &all[i];
    let cy = e.y as f64 + e.h as f64 / 2.0;
    let mut cands: Vec<&DumpElement> = all
        .iter()
        .enumerate()
        .filter(|(j, x)| {
            *j != i
                && x.typ == "StaticText"
                && x.label.is_some()
                && x.x + x.w <= e.x + 1
                && (x.y as f64 + x.h as f64 / 2.0 - cy).abs() <= x.h.max(e.h) as f64 / 2.0
        })
        .map(|(_, x)| x)
        .collect();
    cands.sort_by_key(|x| std::cmp::Reverse(x.x + x.w));
    let label = cands.first()?.label.clone()?;
    (all.iter()
        .filter(|x| x.label.as_deref() == Some(&label))
        .count()
        == 1)
        .then_some(label)
}

/// 고른 요소 → 시나리오 대상: ID 우선, 없으면 종류 + 라벨 (`selectorFor`).
pub fn selector_for(i: usize, all: &[DumpElement], android: bool) -> String {
    let e = &all[i];
    if has_id(e) {
        let id = e.id.as_deref().unwrap();
        let dup: Vec<usize> = (0..all.len())
            .filter(|&j| all[j].id.as_deref() == Some(id))
            .collect();
        if dup.len() <= 1 {
            return yq(id);
        }
        let row = if android { row_label(i, all) } else { None };
        return match row {
            Some(r) => format!("{{ id: {}, row: {} }}", yq(id), yq(&r)),
            None => format!(
                "{{ id: {}, index: {} }}",
                yq(id),
                dup.iter().position(|&j| j == i).unwrap_or(0)
            ),
        };
    }
    let typ = type_name(&e.typ);
    let raw = label_raw(e);
    if raw.contains('\n') {
        return format!(
            "{{ type: {typ}, contains: {} }}",
            yq(raw.split('\n').next().unwrap_or(""))
        );
    }
    let dup: Vec<usize> = (0..all.len())
        .filter(|&j| label_raw(&all[j]) == raw && all[j].typ == e.typ)
        .collect();
    let index = if dup.len() > 1 {
        format!(", index: {}", dup.iter().position(|&j| j == i).unwrap_or(0))
    } else {
        String::new()
    };
    format!("{{ type: {typ}, label: {}{index} }}", yq(raw))
}

fn has_key(sel: &str, key: &str) -> bool {
    sel.match_indices(key).any(|(at, _)| {
        at == 0
            || !sel[..at]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

/// 단계 대상이 무엇에 기대는가 → (이름, 깨지기 쉬운가). 순서 번호는 화면이 조금만 바뀌어도 다른 요소를 골라요.
pub fn selector_basis(sel: &str) -> (&'static str, bool) {
    if !sel.starts_with('{') {
        return ("ID", false);
    }
    let idx = has_key(sel, "index: ");
    if sel.starts_with("{ id: ") {
        return if has_key(sel, "row: ") {
            ("ID + 줄 글자", false)
        } else {
            ("ID + 순서", idx)
        };
    }
    if has_key(sel, "contains: ") {
        return ("포함 글자", false);
    }
    (if idx { "라벨 + 순서" } else { "라벨" }, idx)
}

/// 기기 좌표(점) 아래의 요소 모두, 작은 것부터 12개까지 — 앱이 실제로 받은 요소(AutoID 보고)와 맞출 후보.
pub fn under(dump: &ParsedDump, x: f64, y: f64) -> Vec<usize> {
    let mut inside: Vec<usize> = (0..dump.elements.len())
        .filter(|&i| {
            let e = &dump.elements[i];
            x >= e.x as f64 && x <= (e.x + e.w) as f64 && y >= e.y as f64 && y <= (e.y + e.h) as f64
        })
        .collect();
    inside.sort_by_key(|&i| dump.elements[i].w * dump.elements[i].h);
    inside.truncate(12);
    inside
}

/// 기기 좌표(점) 아래의 요소: 누르기 좋은 종류를 먼저, 그중 가장 작은 것 (`hit`).
pub fn hit(dump: &ParsedDump, x: f64, y: f64) -> Option<usize> {
    let inside: Vec<usize> = (0..dump.elements.len())
        .filter(|&i| {
            let e = &dump.elements[i];
            x >= e.x as f64 && x <= (e.x + e.w) as f64 && y >= e.y as f64 && y <= (e.y + e.h) as f64
        })
        .collect();
    let preferred: Vec<usize> = inside
        .iter()
        .copied()
        .filter(|&i| PREFER.contains(&dump.elements[i].typ.as_str()))
        .collect();
    let pick = if preferred.is_empty() {
        inside
    } else {
        preferred
    };
    pick.into_iter().min_by(|&a, &b| {
        let (ea, eb) = (&dump.elements[a], &dump.elements[b]);
        (ea.w * ea.h)
            .cmp(&(eb.w * eb.h))
            .then(eb.depth.cmp(&ea.depth))
    })
}

/// 끌기 → `swipe:` 단계 (`swipeStep`). 시작점을 품은 가장 작은 스크롤 영역, 없으면 가장 큰 요소 위에서.
/// 좌표는 화면 대비(0~1)예요. dir은 손가락이 움직인 방향이에요.
pub fn swipe_step(
    dump: &ParsedDump,
    android: bool,
    x: f64,
    y: f64,
    dx: f64,
    dy: f64,
) -> Option<String> {
    let (sw, sh) = dump.screen?;
    let (sw, sh) = (sw as f64, sh as f64);
    let (px, py) = (x * sw, y * sh);
    let inside: Vec<usize> = (0..dump.elements.len())
        .filter(|&i| {
            let e = &dump.elements[i];
            px >= e.x as f64
                && px <= (e.x + e.w) as f64
                && py >= e.y as f64
                && py <= (e.y + e.h) as f64
                && ((e.w * e.h) as f64) < sw * sh * 0.98
        })
        .collect();
    let area = |i: &usize| dump.elements[*i].w * dump.elements[*i].h;
    let scroll = inside
        .iter()
        .filter(|&&i| SCROLLERS.contains(&dump.elements[i].typ.as_str()))
        .min_by_key(|i| area(i))
        .copied();
    let target = scroll.or_else(|| inside.iter().max_by_key(|i| area(i)).copied())?;
    let dir = if (dx * sw).abs() > (dy * sh).abs() {
        if dx > 0.0 {
            "right"
        } else {
            "left"
        }
    } else if dy > 0.0 {
        "down"
    } else {
        "up"
    };
    Some(format!(
        "swipe: {{ on: {}, dir: {dir} }}",
        selector_for(target, &dump.elements, android)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(
        typ: &str,
        id: Option<&str>,
        label: Option<&str>,
        r: (i64, i64, i64, i64),
    ) -> DumpElement {
        DumpElement {
            typ: typ.into(),
            id: id.map(String::from),
            label: label.map(|l| l.replace('\n', " ")),
            label_raw: label.map(String::from),
            value: None,
            x: r.0,
            y: r.1,
            w: r.2,
            h: r.3,
            depth: 0,
            enabled: true,
            selected: false,
        }
    }

    #[test]
    fn under_lists_everything_below_smallest_first() {
        let dump = ParsedDump {
            screen: Some((400, 800)),
            elements: vec![
                el("Other", Some("Popup"), None, (20, 180, 340, 90)),
                el("Button", Some("buy"), Some("구매"), (40, 200, 300, 50)),
                el("Button", Some("close"), Some("닫기"), (20, 180, 340, 90)),
                el("Button", Some("far"), None, (0, 600, 10, 10)),
            ],
        };
        let u = under(&dump, 190.0, 225.0);
        assert_eq!(u[0], 1);
        assert_eq!(u.len(), 3);
        assert!(!u.contains(&3));
        // 짐작(`hit`)은 가장 작은 "구매" — 앱이 실제로 받은 것(닫기)은 후보에 있어 core가 고를 수 있어요
        assert_eq!(hit(&dump, 190.0, 225.0), Some(1));
    }

    #[test]
    fn live_yq_quotes_only_when_needed() {
        assert_eq!(yq("home_search_button"), "home_search_button");
        assert_eq!(yq("설정"), "설정");
        assert_eq!(yq("a: b"), "\"a: b\"");
        assert_eq!(yq("-dash"), "\"-dash\"");
        assert_eq!(yq("trail "), "\"trail \"");
        assert_eq!(yq("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(yq(""), "\"\"");
    }

    #[test]
    fn live_selector_prefers_id_then_label() {
        let all = vec![
            el(
                "Button",
                Some("LoginView.loginButton"),
                Some("로그인"),
                (0, 0, 10, 10),
            ),
            el("Cell", Some("row"), None, (0, 10, 10, 10)),
            el("Cell", Some("row"), None, (0, 20, 10, 10)),
            el("StaticText", None, Some("안녕"), (0, 30, 10, 10)),
            el("StaticText", None, Some("안녕"), (0, 40, 10, 10)),
            el("StaticText", None, Some("첫 줄\n둘째 줄"), (0, 50, 10, 10)),
            el("Button", Some("_TtC5Hello"), Some("확인"), (0, 60, 10, 10)),
        ];
        assert_eq!(selector_for(0, &all, false), "LoginView.loginButton");
        assert_eq!(selector_for(2, &all, false), "{ id: row, index: 1 }");
        assert_eq!(
            selector_for(4, &all, false),
            "{ type: text, label: 안녕, index: 1 }"
        );
        assert_eq!(
            selector_for(5, &all, false),
            "{ type: text, contains: 첫 줄 }"
        );
        assert_eq!(
            selector_for(6, &all, false),
            "{ type: button, label: 확인 }"
        );
        assert_eq!(selector_basis("LoginView.loginButton"), ("ID", false));
        assert_eq!(selector_basis("{ id: row, index: 1 }"), ("ID + 순서", true));
        assert_eq!(
            selector_basis("{ type: text, label: 안녕, index: 1 }"),
            ("라벨 + 순서", true)
        );
        assert_eq!(
            selector_basis("{ type: text, contains: 첫 줄 }"),
            ("포함 글자", false)
        );
    }

    /// 안드로이드: ID가 여럿이면 같은 줄 왼쪽 글자로 (`row:`).
    #[test]
    fn live_selector_android_row() {
        let all = vec![
            el("StaticText", None, Some("거리 측정"), (10, 100, 120, 40)),
            el("Switch", Some("toggle"), None, (300, 105, 60, 30)),
            el("StaticText", None, Some("소리"), (10, 200, 120, 40)),
            el("Switch", Some("toggle"), None, (300, 205, 60, 30)),
        ];
        assert_eq!(
            selector_for(1, &all, true),
            "{ id: toggle, row: 거리 측정 }"
        );
        assert_eq!(selector_for(3, &all, false), "{ id: toggle, index: 1 }");
        assert_eq!(
            selector_basis("{ id: toggle, row: 거리 측정 }"),
            ("ID + 줄 글자", false)
        );
    }

    #[test]
    fn live_hit_prefers_buttons_and_small() {
        let dump = ParsedDump {
            screen: Some((400, 800)),
            elements: vec![
                el("Other", Some("card"), None, (0, 0, 400, 400)),
                el("StaticText", None, Some("글"), (10, 10, 50, 20)),
                el("Button", Some("big"), None, (0, 0, 200, 200)),
                el("ScrollView", Some("list"), None, (0, 400, 400, 400)),
                el("Cell", Some("cell"), None, (0, 400, 400, 80)),
            ],
        };
        assert_eq!(hit(&dump, 20.0, 15.0), Some(2), "글자보다 단추");
        assert_eq!(hit(&dump, 300.0, 300.0), Some(0));
        assert_eq!(hit(&dump, 500.0, 15.0), None);
        // 목록 위에서 위로 끌기 → 목록 위 swipe up
        assert_eq!(
            swipe_step(&dump, false, 0.5, 0.9, 0.0, -0.3).as_deref(),
            Some("swipe: { on: list, dir: up }")
        );
        assert_eq!(
            swipe_step(&dump, false, 0.5, 0.25, 0.3, 0.01).as_deref(),
            Some("swipe: { on: card, dir: right }")
        );
    }
}
