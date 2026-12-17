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

// ─────────────────────────────── 실행 기록 · 시나리오 ───────────────────────────────
// `list_scenarios` · `ai_workspace_context`가 써서 5단계에 앞당겨 옮겼어요. 나머지 UI 데이터는 7단계예요.

/// `history.jsonl`의 줄들 (`ui_history`). 깨진 줄은 건너뛰어요.
pub fn ui_history(ws: &crate::base::Workspace, limit: usize) -> Vec<py::Json> {
    let Ok(text) = py::read_text(&ws.root.join("history.jsonl")) else {
        return Vec::new();
    };
    let lines = py::splitlines(&text);
    let skip = lines.len().saturating_sub(limit);
    lines[skip..]
        .iter()
        .filter_map(|l| py::Json::loads(l))
        .collect()
}

/// 시나리오 목록의 한 줄 (`ui_scenarios`의 항목).
#[derive(Clone, Debug, PartialEq)]
pub struct UiScenario {
    pub name: String,
    pub title: String,
    pub description: String,
    pub tags: Vec<py::Json>,
    /// 최근 10번: `pass` · `fail` · `env`(환경 실패).
    pub recent: Vec<String>,
    pub last: Option<py::Json>,
    pub flaky: bool,
}

impl UiScenario {
    pub fn to_json(&self) -> py::Json {
        use py::Json;
        Json::from_pairs([
            ("name", Json::str(&self.name)),
            ("title", Json::str(&self.title)),
            ("description", Json::str(&self.description)),
            ("tags", Json::List(self.tags.clone())),
            ("recent", Json::strs(&self.recent)),
            ("last", self.last.clone().unwrap_or(Json::Null)),
            ("flaky", Json::Bool(self.flaky)),
        ])
    }
}

/// `scenarios/*.qa.yml` → 이름 · 제목 · 설명 · 태그 · 최근 결과 (`ui_scenarios`).
pub fn ui_scenarios(ws: &crate::base::Workspace) -> Vec<UiScenario> {
    use py::Json;
    let mut by_test: Vec<(Json, Vec<Json>)> = Vec::new();
    for r in ui_history(ws, 20000) {
        if r.get_str("kind") != Some("run") {
            continue;
        }
        let test = r.get("test").cloned().unwrap_or(Json::Null);
        match by_test.iter_mut().find(|(t, _)| *t == test) {
            Some((_, rows)) => rows.push(r),
            None => by_test.push((test, vec![r])),
        }
    }
    let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(ws.root.join("scenarios"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().ends_with(".qa.yml"))
        })
        .collect();
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let file_name = f.file_name().unwrap().to_string_lossy().into_owned();
        let name = file_name[..file_name.len() - ".qa.yml".len()].to_string();
        let (text, data) = match py::read_text(&f)
            .ok()
            .and_then(|t| crate::tools::scenario::parse_yaml(&t).ok().map(|d| (t, d)))
        {
            Some((t, d)) => (t, if d.truthy() { d } else { Json::dict() }),
            None => (String::new(), Json::dict()),
        };
        let mut desc = Vec::new();
        for line in py::splitlines(&text).into_iter().skip(1).take(3) {
            if !line.starts_with('#') {
                break;
            }
            desc.push(py::strip(line.trim_start_matches(['#', ' '])).to_string());
        }
        let tags = match data.get("tags") {
            Some(Json::List(items)) => items.clone(),
            Some(t) if t.truthy() => vec![t.clone()],
            _ => Vec::new(),
        };
        let rows = by_test
            .iter()
            .find(|(t, _)| t.as_str() == Some(name.as_str()))
            .map(|(_, rows)| rows.as_slice())
            .unwrap_or_default();
        let recent = &rows[rows.len().saturating_sub(10)..];
        let results: Vec<String> = recent
            .iter()
            .map(|r| {
                if r.get_str("result") == Some("Passed") {
                    "pass"
                } else if r.get_str("failure") == Some("env") {
                    "env"
                } else {
                    "fail"
                }
                .to_string()
            })
            .collect();
        let judged = results
            .iter()
            .filter(|x| *x != "env")
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        let title = data
            .get("name")
            .filter(|n| n.truthy())
            .map(Json::py_str)
            .unwrap_or_else(|| name.clone());
        out.push(UiScenario {
            name,
            title,
            description: desc.join(" "),
            tags,
            recent: results,
            last: recent.last().cloned(),
            flaky: judged > 1,
        });
    }
    out
}
