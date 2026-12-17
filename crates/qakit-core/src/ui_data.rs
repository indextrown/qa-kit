//! QA Kit 앱(`qakit ui`)이 쓰는 데이터 (`lib/qakit/80_ui_data.py`). 3단계에는 안드로이드 덤프 요약이 쓰는
//! 덤프 파서만 있어요(D-28). 나머지는 앱과 함께 7단계에서 옮겨요.

use std::sync::OnceLock;

use regex::Regex;

use crate::py;

/// 덤프 한 줄의 요소 (`ui_parse_dump`의 `elements` 항목).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DumpElement {
    pub typ: String,
    pub id: Option<String>,
    pub label: Option<String>,
    pub label_raw: Option<String>,
    pub value: Option<String>,
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
    pub depth: usize,
    pub enabled: bool,
    pub selected: bool,
}

/// 화면 크기와 요소 목록.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParsedDump {
    pub screen: Option<(i64, i64)>,
    pub elements: Vec<DumpElement>,
}

fn dump_line_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        py::re_static(
            concat!(
                r#"^(?P<indent> *)(?P<type>[A-Za-z0-9]+)(?: #(?P<id>\S+))?(?: "(?P<label>.*?)")?(?: value="(?P<value>.*?)")?"#,
                r#"(?P<flags>(?: \((?:disabled|selected)\))*) @(?P<x>-?\d+),(?P<y>-?\d+) (?P<w>\d+)x(?P<h>\d+)$"#
            ),
            "ms",
        )
    })
}

/// 정수로 읽어요. 파이썬 `int()`와 달리 아라비아 숫자가 아닌 숫자는 읽지 못해 0이에요(알려진 차이).
fn int(text: &str) -> i64 {
    text.parse().unwrap_or(0)
}

/// `qakit do dump` 텍스트 → 요소 목록 (라벨에 줄바꿈이 있어도) (`ui_parse_dump`). 화면 크기는 `Application` 프레임이에요.
pub fn parse_dump(text: &str) -> ParsedDump {
    let body: Vec<&str> = py::splitlines(text)
        .into_iter()
        .filter(|l| !l.starts_with('#'))
        .collect();
    let body = body.join("\n");
    let mut out = ParsedDump::default();
    for m in dump_line_re().captures_iter(&body) {
        let get = |name: &str| m.name(name).map(|g| g.as_str().to_string());
        let label_raw = get("label");
        let label = label_raw
            .as_deref()
            .map(|l| l.replace('\n', " "))
            .filter(|l| !l.is_empty());
        let flags = get("flags").unwrap_or_default();
        let e = DumpElement {
            typ: m["type"].to_string(),
            id: get("id"),
            label,
            label_raw,
            value: get("value"),
            x: int(&m["x"]),
            y: int(&m["y"]),
            w: int(&m["w"]),
            h: int(&m["h"]),
            depth: m["indent"].len() / 2,
            enabled: !flags.contains("(disabled)"),
            selected: flags.contains("(selected)"),
        };
        if e.typ == "Application" && out.screen.is_none() {
            out.screen = Some((e.w, e.h));
            continue;
        }
        if e.w > 0 && e.h > 0 && (e.id.is_some() || e.label.is_some()) {
            out.elements.push(e);
        }
    }
    out
}
