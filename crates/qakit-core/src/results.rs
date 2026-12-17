//! 결과 정리 (`lib/qakit/40_results_sync.py`). 3단계에는 `android dump --json`이 쓰는 요소 목록만 있어요(D-28).
//! 나머지는 실행 · 결과 모듈과 함께 5단계에서 옮겨요.

use std::sync::OnceLock;

use regex::Regex;

use crate::py::{self, Json};
use crate::ui_data;

fn xcui_line_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| py::re_static(r"^\s*(\w[\w ]*?), 0x[0-9a-f]+, .*$", ""))
}

fn identifier_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| py::re_static(r"identifier: '((?:[^'\\]|\\.)*)'", ""))
}

fn label_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| py::re_static(r"label: '((?:[^'\\]|\\.)*)'", ""))
}

/// 화면 구조 텍스트(qakit 덤프 또는 XCUITest debugDescription) → `[{type, id, label}]` (`dump_elements`).
pub fn dump_elements(text: &str) -> Vec<Json> {
    let mut els: Vec<Json> = ui_data::parse_dump(text)
        .elements
        .into_iter()
        .map(|e| {
            Json::from_pairs([
                ("type", Json::str(e.typ)),
                ("id", Json::opt_str(e.id)),
                ("label", Json::opt_str(e.label_raw)),
            ])
        })
        .collect();
    if !els.is_empty() {
        return els;
    }
    for raw in py::splitlines(text) {
        let Some(m) = py::re_match(xcui_line_re(), raw) else {
            continue;
        };
        let i = identifier_re().captures(raw);
        let lab = label_re().captures(raw);
        if i.is_some() || lab.is_some() {
            els.push(Json::from_pairs([
                ("type", Json::str(py::strip(&m[1]))),
                ("id", Json::opt_str(i.map(|c| c[1].to_string()))),
                ("label", Json::opt_str(lab.map(|c| c[1].to_string()))),
            ]));
        }
    }
    els
}
