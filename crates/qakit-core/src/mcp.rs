//! `qakit mcp` (AI QA 도구) (`lib/qakit/85_mcp_ai.py`의 MCP 부분).
//!
//! Claude Code · Codex 같은 AI가 앱을 직접 QA하게 하는 stdio JSON-RPC 서버예요. 모든 조작은 `qakit do` 단계(ID · 라벨)라서
//! AI가 확인한 경로가 그대로 시나리오가 돼요. 하위 명령은 지금 실행 중인 바이너리로 띄워요(D-39).

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use regex::Regex;

use crate::base::{self, BuildMode, Fail, Result, RunError, RunOptions, Workspace};
use crate::mcp_text::{FAILURE_CODES, MCP_GUIDE, MCP_INSTRUCTIONS, MCP_TOOLS_JSON};
use crate::py::{self, Json};
use crate::tools::scenario;
use crate::ui_data::{self, DumpElement, ParsedDump};
use crate::{android, build, device, results, run, save};

pub const MCP_PROTOCOLS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// 기록되는 조작 도구 (`MCP_ACTIONS`): `why`를 받고, 첫 조작 때 장면 보관을 시작해요.
pub const MCP_ACTIONS: [&str; 14] = [
    "launch",
    "tap",
    "type_text",
    "swipe",
    "wait_for",
    "expect",
    "step",
    "run_scenario",
    "save_scenario",
    "save_common_step",
    "propose_fix",
    "long_press",
    "drag",
    "tap_point",
];

/// MCP가 기기를 찾을 때 simctl · adb 명령 하나를 기다리는 초 (`MCP_SIMCTL_TIMEOUT`).
fn simctl_timeout() -> Duration {
    let secs = std::env::var("QAKIT_SIMCTL_TIMEOUT")
        .ok()
        .filter(|v| !v.is_empty())
        .and_then(|v| py::parse_float(&v))
        .unwrap_or(10.0);
    Duration::from_secs_f64(secs.max(0.0))
}

fn env_is(key: &str, default: &str, value: &str) -> bool {
    std::env::var(key).unwrap_or_else(|_| default.to_string()) == value
}

// ─────────────────────────────── 순수 함수 ───────────────────────────────

fn plain_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\A[A-Za-z_][A-Za-z0-9_.\-]*\z").unwrap())
}

/// 한 값 → YAML 글자 (`mcp_scalar`).
pub fn mcp_scalar(v: &Json) -> String {
    match v {
        Json::Bool(b) => if *b { "true" } else { "false" }.into(),
        Json::Int(_) | Json::Float(_) => v.py_str(),
        _ => {
            let s = v.py_str();
            let plain = plain_re().is_match(&s)
                && !["true", "false", "null", "yes", "no"].contains(&s.as_str());
            if plain {
                s
            } else {
                Json::Str(s).dumps(None)
            }
        }
    }
}

/// JSON 값 → 한 줄 YAML (시나리오 문법) (`mcp_yaml`). `{"id": "a"}` → `{ id: a }`.
pub fn mcp_yaml(v: &Json) -> String {
    match v {
        Json::Dict(items) => format!(
            "{{ {} }}",
            items
                .iter()
                .map(|(k, x)| format!("{k}: {}", mcp_yaml(x)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Json::List(items) => format!(
            "[{}]",
            items.iter().map(mcp_yaml).collect::<Vec<_>>().join(", ")
        ),
        _ => mcp_scalar(v),
    }
}

/// `a.get(key)`가 있고 `None`이 아닌가 (`a.get(key) is not None`).
fn given<'a>(a: &'a Json, key: &str) -> Option<&'a Json> {
    a.get(key).filter(|v| !matches!(v, Json::Null))
}

/// 도구 인자가 빠졌거나(파이썬 `KeyError`) 도구가 예외로 끝났어요.
#[derive(Debug, Clone, PartialEq)]
pub enum CallError {
    /// `인자가 빠짐: 'target'` (오류 코드를 붙이지 않아요).
    Missing(String),
    /// JSON-RPC 오류 −32603으로 돌려줘요 (`TypeError: …`).
    Internal(String),
}

fn arg<'a>(a: &'a Json, key: &str) -> std::result::Result<&'a Json, CallError> {
    a.get(key)
        .ok_or_else(|| CallError::Missing(key.to_string()))
}

/// long_press · drag 도구 인자 → 시나리오 단계 글 (`gesture_step`).
pub fn gesture_step(name: &str, a: &Json) -> std::result::Result<String, CallError> {
    if name == "long_press" {
        if given(a, "seconds").is_some() {
            let spec = Json::from_pairs([
                ("on", arg(a, "target")?.clone()),
                ("seconds", arg(a, "seconds")?.clone()),
            ]);
            return Ok(format!("long-press: {}", mcp_yaml(&spec)));
        }
        return Ok(format!("long-press: {}", mcp_yaml(arg(a, "target")?)));
    }
    let mut spec = Json::from_pairs([("from", arg(a, "from")?.clone())]);
    if let Some(to) = given(a, "to") {
        spec.set("to", to.clone());
    } else {
        spec.set(
            "dir",
            a.get("dir")
                .filter(|d| d.truthy())
                .cloned()
                .unwrap_or_else(|| Json::str("up")),
        );
        if let Some(d) = given(a, "distance") {
            spec.set("distance", d.clone());
        }
    }
    if let Some(s) = given(a, "seconds") {
        spec.set("seconds", s.clone());
    }
    Ok(format!("drag: {}", mcp_yaml(&spec)))
}

fn tools_base() -> &'static Json {
    static T: OnceLock<Json> = OnceLock::new();
    T.get_or_init(|| Json::loads(MCP_TOOLS_JSON).unwrap_or(Json::List(Vec::new())))
}

/// `why` 속성 (`MCP_WHY`). 고정 도구 목록의 `launch`에서 가져와요.
fn mcp_why() -> Json {
    tools_base()
        .as_list()
        .and_then(|tools| tools.iter().find(|t| t.get_str("name") == Some("launch")))
        .and_then(|t| t.get("inputSchema"))
        .and_then(|s| s.get("properties"))
        .and_then(|p| p.get("why"))
        .cloned()
        .unwrap_or(Json::Null)
}

fn dict_mut<'a>(v: &'a mut Json, key: &str) -> Option<&'a mut Json> {
    match v {
        Json::Dict(items) => items.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

fn append_desc(tool: &mut Json, more: &str) {
    if let Some(Json::Str(desc)) = dict_mut(tool, "description") {
        desc.push_str(more);
    }
}

/// 도구 목록 (`mcp_tools`). `direct`(직접 터치 모드)면 tap · long_press · drag 설명을 더하고 `tap_point`를 둬요.
pub fn mcp_tools(direct: bool) -> Json {
    let mut tools = tools_base().clone();
    if !direct {
        return tools;
    }
    if let Json::List(items) = &mut tools {
        for t in items.iter_mut() {
            let name = t.get_str("name").unwrap_or_default().to_string();
            if name == "tap" {
                append_desc(
                    t,
                    " 직접 터치 모드: 화면 구조에서 그 요소의 자리를 찾아 손가락처럼 누른다 (약 0.1~0.4초). \
                     화면에 없으면 XCUITest가 기다렸다 누른다. 직접 터치가 안 먹히는 것 같으면 via: xcuitest.",
                );
                if let Some(props) =
                    dict_mut(t, "inputSchema").and_then(|s| dict_mut(s, "properties"))
                {
                    props.set(
                        "via",
                        Json::from_pairs([
                            ("type", Json::str("string")),
                            ("enum", Json::strs(&["direct", "xcuitest"])),
                        ]),
                    );
                }
            }
            if name == "long_press" || name == "drag" {
                append_desc(t, " 직접 터치 모드: 손가락처럼 바로.");
            }
        }
        let number = || Json::from_pairs([("type", Json::str("number"))]);
        items.push(Json::from_pairs([
            ("name", Json::str("tap_point")),
            (
                "description",
                Json::str("화면 좌표(pt, screen의 @x,y와 같은 단위)를 누른다 — 화면 구조에 이름이 없는 곳만. 시나리오로 옮길 수 없음."),
            ),
            (
                "inputSchema",
                Json::from_pairs([
                    ("type", Json::str("object")),
                    (
                        "properties",
                        Json::from_pairs([("x", number()), ("y", number()), ("why", mcp_why())]),
                    ),
                    ("required", Json::strs(&["x", "y"])),
                ]),
            ),
        ]));
    }
    tools
}

/// 탭 expect의 조건을 실행기 규칙대로 (`tap_condition`): visible → hittable, missing · hidden → not-hittable.
pub fn tap_condition(c: &Json) -> Json {
    match c {
        Json::Dict(items) => {
            let mut out = Json::dict();
            for (k, v) in items {
                match k.as_str() {
                    "visible" => out.set("hittable", v.clone()),
                    "missing" | "hidden" => out.set("not-hittable", v.clone()),
                    "all" | "any" if matches!(v, Json::List(_)) => out.set(
                        k.clone(),
                        Json::List(v.as_list().unwrap().iter().map(tap_condition).collect()),
                    ),
                    _ => out.set(k.clone(), v.clone()),
                }
            }
            out
        }
        other => other.clone(),
    }
}

/// 시나리오 type → 덤프 종류들 (`DIRECT_TYPES`).
pub fn direct_types(kind: &str) -> Option<Vec<&'static str>> {
    const DUMP_TYPES: [&str; 12] = [
        "Button",
        "StaticText",
        "Text",
        "Image",
        "Cell",
        "TextField",
        "SecureTextField",
        "Switch",
        "Other",
        "CollectionView",
        "ScrollView",
        "Table",
    ];
    let hits: Vec<&'static str> = DUMP_TYPES
        .into_iter()
        .filter(|t| results::dump_type(t) == kind)
        .collect();
    (!hits.is_empty()).then_some(hits)
}

fn nonempty(s: &Option<String>) -> Option<&str> {
    s.as_deref().filter(|s| !s.is_empty())
}

fn head(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn tail(s: &str, n: usize) -> String {
    let count = s.chars().count();
    s.chars().skip(count.saturating_sub(n)).collect()
}

/// 화면 구조(차례대로 펼친 트리)에서 i번 요소의 조상 위치들, 가까운 것부터 (`_ancestors`).
pub fn ancestors(els: &[DumpElement], i: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut d = els[i].depth;
    for j in (0..i).rev() {
        if els[j].depth < d {
            d = els[j].depth;
            out.push(j);
        }
    }
    out
}

/// 요소 한 줄 설명 (`_describe`).
pub fn describe(els: &[DumpElement], i: usize) -> String {
    let e = &els[i];
    let lab = head(
        &e.label_raw.clone().unwrap_or_default().replace('\n', "⏎"),
        40,
    );
    let around = ancestors(els, i).into_iter().map(|j| &els[j]).find(|w| {
        nonempty(&w.id).is_some() || (nonempty(&w.label_raw).is_some() && w.typ != e.typ)
    });
    let id_part = |el: &DumpElement| {
        nonempty(&el.id)
            .map(|id| format!(" #{id}"))
            .unwrap_or_default()
    };
    let ctx = around
        .map(|w| {
            let label = nonempty(&w.label_raw)
                .map(|l| format!(" \"{}\"", head(l, 30)))
                .unwrap_or_default();
            format!(" (안: {}{}{label})", w.typ, id_part(w))
        })
        .unwrap_or_default();
    let lab = if lab.is_empty() {
        String::new()
    } else {
        format!(" \"{lab}\"")
    };
    format!("{}{}{lab} @{},{}{ctx}", e.typ, id_part(e), e.x, e.y)
}

const OVERLAY_TYPES: [&str; 6] = [
    "Button",
    "TextField",
    "SecureTextField",
    "Switch",
    "Slider",
    "Cell",
];

/// i번 요소의 가운데를 뒤에 그려진 다른 조작 요소가 덮는가 → 그 요소 위치 (`covered_by`).
pub fn covered_by(els: &[DumpElement], i: usize, scr: Option<(i64, i64)>) -> Option<usize> {
    let e = &els[i];
    let cx = e.x as f64 + e.w as f64 / 2.0;
    let cy = e.y as f64 + e.h as f64 / 2.0;
    let (sw, sh) = scr.unwrap_or((0, 0));
    let area = (if sw != 0 { sw } else { 1 }) as f64 * (if sh != 0 { sh } else { 1 }) as f64;
    let mut end = i + 1;
    while end < els.len() && els[end].depth > e.depth {
        end += 1;
    }
    let anc = ancestors(els, i);
    for (j, o) in els.iter().enumerate().skip(end) {
        if anc.contains(&j)
            || !OVERLAY_TYPES.contains(&o.typ.as_str())
            || (nonempty(&o.id).is_none() && nonempty(&o.label_raw).is_none())
        {
            continue;
        }
        let oa = o.w * o.h;
        if oa as f64 > area * 0.4 || oa >= e.w * e.h * 4 {
            continue;
        }
        let (ox, oy) = (o.x as f64, o.y as f64);
        if ox <= cx && cx <= ox + o.w as f64 && oy <= cy && cy <= oy + o.h as f64 {
            return Some(j);
        }
    }
    None
}

/// 파이썬 `int(x)` (index 값).
fn py_int(v: &Json) -> std::result::Result<i64, CallError> {
    match v {
        Json::Int(s) => s
            .parse()
            .map_err(|_| CallError::Internal(format!("OverflowError: {s}"))),
        Json::Float(f) => Ok(f.trunc() as i64),
        Json::Bool(b) => Ok(*b as i64),
        Json::Null => Ok(0),
        Json::Str(s) => py::strip(s).parse().map_err(|_| {
            CallError::Internal(format!(
                "ValueError: invalid literal for int() with base 10: {}",
                py::repr_str(s)
            ))
        }),
        other => Err(CallError::Internal(format!(
            "TypeError: int() argument must be a string, a bytes-like object or a real number, not '{}'",
            if other.is_dict() { "dict" } else { "list" }
        ))),
    }
}

/// 대상(시나리오 문법) → 화면 구조에서 화면에 보이는 요소 하나의 위치 (`find_element`). 못 찾으면 이유.
/// `strict`: index 없이 서로 다른 요소 여럿이 맞으면 고르지 않고 후보를 알려 줘요.
pub fn find_element(
    target: &Json,
    parsed: &ParsedDump,
    strict: bool,
) -> std::result::Result<usize, String> {
    match find_element_checked(target, parsed, strict) {
        Ok(r) => r,
        Err(CallError::Missing(k)) | Err(CallError::Internal(k)) => Err(k),
    }
}

fn find_element_checked(
    target: &Json,
    parsed: &ParsedDump,
    strict: bool,
) -> std::result::Result<std::result::Result<usize, String>, CallError> {
    let (sw, sh) = parsed.screen.unwrap_or((0, 0));
    let els = &parsed.elements;
    let visible = |e: &DumpElement| {
        e.w > 0 && e.h > 0 && e.x < sw && e.y < sh && e.x + e.w > 0 && e.y + e.h > 0
    };
    let t = if target.is_dict() {
        target.clone()
    } else {
        Json::from_pairs([("id", Json::str(target.py_str()))])
    };
    let hits: Vec<usize> = if let Some(want) = t.get("id") {
        (0..els.len())
            .filter(|&i| &Json::opt_str(els[i].id.clone()) == want)
            .collect()
    } else {
        let kinds = match t.get("type") {
            None | Some(Json::Null) => None,
            Some(Json::Str(s)) if s == "any" => None,
            Some(ty) => direct_types(&ty.py_str().to_lowercase()),
        };
        let lab = |e: &DumpElement| e.label_raw.clone().unwrap_or_default();
        let mut hits: Vec<usize> = if let Some(label) = t.get("label") {
            let label = label.py_str();
            (0..els.len()).filter(|&i| lab(&els[i]) == label).collect()
        } else if let Some(part) = t.get("contains") {
            let part = part.py_str();
            (0..els.len())
                .filter(|&i| lab(&els[i]).contains(&part))
                .collect()
        } else {
            return Ok(Err("대상에 id·label·contains가 없음".into()));
        };
        if let Some(kinds) = kinds {
            hits.retain(|&i| kinds.contains(&els[i].typ.as_str()));
        }
        hits
    };
    let shown: Vec<usize> = hits.iter().copied().filter(|&i| visible(&els[i])).collect();
    if shown.is_empty() {
        return Ok(Err(if hits.is_empty() {
            "화면 구조에 없음".into()
        } else {
            "화면 밖에 있음".into()
        }));
    }
    if t.get("index").is_none() && strict && shown.len() > 1 {
        let distinct: Vec<usize> = shown
            .iter()
            .copied()
            .filter(|&i| !ancestors(els, i).iter().any(|a| shown.contains(a)))
            .collect();
        if distinct.len() > 1 {
            let lines: Vec<String> = distinct
                .iter()
                .map(|&i| {
                    let pos = shown.iter().position(|&s| s == i).unwrap_or(0);
                    format!("  index {pos}: {}", describe(els, i))
                })
                .collect();
            return Ok(Err(format!(
                "같은 대상이 {}개 — 어느 것인지 index(0부터)나 #ID로 골라 주세요:\n{}",
                distinct.len(),
                lines.join("\n")
            )));
        }
    }
    let idx = match t.get("index") {
        Some(v) if v.truthy() => py_int(v)?,
        _ => 0,
    };
    let n = shown.len() as i64;
    if idx >= n {
        return Ok(Err(format!("index {idx} 없음 ({n}개)")));
    }
    if idx < -n {
        return Err(CallError::Internal(
            "IndexError: list index out of range".into(),
        ));
    }
    let pos = if idx < 0 { n + idx } else { idx } as usize;
    Ok(Ok(shown[pos]))
}

/// 화면 구조 한 줄 (`screen_rows`의 항목): 좌표와 상관없는 이름 · 보여 줄 줄 · 요소 위치.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub key: String,
    pub line: String,
    pub index: usize,
}

/// 화면 구조 → 줄들 (`screen_rows`). key는 가장 가까운 ID 조상 > 종류#ID(없으면 라벨) + 같은 이름 순번이에요.
pub fn screen_rows(parsed: &ParsedDump) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut count: HashMap<String, usize> = HashMap::new();
    let mut stack: Vec<(usize, Option<String>)> = Vec::new();
    for (i, e) in parsed.elements.iter().enumerate() {
        while stack.last().is_some_and(|s| s.0 >= e.depth) {
            stack.pop();
        }
        let anc = stack
            .iter()
            .rev()
            .find_map(|x| nonempty(&x.1).map(String::from))
            .unwrap_or_default();
        stack.push((e.depth, e.id.clone()));
        if e.typ == "Application" || e.typ == "Window" {
            continue;
        }
        let label = e.label_raw.clone().unwrap_or_default().replace('\n', "⏎");
        let mut line = format!("{}{}", "  ".repeat(e.depth.min(6)), e.typ);
        if let Some(id) = nonempty(&e.id) {
            line.push_str(&format!(" #{id}"));
        }
        if !label.is_empty() {
            line.push_str(&format!(" \"{}\"", head(&label, 80)));
        }
        if let Some(v) = nonempty(&e.value) {
            line.push_str(&format!(" value=\"{}\"", head(v, 40)));
        }
        line.push_str(&format!(" @{},{} {}x{}", e.x, e.y, e.w, e.h));
        let name = match nonempty(&e.id) {
            Some(id) => format!("{anc}>{}#{id}", e.typ),
            None => format!("{anc}>{}\"{}\"", e.typ, head(&label, 40)),
        };
        let n = count.entry(name.clone()).or_insert(0);
        *n += 1;
        rows.push(Row {
            key: format!("{name}·{n}"),
            line,
            index: i,
        });
    }
    rows
}

/// 조작 전후 화면 줄 → (차이 줄 목록, 그대로인 줄 수) (`screen_diff`). 바뀐 것이 전체의 ratio를 넘으면 `None`이에요.
pub fn screen_diff(before: &[Row], after: &[Row], ratio: f64) -> (Option<Vec<String>>, i64) {
    let b: HashMap<&str, &str> = before
        .iter()
        .map(|r| (r.key.as_str(), r.line.as_str()))
        .collect();
    let a: std::collections::HashSet<&str> = after.iter().map(|r| r.key.as_str()).collect();
    let mut diff: Vec<String> = after
        .iter()
        .filter(|r| b.get(r.key.as_str()) != Some(&r.line.as_str()))
        .map(|r| {
            let mark = if b.contains_key(r.key.as_str()) {
                "~ "
            } else {
                "+ "
            };
            format!("{mark}{}", py::strip(&r.line))
        })
        .collect();
    diff.extend(
        before
            .iter()
            .filter(|r| !a.contains(r.key.as_str()))
            .map(|r| format!("- {}", py::strip(&r.line))),
    );
    let same = after.len() as i64 - diff.iter().filter(|d| !d.starts_with("- ")).count() as i64;
    let most = after.len().max(before.len()).max(1) as f64;
    if diff.len() as f64 > most * ratio {
        return (None, same);
    }
    (Some(diff), same)
}

/// 두 화면이 같은가 (`rows_same`). 하나라도 모르면 아니에요.
pub fn rows_same(a: Option<&[Row]>, b: Option<&[Row]>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(x, y)| x.key == y.key && x.line == y.line)
        }
        _ => false,
    }
}

fn failure_res() -> &'static Vec<Regex> {
    static R: OnceLock<Vec<Regex>> = OnceLock::new();
    R.get_or_init(|| {
        FAILURE_CODES
            .iter()
            .map(|(p, _, _)| Regex::new(p).unwrap())
            .collect()
    })
}

/// 실패 글 → `오류 코드: X · 다음: Y` 줄 (`failure_code`). ❌ · → 줄만 봐요(단계 글의 `timeout: 2`에 속지 않게).
pub fn failure_code(text: &str) -> String {
    let lines: Vec<&str> = py::splitlines(text)
        .into_iter()
        .filter(|l| {
            let l = py::lstrip(l);
            l.starts_with('❌') || l.starts_with('→')
        })
        .collect();
    let joined = lines.join("\n");
    let text = if joined.is_empty() { text } else { &joined };
    for (re, (_, code, next)) in failure_res().iter().zip(FAILURE_CODES.iter()) {
        if re.is_match(text) {
            return format!("오류 코드: {code} · 다음: {next}");
        }
    }
    "오류 코드: step_failed · 다음: screen으로 지금 화면을 보고 원인을 찾는다 — 같은 조작을 그대로 반복하지 않는다".into()
}

/// screen의 query · under: 필요한 줄만 (`filter_rows`) → (줄 목록, 설명). under를 못 찾으면 `None`이에요.
pub fn filter_rows(
    rows: &[Row],
    parsed: &ParsedDump,
    query: Option<&Json>,
    under: Option<&Json>,
) -> (Option<Vec<Row>>, String) {
    let els = &parsed.elements;
    let mut note = Vec::new();
    let mut rows: Vec<Row> = rows.to_vec();
    if let Some(under) = under {
        let i = match find_element(under, parsed, false) {
            Ok(i) => i,
            Err(why) => return (None, format!("under 대상을 찾지 못함: {why}")),
        };
        let mut end = i + 1;
        while end < els.len() && els[end].depth > els[i].depth {
            end += 1;
        }
        rows.retain(|r| i <= r.index && r.index < end);
        note.push(format!("{} 아래", describe(els, i)));
    }
    if let Some(query) = query.filter(|q| q.truthy()) {
        let q = query.py_str().to_lowercase();
        rows.retain(|r| r.line.to_lowercase().contains(&q));
        note.push(format!("'{}' 든 줄", query.py_str()));
    }
    (Some(rows), note.join(" · "))
}

/// qakit이 띄우는 qakit 하위 명령 · MCP 설정에 넘길 전역 옵션 (`qakit_child_args`): 같은 빌드 종류와 같은 시뮬레이터.
pub fn qakit_child_args(ws: &Workspace) -> Vec<String> {
    let sim = ws.platform != "android" && ws.device.is_none();
    let mut out = Vec::new();
    if ws.build != BuildMode::Debug {
        out.push("--build".to_string());
        out.push(ws.build.as_str().to_string());
    }
    if ws.slim {
        if ws.slim_explicit {
            out.push("--slim".into());
        }
    } else if sim {
        out.push("--no-slim".into());
    }
    out
}

/// 요소 중 화면에 보이는 부분의 가운데(0~1)와 그 사각형 (`McpSession.center`).
pub fn center(el: &DumpElement, scr: (i64, i64)) -> ((f64, f64), [i64; 4]) {
    let (sw, sh) = scr;
    let (x0, y0) = (el.x.max(0), el.y.max(0));
    let (x1, y1) = ((el.x + el.w).min(sw), (el.y + el.h).min(sh));
    (
        (
            (x0 + x1) as f64 / 2.0 / sw as f64,
            (y0 + y1) as f64 / 2.0 / sh as f64,
        ),
        [x0, y0, x1 - x0, y1 - y0],
    )
}

/// 사각형 → `{x, y, w, h}`.
pub fn rect_json(r: [i64; 4]) -> Json {
    Json::from_pairs([
        ("x", Json::int(r[0])),
        ("y", Json::int(r[1])),
        ("w", Json::int(r[2])),
        ("h", Json::int(r[3])),
    ])
}

/// 표준 base64 (`base64.b64encode`).
pub fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// `json.dumps(x)` (ensure_ascii=True): ASCII 밖 글자는 `\uXXXX`로.
pub fn dumps_ascii(v: &Json) -> String {
    let text = v.dumps(None);
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut buf = [0u16; 2];
            for unit in c.encode_utf16(&mut buf) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

// ─────────────────────────────── 장면 보관 ───────────────────────────────

type Frames = Arc<Mutex<VecDeque<(f64, Vec<u8>)>>>;

/// AI 세션 동안 시뮬레이터 화면 장면을 마지막 seconds초만 메모리에 (`FrameRing`, simscreen 초당 10장 · 폭 440).
/// report_issue 때 그 장면들로 mp4를 만들어요(`simscreen --encode`).
pub struct FrameRing {
    pub udid: String,
    pub seconds: f64,
    frames: Frames,
    proc: Option<Child>,
}

impl FrameRing {
    pub fn new(udid: &str) -> Self {
        FrameRing {
            udid: udid.to_string(),
            seconds: 30.0,
            frames: Arc::new(Mutex::new(VecDeque::new())),
            proc: None,
        }
    }

    pub fn start(&mut self) {
        if self.proc.is_some() || self.udid.is_empty() {
            return;
        }
        let Some(tool) = build::ensure_simscreen() else {
            return;
        };
        let child = Command::new(&tool)
            .args([
                self.udid.as_str(),
                "--fps",
                "10",
                "--width",
                "440",
                "--quality",
                "0.6",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else {
            return;
        };
        let Some(mut out) = child.stdout.take() else {
            return;
        };
        self.proc = Some(child);
        let frames = Arc::clone(&self.frames);
        let keep = self.seconds;
        std::thread::spawn(move || loop {
            let mut head = [0u8; 4];
            if out.read_exact(&mut head).is_err() {
                return;
            }
            let mut data = vec![0u8; u32::from_be_bytes(head) as usize];
            if out.read_exact(&mut data).is_err() {
                return;
            }
            let now = base::unix_now();
            let mut f = frames.lock().unwrap();
            f.push_back((now, data));
            while f.front().is_some_and(|(t, _)| now - t > keep) {
                f.pop_front();
            }
        });
    }

    fn snapshot(&self) -> Vec<(f64, Vec<u8>)> {
        self.frames.lock().unwrap().iter().cloned().collect()
    }

    /// 영상으로 남겨요 → 길이(초). 장면이 모자라거나 못 만들면 `None`이에요.
    pub fn save(&self, path: &Path) -> Option<f64> {
        let frames = self.snapshot();
        let tool = build::ensure_simscreen();
        if frames.len() < 2 {
            return None;
        }
        let tool = tool?;
        let mut buf = Vec::new();
        for (t, j) in &frames {
            buf.extend_from_slice(&t.to_be_bytes());
            buf.extend_from_slice(&(j.len() as u32).to_be_bytes());
            buf.extend_from_slice(j);
        }
        let mut child = Command::new(&tool)
            .arg("--encode")
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&buf);
        }
        let started = Instant::now();
        let status = loop {
            if let Ok(Some(s)) = child.try_wait() {
                break s;
            }
            if started.elapsed() > Duration::from_secs(120) {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        if !status.success() || !path.exists() {
            return None;
        }
        let secs = frames.last()?.0 - frames.first()?.0;
        Some((secs * 10.0).round() / 10.0)
    }

    fn running(&mut self) -> bool {
        self.proc
            .as_mut()
            .is_some_and(|p| matches!(p.try_wait(), Ok(None)))
    }

    /// t 뒤로 화면이 크게 바뀌었나 (`changed_since`): JPEG 크기가 t 직전 장면보다 ratio 넘게 달라요. 모르면 `None`이에요.
    pub fn changed_since(&mut self, t: f64, ratio: f64) -> Option<bool> {
        let frames = self.snapshot();
        if !self.running() || frames.is_empty() {
            return None;
        }
        let base_frame = frames
            .iter()
            .rfind(|f| f.0 <= t)
            .unwrap_or_else(|| frames.last().unwrap());
        let base = base_frame.1.len() as f64;
        Some(
            frames
                .iter()
                .filter(|f| f.0 > t)
                .any(|f| (f.1.len() as f64 - base).abs() > base * ratio),
        )
    }

    pub fn wait_change(&mut self, t: f64, timeout: f64) -> Option<bool> {
        let end = base::unix_now() + timeout;
        while base::unix_now() < end {
            let c = self.changed_since(t, 0.02);
            if c != Some(false) {
                return c;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Some(false)
    }

    pub fn stop(&mut self) {
        if self.running() {
            if let Some(p) = &self.proc {
                // SAFETY: 우리가 띄운 자식 프로세스에 SIGTERM을 보내요 (`terminate`).
                unsafe {
                    libc::kill(p.id() as i32, libc::SIGTERM);
                }
            }
        }
    }
}

// ─────────────────────────────── 세션 ───────────────────────────────

enum Touch {
    Ios(Box<run::DirectTouch>),
    Android(android::AndroidTouch),
}

impl Touch {
    fn send(&mut self, cmd: &str) -> (bool, String) {
        match self {
            Touch::Ios(t) => t.send(cmd, None),
            Touch::Android(t) => t.send(cmd).unwrap_or_else(|f| (false, f.msg)),
        }
    }

    fn tap(&mut self, x: f64, y: f64) -> (bool, String) {
        self.send(&format!("tap {x:.4} {y:.4} 60"))
    }

    /// 마지막 터치가 앱에 닿았는지 (기기 로그로 확인할 수 있을 때만).
    fn landed(&self) -> Option<bool> {
        match self {
            Touch::Ios(t) => t.landed,
            Touch::Android(_) => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Udid {
    /// 아직 몰라요. 다음에 다시 찾아요 (파이썬 `False`).
    Unknown,
    None,
    Found(String),
}

type Content = Vec<Json>;
type CallResult = std::result::Result<(Content, bool), CallError>;

fn text(t: impl Into<String>) -> Content {
    vec![Json::from_pairs([
        ("type", Json::str("text")),
        ("text", Json::str(t)),
    ])]
}

fn ansi_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\x1b\[[0-9;]*m").unwrap())
}

/// 도구 호출을 `qakit do` / `run` 하위 프로세스로 (`McpSession`). 활동 기록 · 문제 보고는 `results/ai/<시각>/`이에요.
pub struct McpSession {
    pub ws: Workspace,
    mask: Box<dyn Fn(&str) -> String>,
    pub dir: Option<PathBuf>,
    pub client: Json,
    pub issues: usize,
    udid: Udid,
    pub ring: Option<FrameRing>,
    pub direct: bool,
    touch: Option<Touch>,
    /// 방금 직접 터치가 앱에 닿았는지 (`after_screen`이 "화면 그대로"를 풀어 말할 때 써요)
    landed: Option<bool>,
    last_dump: Option<(f64, String)>,
    serve_hash_ok: Option<bool>,
    seen_rows: Option<Vec<Row>>,
}

impl McpSession {
    pub fn new(ws: Workspace) -> Self {
        let mask = Box::new(base::masker(&ws.secrets()));
        let direct = env_is("QAKIT_TOUCH", "", "direct") && ws.device.is_none();
        McpSession {
            ws,
            mask,
            dir: None,
            client: Json::Null,
            issues: 0,
            udid: Udid::Unknown,
            ring: None,
            direct,
            touch: None,
            landed: None,
            last_dump: None,
            serve_hash_ok: None,
            seen_rows: None,
        }
    }

    fn mask(&self, s: &str) -> String {
        (self.mask)(s)
    }

    /// 시뮬레이터 · 에뮬레이터 (`udid`). 처음 쓸 때 찾아요(시뮬레이터가 없는 곳에서도 서버 · 다른 도구는 뜨게).
    pub fn udid(&mut self) -> Option<String> {
        if self.udid == Udid::Unknown {
            self.udid = Udid::None;
            let t = Some(simctl_timeout());
            let found: std::result::Result<Udid, RunError> = (|| {
                if self.ws.platform == "android" {
                    return Ok(
                        match android::android_serial(Some(&self.ws.emulator), false, false, t)? {
                            Some(s) => Udid::Found(s),
                            None => Udid::None,
                        },
                    );
                }
                if self.ws.device.is_some() {
                    return Ok(Udid::None);
                }
                if let Some((u, _)) = device::simulator_udid(&self.ws.simulator, t)? {
                    return Ok(Udid::Found(u));
                }
                if !self.ws.slim {
                    return Ok(Udid::None);
                }
                // 슬림 시뮬레이터는 하위 명령(qakit do)이 처음 만들어요 — 다음 호출에서 다시 찾아요.
                let stock = if self.ws.slim_explicit {
                    None
                } else {
                    device::simulator_info(&self.ws.stock_simulator, t)
                        .ok()
                        .flatten()
                };
                match stock {
                    Some(stock)
                        if device::ios_runtime_version(&stock.runtime) < device::SLIM_MIN_IOS =>
                    {
                        self.ws.slim = false;
                        self.ws.simulator = self.ws.stock_simulator.clone();
                        Ok(Udid::Found(stock.udid))
                    }
                    _ => Ok(Udid::Unknown),
                }
            })();
            match found {
                Ok(u) => self.udid = u,
                Err(RunError::Timeout) => self.udid = Udid::Unknown,
                Err(_) => {}
            }
        }
        match &self.udid {
            Udid::Found(u) if !u.is_empty() => Some(u.clone()),
            _ => None,
        }
    }

    pub fn session_dir(&mut self) -> PathBuf {
        if let Some(d) = &self.dir {
            return d.clone();
        }
        let dir = match std::env::var("QAKIT_AI_DIR").ok().filter(|v| !v.is_empty()) {
            Some(given) => PathBuf::from(given),
            None => self.ws.results_dir.join("ai").join(save_stamp()),
        };
        let _ = std::fs::create_dir_all(&dir);
        let mut meta = py::read_text(&dir.join("meta.json"))
            .ok()
            .and_then(|t| Json::loads(&t))
            .filter(Json::is_dict)
            .unwrap_or_else(Json::dict);
        let client = meta
            .get("client")
            .filter(|c| c.truthy())
            .cloned()
            .unwrap_or_else(|| self.client.clone());
        meta.set("client", client);
        meta.set("pid", Json::int(std::process::id() as i64));
        meta.set("kit", Json::str(build::kit_version()));
        if meta.get("started").is_none() {
            meta.set("started", Json::str(base::iso_now()));
        }
        let _ = std::fs::write(dir.join("meta.json"), meta.dumps(None));
        self.dir = Some(dir.clone());
        dir
    }

    /// 지금 하는 일 (`now`, qakit ui가 'AI 조작 중'으로 보여 줘요). `tool`이 `None`이면 끝이에요.
    pub fn now(&mut self, tool: Option<(&Json, &Json)>) {
        let f = self.session_dir().join("now.json");
        let Some((tool, args)) = tool else {
            let _ = std::fs::remove_file(&f);
            return;
        };
        let row = Json::from_pairs([
            ("tool", tool.clone()),
            ("args", args.clone()),
            ("started", Json::Float(base::unix_now())),
            ("pid", Json::int(std::process::id() as i64)),
        ]);
        let _ = std::fs::write(&f, self.mask(&row.dumps(None)));
    }

    pub fn log(
        &mut self,
        tool: &Json,
        args: &Json,
        good: bool,
        seconds: f64,
        summary: &str,
        why: Option<&Json>,
    ) {
        let mut row = Json::from_pairs([
            ("at", Json::str(base::iso_now())),
            ("tool", tool.clone()),
            ("args", args.clone()),
            ("ok", Json::Bool(good)),
            ("seconds", Json::Float((seconds * 10.0).round() / 10.0)),
            ("summary", Json::str(head(summary, 300))),
        ]);
        if let Some(why) = why.filter(|w| w.truthy()) {
            row.set("why", Json::str(head(&why.py_str(), 200)));
        }
        let line = self.mask(&row.dumps(None));
        let path = self.session_dir().join("log.jsonl");
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
    }

    /// qakit 하위 명령 → (종료 코드, stdout+stderr). 지금 바이너리로 띄워요(D-39). 시간을 넘기면 124예요.
    pub fn qakit(&self, args: &[&str], timeout: u64) -> (i32, String) {
        let exe =
            std::env::current_exe().unwrap_or_else(|_| base::kit_dir().join("bin").join("qakit"));
        let root = self.ws.root.display().to_string();
        let mut cmd = Command::new(exe);
        cmd.arg("-w")
            .arg(&root)
            .args(qakit_child_args(&self.ws))
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let Ok(mut child) = cmd.spawn() else {
            return (127, String::new());
        };
        let _guard = base::children::track(child.id());
        let reader = |pipe: Option<Box<dyn Read + Send>>| {
            pipe.map(|mut p| {
                std::thread::spawn(move || {
                    let mut bytes = Vec::new();
                    let _ = p.read_to_end(&mut bytes);
                    bytes
                })
            })
        };
        let out = reader(
            child
                .stdout
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let err = reader(
            child
                .stderr
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) => {}
                Err(_) => return (1, String::new()),
            }
            if started.elapsed() >= Duration::from_secs(timeout) {
                let _ = child.kill();
                let _ = child.wait();
                return (124, format!("{timeout}초 안에 끝나지 않음"));
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let take = |h: Option<std::thread::JoinHandle<Vec<u8>>>| {
            h.map(|h| String::from_utf8_lossy(&h.join().unwrap_or_default()).into_owned())
                .unwrap_or_default()
        };
        let joined = format!("{}{}", take(out), take(err));
        let text = ansi_re().replace_all(&joined, "");
        let code = status.code().unwrap_or(-1);
        (code, self.mask(py::strip(&text)))
    }

    /// 떠 있는 상주 실행기에 바로 요청 (`serve_direct`). 실행기가 없거나 · 다른 작업공간 · 옛 코드면 `None`이에요.
    fn serve_direct(&mut self, path: &str, body: &Json, timeout: f64) -> Option<Json> {
        let udid = match &self.ws.device {
            Some(d) => d.udid.clone(),
            None => self.udid()?,
        };
        let st = run::serve_load(&udid)?;
        if st.get_str("workspace") != Some(self.ws.root.display().to_string().as_str())
            || !run::serve_same_app(&self.ws, &st)
            || !run::pid_alive(st.get("pid"))
        {
            return None;
        }
        if self.serve_hash_ok.is_none() {
            let want = run::runner_source_hash(&self.ws);
            self.serve_hash_ok = Some(st.get("runnerHash").map(Json::py_str) == Some(want));
        }
        if self.serve_hash_ok != Some(true) {
            return None;
        }
        let _lock = device::sim_lock(&mut self.ws, "qakit mcp").ok()?;
        run::serve_request(&st, path, Some(body), timeout).ok()
    }

    /// 화면 구조 글 → (성공, 글) (`dump_text`).
    fn dump_text(&mut self, settle: f64) -> (bool, String) {
        let body = Json::from_pairs([("settle", Json::Float(settle))]);
        if let Some(res) = self.serve_direct("/dump", &body, 60.0) {
            if res.get_truthy("ok") && res.get_truthy("dump") {
                return (true, self.mask(&res.get("dump").unwrap().py_str()));
            }
        }
        let settle = py::float_repr(settle);
        let (code, out) = self.qakit(&["do", "dump", "--settle", &settle], 180);
        (code == 0, out)
    }

    /// 조건 확인 (기록 안 함) → (맞음, 메시지) (`check_now`).
    fn check_now(&mut self, cond: &Json, timeout: Option<&Json>) -> (bool, String) {
        let mut body = Json::from_pairs([("expect", cond.clone())]);
        let mut secs = 0.0;
        if let Some(t) = timeout.filter(|t| t.truthy()) {
            body.set("timeout", t.clone());
            secs = t.as_f64().unwrap_or(0.0);
        }
        if let Some(res) = self.serve_direct("/step", &body, secs + 30.0) {
            let msg = res
                .get("message")
                .filter(|m| m.truthy())
                .map(Json::py_str)
                .unwrap_or_default();
            return (res.get_truthy("ok"), self.mask(&msg));
        }
        let (code, out) = self.qakit(&["do", "--no-record", &mcp_yaml(&body)], 180);
        (code == 0, out)
    }

    /// 단계 하나 → (통과, 글) (`do`). 떠 있는 실행기에 바로 보내고, 안 되면 `qakit do`로요.
    fn do_step(&mut self, step: &str) -> (bool, String) {
        if let Some(fast) = self.do_direct(step) {
            return fast;
        }
        let (code, out) = self.qakit(&["do", step], 180);
        (code == 0, out)
    }

    fn do_direct(&mut self, text: &str) -> Option<(bool, String)> {
        if save::serve_command(py::strip(text)).is_some() {
            return None;
        }
        let step = scenario::parse_yaml(text).ok()?;
        let step = match step {
            Json::List(items) if items.len() == 1 => items.into_iter().next().unwrap(),
            v => v,
        };
        if !step.is_dict() {
            return None;
        }
        let cwd = std::env::current_dir().unwrap_or_default();
        let steps = scenario::expand(
            &Json::List(vec![step]),
            &self.ws.root,
            &[Json::str("qakit do")],
            &cwd,
        )
        .ok()?;
        let steps = steps.as_list().cloned().unwrap_or_default();
        let body = if steps.len() == 1 {
            steps.into_iter().next().unwrap()
        } else {
            Json::from_pairs([
                ("group", Json::str("qakit do")),
                ("steps", Json::List(steps)),
            ])
        };
        let res = self.serve_direct("/step", &body, 120.0)?;
        let secs = res.get("durationMs").and_then(Json::as_f64).unwrap_or(0.0) / 1000.0;
        let _ = run::save_serve_files(&self.ws, &res, None);
        if res.get_truthy("ok") {
            save::do_log_write(
                &self.ws,
                Json::from_pairs([("step", Json::str(text))]),
                false,
            );
            return Some((true, format!("✅ {secs:.1}초")));
        }
        let message = res.get("message").filter(|m| m.truthy()).map(Json::py_str);
        let mut lines = vec![format!(
            "❌ {}  ({secs:.1}초)",
            self.mask(message.as_deref().unwrap_or("실패"))
        )];
        if let Some(dump) = res.get("dump").filter(|d| d.truthy()).map(Json::py_str) {
            let out = self.ws.results_dir.join("do-fail-dump.txt");
            let _ = std::fs::create_dir(&self.ws.results_dir);
            let _ = std::fs::write(&out, self.mask(&dump));
            for l in results::suggestion_lines(message.as_deref().unwrap_or_default(), Some(&dump))
            {
                lines.push(self.mask(&l));
            }
            lines.push(format!("   실패 시점 화면 구조: {}", out.display()));
        }
        Some((false, lines.join("\n")))
    }

    /// 화면 구조를 읽어 (parsed, rows) 또는 오류 글 (`read_rows`).
    fn read_rows(&mut self, settle: f64) -> std::result::Result<(ParsedDump, Vec<Row>), String> {
        let (good, out) = self.dump_text(settle);
        if !good {
            return Err(tail(&out, 1500));
        }
        let parsed = ui_data::parse_dump(&out);
        self.last_dump = Some((base::unix_now(), out));
        let rows = screen_rows(&parsed);
        Ok((parsed, rows))
    }

    /// 조작 직전 화면 (`recent_rows`): 방금 읽은 화면 구조가 있으면요.
    fn recent_rows(&self) -> Option<Vec<Row>> {
        let (t, out) = self.last_dump.as_ref()?;
        if base::unix_now() - t > 15.0 {
            return None;
        }
        Some(screen_rows(&ui_data::parse_dump(out)))
    }

    /// 조작 뒤 화면 + 확인 줄 (`after_screen`). `QAKIT_AI_AUTOSCREEN=0`이면 꺼요.
    fn after_screen(
        &mut self,
        pre: Option<&[Row]>,
        verified: Option<&str>,
        field: Option<(&Json, &str)>,
    ) -> String {
        let (settle, limit) = (0.5, 120usize);
        // 방금 직접 터치의 확인 결과는 이번 한 번만 써요 (다음 XCUITest 조작에 섞이지 않게).
        let landed = self.landed.take();
        if env_is("QAKIT_AI_AUTOSCREEN", "1", "0") {
            return String::new();
        }
        let Ok((mut parsed, mut rows)) = self.read_rows(settle) else {
            return String::new();
        };
        let mut noop = false;
        if rows_same(pre, Some(&rows)) {
            std::thread::sleep(Duration::from_millis(300));
            if let Ok(again) = self.read_rows(0.1) {
                (parsed, rows) = again;
            }
            noop = rows_same(pre, Some(&rows));
        }
        let (diff, same) = match &self.seen_rows {
            Some(seen) => screen_diff(seen, &rows, 0.5),
            None => (None, 0),
        };
        let (head_line, body): (String, Vec<String>) = match &diff {
            Some(d) => (
                format!("지금 화면 — 직전에 본 화면과 달라진 줄만 (+ 새로 · - 사라짐 · ~ 바뀜, 나머지 {same}줄 그대로 · 전체는 screen):"),
                if d.is_empty() {
                    vec!["(달라진 줄 없음)".to_string()]
                } else {
                    d.clone()
                },
            ),
            None => (
                "지금 화면 (조작 뒤 자동으로 읽음):".to_string(),
                rows.iter().map(|r| r.line.clone()).collect(),
            ),
        };
        self.seen_rows = Some(rows);
        let more = if body.len() > limit {
            format!("\n...({}줄 더 — 전체는 screen)", body.len() - limit)
        } else {
            String::new()
        };
        let mut check: Vec<String> = Vec::new();
        if let Some((target, typed)) = field {
            check.push(self.field_check(&parsed, target, typed));
        }
        if let Some(v) = verified {
            check.push(format!("확인됨: {v}"));
        } else if noop {
            check.push(match landed {
                Some(true) => "확인 안 됨: 조작 전후 화면 구조가 같음 — 터치는 앱에 닿음(기기 로그). \
                     화면이 원래 안 바뀌는 자리면 괜찮고, 아니면 다른 대상·expect (같은 조작을 그대로 반복하지 않는다)"
                    .into(),
                Some(false) => "확인 안 됨: 터치가 앱에 닿지 않음(기기 로그에 전달 기록 없음) — via: xcuitest로 \
                     (같은 조작을 그대로 반복하지 않는다)"
                    .into(),
                None => "확인 안 됨: 조작 전후 화면 구조가 같음 — 눌러도 반응이 없었을 수 있음. \
                     화면이 원래 안 바뀌는 조작이면 괜찮고, 아니면 screenshot으로 보거나 다른 대상·via: xcuitest (같은 조작을 그대로 반복하지 않는다)"
                    .into(),
            });
        } else if pre.is_some() {
            let n = diff
                .as_ref()
                .map(|d| d.len().to_string())
                .unwrap_or_else(|| "여러".into());
            check.push(format!("확인됨: 화면 바뀜 ({n}줄)"));
        }
        let shown: Vec<&str> = body.iter().take(limit).map(String::as_str).collect();
        let check_text = if check.is_empty() {
            String::new()
        } else {
            let kept: Vec<&str> = check
                .iter()
                .filter(|c| !c.is_empty())
                .map(String::as_str)
                .collect();
            format!("\n\n{}", kept.join("\n"))
        };
        format!("\n\n{head_line}\n{}{more}{check_text}", shown.join("\n"))
    }

    /// type_text 뒤 칸의 값을 다시 읽어 넣은 글자와 비교 (`field_check`). 비밀값 · 비밀번호 칸은 비교하지 않아요.
    fn field_check(&self, parsed: &ParsedDump, target: &Json, typed: &str) -> String {
        if typed.contains("{secret:") || typed.is_empty() {
            return String::new();
        }
        let Ok(i) = find_element(target, parsed, false) else {
            return String::new();
        };
        let el = &parsed.elements[i];
        if el.typ == "SecureTextField" {
            return String::new();
        }
        let now = nonempty(&el.value)
            .or(nonempty(&el.label_raw))
            .unwrap_or_default()
            .to_string();
        if now == typed {
            return "확인됨: 입력칸 값이 넣은 글자와 같음".into();
        }
        if now.contains(typed) {
            return format!(
                "확인 안 됨: 입력칸 값 \"{}\" — 넣은 글자 말고 다른 글자도 있음 (지워지지 않았거나 두 번 들어감)",
                head(&now, 60)
            );
        }
        format!(
            "확인 안 됨: 입력칸 값 \"{}\" (넣은 글자 \"{}\") — 서식이 붙는 칸이면 괜찮고, 아니면 다른 칸에 들어갔을 수 있음",
            head(&now, 60),
            head(typed, 60)
        )
    }

    fn screen(
        &mut self,
        all: bool,
        query: Option<&Json>,
        under: Option<&Json>,
        max_lines: f64,
    ) -> (bool, String) {
        let (parsed, rows) = match self.read_rows(0.3) {
            Ok(v) => v,
            Err(e) => return (false, e),
        };
        let (w, h) = match parsed.screen {
            Some((w, h)) => (w.to_string(), h.to_string()),
            None => ("None".into(), "None".into()),
        };
        let mut lines = vec![format!(
            "화면 {w}x{h} pt · 요소 {}개 (#ID가 있으면 대상으로 그 ID를 쓴다)",
            parsed.elements.len()
        )];
        let base_max = if max_lines != 0.0 { max_lines } else { 300.0 };
        let max_lines = base_max.clamp(20.0, 1000.0).trunc() as usize;
        if all {
            let dump = self
                .last_dump
                .as_ref()
                .map(|d| d.1.clone())
                .unwrap_or_default();
            lines.extend(
                py::splitlines(&dump)
                    .into_iter()
                    .filter(|l| !l.is_empty() && !l.starts_with('#'))
                    .take(400)
                    .map(String::from),
            );
            return (true, lines.join("\n"));
        }
        let body: Vec<String> = if query.is_some_and(Json::truthy) || under.is_some() {
            let (picked, note) = filter_rows(&rows, &parsed, query, under);
            let Some(picked) = picked else {
                return (false, note);
            };
            lines[0].push_str(&format!(" · {note}: {}줄", picked.len()));
            picked.into_iter().map(|r| r.line).collect()
        } else {
            let body = rows.iter().map(|r| r.line.clone()).collect();
            self.seen_rows = Some(rows);
            body
        };
        lines.extend(body.iter().take(max_lines).cloned());
        if body.len() > max_lines {
            lines.push(format!(
                "...({}줄 생략 — query·under로 좁히거나 max를 늘린다)",
                body.len() - max_lines
            ));
        }
        (true, lines.join("\n"))
    }

    /// JPEG (`shot`). 폭을 안 주면 기기에 맞춰요: 태블릿(짧은 변 600pt 넘음) 1024, 폰 600.
    fn shot(&mut self, width: Option<f64>) -> Option<Vec<u8>> {
        let udid = self.udid()?;
        let width = match width.filter(|w| *w != 0.0) {
            Some(w) => w,
            None => {
                let parsed = match &self.last_dump {
                    Some((_, out)) => Some(ui_data::parse_dump(out)),
                    None => self.parsed_screen().ok(),
                };
                let wide = parsed
                    .and_then(|p| p.screen)
                    .is_some_and(|(w, h)| w.min(h) > 600);
                if wide {
                    1024.0
                } else {
                    600.0
                }
            }
        };
        let width = width.clamp(300.0, 1600.0).trunc() as u32;
        let data = if self.ws.platform == "android" {
            android::android_shot_jpeg(&udid, width)
        } else {
            build::screen_jpeg(&udid, width)
        };
        // 빈 사진은 못 찍은 것으로 봐요 (파이썬 `if not data`).
        data.filter(|d| !d.is_empty())
    }

    /// 최근 화면 구조 (`parsed_screen`). 그 뒤로 화면이 크게 바뀌었거나 5초 넘었으면 다시 읽어요.
    fn parsed_screen(&mut self) -> std::result::Result<ParsedDump, String> {
        if let Some((t, out)) = self.last_dump.clone() {
            let changed = self.ring.as_mut().and_then(|r| r.changed_since(t, 0.02));
            if changed == Some(false) && base::unix_now() - t < 5.0 {
                return Ok(ui_data::parse_dump(&out));
            }
        }
        let (good, out) = self.dump_text(0.2);
        if !good {
            return Err(tail(&out, 800));
        }
        let parsed = ui_data::parse_dump(&out);
        self.last_dump = Some((base::unix_now(), out));
        Ok(parsed)
    }

    fn touch_helper(&mut self) -> &mut Touch {
        if self.touch.is_none() {
            let udid = self.udid().unwrap_or_default();
            self.touch = Some(if self.ws.platform == "android" {
                Touch::Android(android::AndroidTouch { serial: udid })
            } else {
                Touch::Ios(Box::new(run::DirectTouch::new(&self.ws, &udid).watching()))
            });
        }
        self.touch.as_mut().unwrap()
    }

    /// 커서용 기록 (`write_touch`, 실행기와 같은 꼴의 taps.jsonl).
    fn write_touch(&self, kind: &str, rect: [i64; 4], scr: (i64, i64)) {
        let row = Json::from_pairs([
            (
                "t",
                Json::Float((base::unix_now() * 1000.0).round() / 1000.0),
            ),
            ("kind", Json::str(kind)),
            ("x", Json::int(rect[0])),
            ("y", Json::int(rect[1])),
            ("w", Json::int(rect[2])),
            ("h", Json::int(rect[3])),
            ("sw", Json::int(scr.0)),
            ("sh", Json::int(scr.1)),
        ]);
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(run::taps_path(&self.ws, false))
        {
            let _ = writeln!(f, "{}", dumps_ascii(&row));
        }
    }

    /// 대상 → 화면 구조에서 자리 → 터치 신호 (`direct_tap`). 못 하면 `None`(XCUITest로 넘겨요).
    fn direct_tap(&mut self, a: &Json) -> std::result::Result<Option<(Content, bool)>, CallError> {
        let target = arg(a, "target")?.clone();
        let Ok(parsed) = self.parsed_screen() else {
            return Ok(None);
        };
        let i = match find_element_checked(&target, &parsed, true)? {
            Ok(i) => i,
            Err(why) if why.starts_with("같은 대상이") => {
                return Ok(Some((text(format!("❌ 누르지 않음 — {why}")), true)));
            }
            Err(_) => return Ok(None),
        };
        let scr = parsed.screen.unwrap_or((0, 0));
        let els = &parsed.elements;
        if let Some(j) = covered_by(els, i, parsed.screen) {
            return Ok(Some((
                text(format!(
                    "❌ 누르지 않음 — {} 의 가운데를 {} 가 덮고 있음. 덮은 것을 먼저 닫거나, 정말 그 자리를 누르려면 via: xcuitest",
                    describe(els, i),
                    describe(els, j)
                )),
                true,
            )));
        }
        let el = els[i].clone();
        let ((x, y), rect) = center(&el, scr);
        let pre = screen_rows(&parsed);
        let cond = a.get("expect").filter(|c| c.truthy()).cloned();
        if let Some(cond) = &cond {
            let (already, _) = self.check_now(&tap_condition(cond), None);
            if already {
                return Ok(Some((
                    text(format!(
                        "❌ 누르기 전에 이미 기대 효과가 맞음 → 탭의 효과를 확인할 수 없음: {}",
                        mcp_yaml(cond)
                    )),
                    true,
                )));
            }
        }
        self.write_touch("tap", rect, scr);
        let t0 = base::unix_now();
        let started = Instant::now();
        let (good, _line) = self.touch_helper().tap(x, y);
        if !good {
            return Ok(None);
        }
        self.landed = self.touch_helper().landed();
        self.write_touch("tap-done", rect, scr);
        self.last_dump = None;
        let mut step = Json::from_pairs([("tap", target.clone())]);
        if let Some(t) = given(a, "timeout") {
            step.set("timeout", t.clone());
        }
        if let Some(c) = &cond {
            step.set("expect", c.clone());
        }
        let line_text = match &step {
            Json::Dict(items) if items.len() > 1 => mcp_yaml(&step),
            _ => format!("tap: {}", mcp_yaml(&target)),
        };
        let id = nonempty(&el.id)
            .map(|id| format!(" #{id}"))
            .unwrap_or_default();
        let place = format!("@{x:.3},{y:.3} ({}{id})", el.typ);
        if let Some(cond) = &cond {
            let wait = a
                .get("expect-timeout")
                .filter(|t| t.truthy())
                .cloned()
                .unwrap_or_else(|| Json::int(10));
            let (good, out) = self.check_now(&tap_condition(cond), Some(&wait));
            if !good {
                return Ok(Some((
                    text(format!(
                        "단계: {line_text}\n❌ 탭 뒤 기대 효과가 나타나지 않음 (직접 터치 {place}) — 탭이 무시됐거나 다른 곳에 닿았을 수 있음\n{}",
                        tail(&out, 600)
                    )),
                    true,
                )));
            }
        }
        let mut note = String::new();
        let auto = !env_is("QAKIT_AI_AUTOSCREEN", "1", "0");
        if cond.is_none() && !auto {
            if let Some(ring) = self.ring.as_mut() {
                if ring.wait_change(t0, 1.2) == Some(false) {
                    note = match self.landed {
                        Some(true) => "\nℹ️ 1초 안에 화면 변화 없음 — 터치는 앱에 닿음(기기 로그). 원래 안 바뀌는 자리면 괜찮고, 아니면 다른 대상이나 expect".into(),
                        Some(false) => "\n⚠️ 터치가 앱에 닿지 않음(기기 로그에 전달 기록 없음) — 같은 탭을 반복하지 말고 via: xcuitest".into(),
                        None => "\n⚠️ 1초 안에 화면 변화 없음 — 직접 터치가 무시됐을 수 있음 (화면이 원래 안 바뀌는 탭이면 괜찮음. 확실히 하려면 expect를 주거나 via: xcuitest)".into(),
                    };
                }
            }
        }
        save::do_log_write(
            &self.ws,
            Json::from_pairs([("step", Json::str(&line_text))]),
            false,
        );
        let took = started.elapsed().as_millis();
        let verified = cond.as_ref().map(|_| "expect 맞음");
        let after = self.after_screen(Some(&pre), verified, None);
        Ok(Some((
            text(format!(
                "단계: {line_text}\n✅ 직접 터치 {place} {took}ms{note}{after}"
            )),
            false,
        )))
    }

    /// long_press · drag · tap_point 직접 터치 (`direct_gesture`). long_press · drag는 시나리오 단계로 기록해요.
    fn direct_gesture(&mut self, name: &str, a: &Json) -> CallResult {
        let parsed = match self.parsed_screen() {
            Ok(p) => p,
            Err(e) => return Ok((text(e), true)),
        };
        let none_subscript =
            || CallError::Internal("TypeError: 'NoneType' object is not subscriptable".into());
        let num = |v: &Json| {
            v.as_f64().ok_or_else(|| {
                CallError::Internal(format!(
                    "ValueError: could not convert string to float: {}",
                    v.py_repr()
                ))
            })
        };
        let at = |target: &Json| -> std::result::Result<((f64, f64), [f64; 4]), String> {
            let i = find_element(target, &parsed, false)?;
            let ((x, y), r) = center(&parsed.elements[i], parsed.screen.unwrap_or((1, 1)));
            Ok(((x, y), r.map(|v| v as f64)))
        };
        let (cmd, rect, end_point) = match name {
            "tap_point" => {
                let ax = num(arg(a, "x")?)?;
                let (sw, sh) = parsed.screen.ok_or_else(none_subscript)?;
                let ay = num(arg(a, "y")?)?;
                let (x, y) = (ax / sw as f64, ay / sh as f64);
                (
                    format!("tap {x:.4} {y:.4} 60"),
                    [ax - 1.0, ay - 1.0, 2.0, 2.0],
                    None,
                )
            }
            "long_press" => {
                let (p, rect) = match at(arg(a, "target")?) {
                    Ok(v) => v,
                    Err(why) => return Ok((text(format!("대상을 찾지 못함: {why}")), true)),
                };
                let secs = a
                    .get("seconds")
                    .filter(|s| s.truthy())
                    .and_then(Json::as_f64)
                    .unwrap_or(1.0);
                (format!("press {:.4} {:.4} {secs:.2}", p.0, p.1), rect, None)
            }
            _ => {
                let (p, rect) = match at(arg(a, "from")?) {
                    Ok(v) => v,
                    Err(why) => return Ok((text(format!("시작 대상을 찾지 못함: {why}")), true)),
                };
                let q = if let Some(to) = given(a, "to") {
                    match at(to) {
                        Ok((q, _)) => q,
                        Err(why) => return Ok((text(format!("끝 대상을 찾지 못함: {why}")), true)),
                    }
                } else {
                    let d = a
                        .get("distance")
                        .filter(|s| s.truthy())
                        .and_then(Json::as_f64)
                        .unwrap_or(0.3);
                    let dir = a
                        .get("dir")
                        .filter(|s| s.truthy())
                        .map(Json::py_str)
                        .unwrap_or_else(|| "up".into());
                    let (dx, dy) = match dir.as_str() {
                        "up" => (0.0, -d),
                        "down" => (0.0, d),
                        "left" => (-d, 0.0),
                        "right" => (d, 0.0),
                        other => return Err(CallError::Missing(other.to_string())),
                    };
                    ((p.0 + dx).clamp(0.02, 0.98), (p.1 + dy).clamp(0.02, 0.98))
                };
                let secs = a
                    .get("seconds")
                    .filter(|s| s.truthy())
                    .and_then(Json::as_f64)
                    .unwrap_or(0.5);
                (
                    format!(
                        "swipe {:.4} {:.4} {:.4} {:.4} {secs:.2}",
                        p.0, p.1, q.0, q.1
                    ),
                    rect,
                    Some(q),
                )
            }
        };
        let (sw, sh) = parsed.screen.ok_or_else(none_subscript)?;
        let pre = screen_rows(&parsed);
        let kind = match name {
            "tap_point" => "tap",
            "long_press" => "press",
            _ => "drag",
        };
        let start = (
            (rect[0] + rect[2] / 2.0) / sw as f64,
            (rect[1] + rect[3] / 2.0) / sh as f64,
        );
        save::touch_mark(&self.ws, kind, start.0, start.1);
        let (good, line) = self.touch_helper().send(&cmd);
        self.landed = self.touch_helper().landed();
        match end_point {
            Some(q) => save::touch_mark(&self.ws, "drag-done", q.0, q.1),
            None => save::touch_mark(&self.ws, &format!("{kind}-done"), start.0, start.1),
        }
        self.last_dump = None;
        if !good {
            return Ok((text(format!("직접 터치 실패: {line}")), true));
        }
        if name == "tap_point" {
            let after = self.after_screen(Some(&pre), None, None);
            return Ok((
                text(format!(
                    "직접 터치: tap_point {} → {line} (좌표라 기록하지 않음 — 시나리오로 옮길 수 없음){after}",
                    mcp_yaml(a)
                )),
                false,
            ));
        }
        let step = gesture_step(name, a)?;
        save::do_log_write(
            &self.ws,
            Json::from_pairs([("step", Json::str(&step))]),
            false,
        );
        let after = self.after_screen(Some(&pre), None, None);
        Ok((
            text(format!("단계: {step}\n✅ 직접 터치 → {line}{after}")),
            false,
        ))
    }

    /// 도구 하나 → (content 목록, 오류인가) (`call`). 실패에는 오류 코드와 다음에 할 일을 붙여요.
    pub fn call(&mut self, name: &str, a: &Json) -> CallResult {
        let (mut content, err) = self.call_inner(name, a)?;
        if err {
            if let Some(Json::Dict(items)) = content.last_mut() {
                let is_text = items
                    .iter()
                    .any(|(k, v)| k == "type" && v.as_str() == Some("text"));
                if let Some((_, Json::Str(t))) = items.iter_mut().find(|(k, _)| k == "text") {
                    if is_text && !t.contains("오류 코드:") {
                        let code = failure_code(t);
                        t.push('\n');
                        t.push_str(&code);
                    }
                }
            }
        }
        Ok((content, err))
    }

    fn call_inner(&mut self, name: &str, a: &Json) -> CallResult {
        if name == "tap_point" && !self.direct {
            return Ok((text("tap_point는 직접 터치 모드(AI QA)에서만"), true));
        }
        if self.ring.is_none()
            && MCP_ACTIONS.contains(&name)
            && !env_is("QAKIT_AI_VIDEO", "1", "0")
            && self.ws.platform != "android"
        {
            if let Some(udid) = self.udid() {
                let mut ring = FrameRing::new(&udid);
                ring.start();
                self.ring = Some(ring);
            }
        }
        match name {
            "get_testing_guide" => return Ok((text(MCP_GUIDE), false)),
            "launch" => {
                let (good, out) = self.do_step("launch");
                return Ok((text(out), !good));
            }
            "screen" => {
                let max = a
                    .get("max")
                    .filter(|m| m.truthy())
                    .and_then(Json::as_f64)
                    .unwrap_or(300.0);
                let (good, out) = self.screen(
                    a.get("all").is_some_and(Json::truthy),
                    a.get("query").filter(|q| !matches!(q, Json::Null)),
                    given(a, "under"),
                    max,
                );
                return Ok((text(out), !good));
            }
            "screenshot" => {
                let width = a.get("width").filter(|w| w.truthy()).and_then(Json::as_f64);
                let Some(data) = self.shot(width) else {
                    return Ok((
                        text("사진을 찍지 못함 (시뮬레이터만, 켜져 있어야 함)"),
                        true,
                    ));
                };
                return Ok((
                    vec![Json::from_pairs([
                        ("type", Json::str("image")),
                        ("data", Json::str(base64_encode(&data))),
                        ("mimeType", Json::str("image/jpeg")),
                    ])],
                    false,
                ));
            }
            _ => {}
        }
        if matches!(name, "long_press" | "drag" | "tap_point") && self.direct {
            return self.direct_gesture(name, a);
        }
        if matches!(name, "long_press" | "drag") {
            let line = gesture_step(name, a)?;
            let pre = self.recent_rows();
            let (good, out) = self.do_step(&line);
            let after = if good {
                self.after_screen(pre.as_deref(), None, None)
            } else {
                String::new()
            };
            return Ok((text(format!("단계: {line}\n{out}{after}")), !good));
        }
        if name == "tap" && self.direct && a.get("via").and_then(Json::as_str) != Some("xcuitest") {
            if let Some(res) = self.direct_tap(a)? {
                return Ok(res);
            }
        }
        if name == "tap" {
            let target = arg(a, "target")?.clone();
            if !(target.is_dict() && target.get("index").is_some()) {
                // 같은 대상이 여럿이면 실행기가 첫째를 누르므로 먼저 알려 줘요.
                if let Ok(parsed) = self.parsed_screen() {
                    if let Ok(Err(why)) = find_element_checked(&target, &parsed, true) {
                        if why.starts_with("같은 대상이") {
                            return Ok((text(format!("❌ 누르지 않음 — {why}")), true));
                        }
                    }
                }
            }
        }
        if name == "step" && a.get("steps").is_some_and(Json::truthy) {
            let items: Vec<String> = match a.get("steps").unwrap() {
                Json::List(items) => items.iter().map(Json::py_str).collect(),
                Json::Str(s) => s.chars().map(String::from).collect(),
                Json::Dict(items) => items.iter().map(|(k, _)| k.clone()).collect(),
                other => vec![other.py_str()],
            };
            let lines: Vec<String> = items
                .iter()
                .map(|x| py::strip(x).to_string())
                .filter(|x| !x.is_empty())
                .collect();
            let pre = self.recent_rows();
            let mut outs = Vec::new();
            for (k, line) in lines.iter().enumerate() {
                let (good, out) = self.do_step(line);
                outs.push(format!("{}. {line}\n{}", k + 1, tail(py::strip(&out), 800)));
                if !good {
                    let rest = if k + 1 < lines.len() {
                        format!("\n(남은 {}단계는 하지 않음)", lines.len() - k - 1)
                    } else {
                        String::new()
                    };
                    let after = self.after_screen(None, None, None);
                    return Ok((text(format!("{}{rest}{after}", outs.join("\n"))), true));
                }
            }
            let after = self.after_screen(pre.as_deref(), None, None);
            return Ok((text(format!("{}{after}", outs.join("\n"))), false));
        }
        if name == "logs" {
            if self.ws.platform != "android" {
                return Ok((
                    text("logs는 지금 안드로이드만 (iOS는 qakit 실행 결과의 로그를 보세요)"),
                    true,
                ));
            }
            let or = |k: &str, d: &str| {
                a.get(k)
                    .filter(|v| v.truthy())
                    .map(Json::py_str)
                    .unwrap_or_else(|| d.into())
            };
            let mut args: Vec<String> = vec![
                "android".into(),
                "logs".into(),
                "--since".into(),
                or("since", "5m"),
                "--level".into(),
                or("level", "W"),
                "-n".into(),
                "200".into(),
            ];
            if let Some(g) = a.get("grep").filter(|g| g.truthy()) {
                args.push("--grep".into());
                args.push(g.py_str());
            }
            if a.get("crash").is_some_and(Json::truthy) {
                args.push("--crash".into());
            }
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let (code, out) = self.qakit(&refs, 60);
            let out = tail(&out, 8000);
            return Ok((
                text(if out.is_empty() {
                    "로그 없음".into()
                } else {
                    out
                }),
                code != 0,
            ));
        }
        if matches!(
            name,
            "tap" | "type_text" | "swipe" | "wait_for" | "expect" | "step"
        ) {
            let line = match name {
                "tap" => {
                    let target = arg(a, "target")?.clone();
                    let mut step = Json::from_pairs([("tap", target.clone())]);
                    if let Some(t) = given(a, "timeout") {
                        step.set("timeout", t.clone());
                    }
                    if let Some(e) = a.get("expect").filter(|e| e.truthy()) {
                        step.set("expect", e.clone());
                    }
                    match &step {
                        Json::Dict(items) if items.len() > 1 => mcp_yaml(&step),
                        _ => format!("tap: {}", mcp_yaml(&target)),
                    }
                }
                "type_text" => {
                    let spec = Json::from_pairs([
                        ("into", arg(a, "into")?.clone()),
                        ("text", arg(a, "text")?.clone()),
                    ]);
                    format!("type: {}", mcp_yaml(&spec))
                }
                "swipe" => {
                    let spec = Json::from_pairs([
                        ("on", arg(a, "on")?.clone()),
                        ("dir", arg(a, "dir")?.clone()),
                    ]);
                    format!("swipe: {}", mcp_yaml(&spec))
                }
                "wait_for" => {
                    let spec = Json::from_pairs([
                        ("for", arg(a, "target")?.clone()),
                        (
                            "timeout",
                            a.get("timeout")
                                .filter(|t| t.truthy())
                                .cloned()
                                .unwrap_or_else(|| Json::int(10)),
                        ),
                    ]);
                    format!("wait: {}", mcp_yaml(&spec))
                }
                "expect" => format!("expect: {}", mcp_yaml(arg(a, "condition")?)),
                _ => py::strip(&arg(a, "yaml")?.py_str()).to_string(),
            };
            let pre = if matches!(name, "tap" | "swipe" | "step") {
                self.recent_rows()
            } else {
                None
            };
            let (good, out) = self.do_step(&line);
            let more = if good && matches!(name, "tap" | "swipe" | "step") {
                let verified = (name == "tap" && a.get("expect").is_some_and(Json::truthy))
                    .then_some("expect 맞음");
                self.after_screen(pre.as_deref(), verified, None)
            } else if good && name == "type_text" {
                let into = arg(a, "into")?.clone();
                let typed = arg(a, "text")?.py_str();
                self.after_screen(None, None, Some((&into, &typed)))
            } else if good {
                "\n확인됨: 조건 맞음".into()
            } else {
                String::new()
            };
            return Ok((text(format!("단계: {line}\n{out}{more}")), !good));
        }
        match name {
            "recorded_steps" => {
                let (steps, from_launch) = save::do_log_read(&self.ws);
                let head_text = if from_launch {
                    "launch 이후"
                } else {
                    "launch 기록 없음 (앞 상태에 기대는 단계가 섞였을 수 있음 — launch부터 다시)"
                };
                let list: Vec<String> = steps.iter().map(|s| format!("- {s}")).collect();
                Ok((
                    text(format!(
                        "{head_text} {}단계\n{}",
                        steps.len(),
                        list.join("\n")
                    )),
                    false,
                ))
            }
            "list_scenarios" => {
                let rows: Vec<String> = ui_data::ui_scenarios(&self.ws)
                    .iter()
                    .map(|s| {
                        let mut row = format!("{} — {}", s.name, s.title);
                        if !s.tags.is_empty() {
                            let tags: Vec<String> = s.tags.iter().map(Json::py_str).collect();
                            row.push_str(&format!(" [{}]", tags.join(", ")));
                        }
                        if !s.recent.is_empty() {
                            let skip = s.recent.len().saturating_sub(5);
                            let marks: String = s.recent[skip..]
                                .iter()
                                .map(|r| match r.as_str() {
                                    "pass" => '✓',
                                    "fail" => '✗',
                                    _ => '·',
                                })
                                .collect();
                            row.push_str(&format!(" 최근: {marks}"));
                        }
                        row
                    })
                    .collect();
                Ok((
                    text(format!("시나리오 {}개\n{}", rows.len(), rows.join("\n"))),
                    false,
                ))
            }
            "find_ids" => {
                let term = a
                    .get("query")
                    .filter(|q| q.truthy())
                    .map(Json::py_str)
                    .unwrap_or_default()
                    .to_lowercase();
                let ids: Vec<String> = run::known_ids(&self.ws)
                    .map_err(|f| CallError::Internal(format!("SystemExit: {}", f.msg)))?
                    .into_iter()
                    .collect();
                let hits: Vec<&String> = ids
                    .iter()
                    .filter(|i| i.to_lowercase().contains(&term))
                    .collect();
                let shown: Vec<&str> = hits.iter().take(60).map(|s| s.as_str()).collect();
                let more = if hits.len() > 60 {
                    format!("\n…({}개 더)", hits.len() - 60)
                } else {
                    String::new()
                };
                Ok((
                    text(format!(
                        "앱 ID {}개 중 '{term}' {}개\n{}{more}",
                        ids.len(),
                        hits.len(),
                        shown.join("\n")
                    )),
                    false,
                ))
            }
            "list_common_steps" => {
                let rows: Vec<String> = common_step_files(&self.ws.root)
                    .iter()
                    .map(|(name, f)| {
                        let head_map = read_head(f);
                        let mut row = format!(
                            "{name} — {}",
                            head_map.get("name").map(Json::py_str).unwrap_or_default()
                        );
                        if let Some(start) = head_map.get("start").filter(|s| s.truthy()) {
                            row.push_str(&format!(" (끝나면: {})", start.dumps(None)));
                        }
                        row
                    })
                    .collect();
                Ok((
                    text(format!(
                        "공통 단계 {}개 (step 도구로 \"use: <이름>\")\n{}",
                        rows.len(),
                        rows.join("\n")
                    )),
                    false,
                ))
            }
            "read_scenario" => {
                let folder = if a.get("kind").and_then(Json::as_str) == Some("step") {
                    "steps"
                } else {
                    "scenarios"
                };
                let raw = arg(a, "name")?.py_str();
                let nm = raw.strip_suffix(".qa.yml").unwrap_or(&raw).to_string();
                let f = self.ws.root.join(folder).join(format!("{nm}.qa.yml"));
                static NAME: OnceLock<Regex> = OnceLock::new();
                let re = NAME.get_or_init(|| Regex::new(r"\A[A-Za-z0-9가-힣_.\-]+\z").unwrap());
                if !re.is_match(&nm) || !f.exists() {
                    return Ok((text(format!("{folder}/{nm}.qa.yml 없음")), true));
                }
                let body = py::read_text(&f).unwrap_or_default();
                Ok((text(head(&self.mask(&body), 6000)), false))
            }
            "run_scenario" => {
                let nm = arg(a, "name")?.py_str();
                let mut args = vec!["run", nm.as_str(), "--serve"];
                if a.get("reuse_app").is_some_and(Json::truthy) {
                    args.push("--reuse-app");
                }
                let (code, out) = self.qakit(&args, 900);
                Ok((text(tail(&out, 6000)), code != 0))
            }
            "save_scenario" => self.save_scenario(a),
            "save_common_step" => self.save_common_step(a),
            "propose_fix" => self.propose_fix(a),
            "report_issue" => self.report_issue(a),
            _ => Ok((text(format!("모르는 도구: {name}")), true)),
        }
    }

    fn save_scenario(&mut self, a: &Json) -> CallResult {
        let nm = arg(a, "name")?.py_str();
        static NAME: OnceLock<Regex> = OnceLock::new();
        let re = NAME.get_or_init(|| Regex::new(r"\A[a-z0-9][a-z0-9\-]*\z").unwrap());
        if !re.is_match(&nm) {
            return Ok((
                text("이름은 영문 소문자·숫자·- 만 (예: login-03-empty-password)"),
                true,
            ));
        }
        let mut args: Vec<String> = vec![
            "do".into(),
            "save".into(),
            nm.clone(),
            "--title".into(),
            arg(a, "title")?.py_str(),
        ];
        if let Some(Json::List(tags)) = a.get("tags") {
            for t in tags {
                args.push("--tag".into());
                args.push(t.py_str());
            }
        }
        if let Some(s) = a.get("start").filter(|s| s.truthy()) {
            args.push("--start".into());
            args.push(s.py_str());
        }
        if a.get("overwrite").is_some_and(Json::truthy) {
            args.push("--force".into());
        }
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, out) = self.qakit(&refs, 180);
        if code != 0 {
            return Ok((text(tail(&out, 3000)), true));
        }
        let (code, run_out) = self.qakit(&["run", &nm, "--serve"], 900);
        if code == 0 {
            return Ok((
                text(format!(
                    "scenarios/{nm}.qa.yml 저장 — 새로 켠 앱에서 재생 통과\n{}",
                    tail(&out, 1500)
                )),
                false,
            ));
        }
        let src = self.ws.root.join("scenarios").join(format!("{nm}.qa.yml"));
        let dst = self
            .ws
            .root
            .join(".qakit")
            .join("drafts")
            .join(format!("{nm}.qa.yml"));
        if let Some(parent) = dst.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if src.exists() {
            if std::fs::rename(&src, &dst).is_err() {
                let _ = std::fs::copy(&src, &dst);
                let _ = std::fs::remove_file(&src);
            }
            build::update_readme(&self.ws, true);
        }
        let rel = dst
            .strip_prefix(&self.ws.root)
            .unwrap_or(&dst)
            .display()
            .to_string();
        Ok((
            text(format!(
                "재생 실패 → 저장하지 않고 {rel}로 옮김. 고친 뒤 launch부터 다시 기록하세요.\n{}",
                tail(&run_out, 4000)
            )),
            true,
        ))
    }

    /// 기록된 단계 → 공통 단계 `steps/<이름>.qa.yml`. 새로 켠 앱에서 `use: <이름>`만 있는 확인용 초안을
    /// 재생해 통과해야 남겨요 (실패하면 전 파일로 되돌려요).
    fn save_common_step(&mut self, a: &Json) -> CallResult {
        let nm = arg(a, "name")?.py_str();
        static NAME: OnceLock<Regex> = OnceLock::new();
        let re = NAME.get_or_init(|| Regex::new(r"\A[a-z0-9][a-z0-9\-]*\z").unwrap());
        if !re.is_match(&nm) {
            return Ok((text("이름은 영문 소문자·숫자·- 만 (예: login-done)"), true));
        }
        let title = arg(a, "title")?.py_str();
        let f = self.ws.root.join("steps").join(format!("{nm}.qa.yml"));
        let before = py::read_text(&f).ok();
        if before.is_some() && !a.get("overwrite").is_some_and(Json::truthy) {
            return Ok((
                text(format!(
                    "steps/{nm}.qa.yml이 이미 있음 — 덮어쓰려면 overwrite: true"
                )),
                true,
            ));
        }
        let desc = format!("AI가 기록에서 만든 공통 단계 — 시나리오에서 use: {nm}");
        let head_info = save::ScenarioHead {
            title: Some(&title),
            description: Some(&desc),
            tags: &[],
            start: None,
        };
        let built = match save::build_scenario_text(&self.ws, &nm, &head_info, None) {
            Ok(t) => t,
            Err(e) => return Ok((text(e), true)),
        };
        if !built.from_launch {
            return Ok((
                text("launch부터 밟은 기록이 아님 — launch로 시작해 이 앞부분을 다시 밟은 뒤 저장하세요"),
                true,
            ));
        }
        if let Some(parent) = f.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = std::fs::write(&f, &built.text) {
            return Ok((text(format!("저장 실패: {e}")), true));
        }
        // 확인: use: <이름>만 있는 초안을 새로 켠 앱에서 재생
        let check = crate::ui_data::draft_path(&self.ws, &format!("{nm}--step-check"));
        if let Some(parent) = check.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(
            &check,
            format!("name: 공통 단계 확인 ({nm})\nsteps:\n  - use: {nm}\n"),
        );
        let path = check.display().to_string();
        let (code, run_out) = self.qakit(&["run", &path, "--serve"], 900);
        let _ = std::fs::remove_file(&check);
        if code == 0 {
            return Ok((
                text(format!(
                    "steps/{nm}.qa.yml 저장 ({}단계) — 새로 켠 앱에서 use: {nm} 재생 통과. 시나리오에서는 맨 앞에 use: {nm}",
                    built.steps
                )),
                false,
            ));
        }
        match &before {
            Some(old) => {
                let _ = std::fs::write(&f, old);
            }
            None => {
                let _ = std::fs::remove_file(&f);
            }
        }
        Ok((
            text(format!(
                "재생 실패 → 저장하지 않음 (steps/{nm}.qa.yml 그대로).\n{}",
                tail(&run_out, 4000)
            )),
            true,
        ))
    }

    /// 실패하던 시나리오를 고친 초안 (`.qakit/drafts/<이름>.qa.yml`): 기록된 단계로 쓰고 새로 켠 앱에서 재생해요.
    /// 원래 시나리오는 건드리지 않아요 — 사람이 앱(결과 상세)에서 비교하고 재생 확인 뒤 게시해요.
    /// 무엇을 바꿨는지는 옆 `<이름>.fix.json`에 남겨요.
    fn propose_fix(&mut self, a: &Json) -> CallResult {
        let nm = arg(a, "name")?.py_str();
        let changes = arg(a, "changes")?.py_str();
        let orig = self.ws.root.join("scenarios").join(format!("{nm}.qa.yml"));
        if !save::scenario_name_ok(&nm) || !orig.exists() {
            return Ok((
                text(format!(
                    "scenarios/{nm}.qa.yml 없음 — 고칠 시나리오 이름을 주세요"
                )),
                true,
            ));
        }
        let head_map = read_head(&orig);
        let title = head_map
            .get("name")
            .filter(|n| n.truthy())
            .map(Json::py_str);
        let tags: Vec<String> = match head_map.get("tags") {
            Some(Json::List(items)) => items.iter().map(Json::py_str).collect(),
            Some(t) if t.truthy() => vec![t.py_str()],
            _ => Vec::new(),
        };
        // 원래 설명 주석(이름 줄 아래 # 줄)은 그대로 둬요.
        let desc: Vec<String> = py::read_text(&orig)
            .map(|t| {
                py::splitlines(&t)
                    .into_iter()
                    .skip(1)
                    .take_while(|l| l.starts_with('#'))
                    .map(|l| py::strip(l.trim_start_matches(['#', ' '])).to_string())
                    .collect()
            })
            .unwrap_or_default();
        let req = crate::ui_data::DraftRequest {
            name: nm.clone(),
            title,
            description: (!desc.is_empty()).then(|| desc.join("\n")),
            tags,
            start: a.get("start").filter(|s| s.truthy()).map(Json::py_str),
            ai_session: None,
        };
        let draft = match crate::ui_data::make_draft(&self.ws, &req) {
            Ok(d) => d,
            Err(e) => return Ok((text(e), true)),
        };
        if !draft.get("fromLaunch").is_some_and(Json::truthy) {
            return Ok((
                text(
                    "launch부터 밟은 기록이 아님 — launch로 시작해 고친 경로를 다시 밟은 뒤 쓰세요",
                ),
                true,
            ));
        }
        let f = crate::ui_data::draft_path(&self.ws, &nm);
        // 원래 설명이 없었으면 기록 초안의 안내 주석("무엇을 확인하는지 바꿔 쓰고…")을 빼요 — 고친 것은 새 초안이 아니에요.
        if desc.is_empty() {
            if let Ok(t) = py::read_text(&f) {
                let kept: Vec<&str> = py::splitlines(&t)
                    .into_iter()
                    .filter(|l| !(l.starts_with("# (") && l.contains("만든 초안")))
                    .collect();
                let _ = std::fs::write(&f, format!("{}\n", kept.join("\n")));
            }
        }
        let path = f.display().to_string();
        let (code, run_out) = self.qakit(&["run", &path, "--serve"], 900);
        let passed = code == 0;
        let meta = Json::from_pairs([
            ("changes", Json::str(&changes)),
            ("passed", Json::Bool(passed)),
            ("at", Json::str(base::iso_now())),
            (
                "session",
                // AI 세션 폴더 (AI가 부를 때만 — 사람이 결과 상세에서 그 보고서로 갈 수 있게)
                Json::opt_str(
                    std::env::var("QAKIT_AI_DIR")
                        .ok()
                        .and_then(|d| crate::build::results_rel(&self.ws, Path::new(&d))),
                ),
            ),
        ]);
        let _ = std::fs::write(
            f.with_extension("").with_extension("fix.json"),
            meta.dumps(None),
        );
        let rel = format!(".qakit/drafts/{nm}.qa.yml");
        if passed {
            Ok((
                text(format!(
                    "{rel}에 고친 초안 — 새로 켠 앱에서 재생 통과. 원래 시나리오는 그대로이고, 사람이 결과 상세에서 비교해 게시합니다."
                )),
                false,
            ))
        } else {
            Ok((
                text(format!(
                    "{rel}에 고친 초안을 썼지만 재생 실패 — 고쳐서 launch부터 다시 밟고 propose_fix를 다시 부르세요.\n{}",
                    tail(&run_out, 4000)
                )),
                true,
            ))
        }
    }

    fn report_issue(&mut self, a: &Json) -> CallResult {
        if !a.get("reproduced").is_some_and(Json::truthy) {
            return Ok((
                text(
                    "먼저 launch부터 같은 단계로 한 번 더 재현한 뒤 reproduced: true로 보고하세요.",
                ),
                true,
            ));
        }
        let d = self.session_dir();
        self.issues += 1;
        let n = self.issues;
        let shot = self.shot(Some(600.0));
        let shot_name = format!("issue-{n}.jpg");
        if let Some(data) = &shot {
            let _ = std::fs::write(d.join(&shot_name), data);
        }
        let video_name = format!("issue-{n}.mp4");
        let video_len = self
            .ring
            .as_ref()
            .and_then(|r| r.save(&d.join(&video_name)));
        let title = arg(a, "title")?.py_str();
        let severity = arg(a, "severity")?.py_str();
        let steps: Vec<String> = match arg(a, "steps")? {
            Json::List(items) => items.iter().map(Json::py_str).collect(),
            Json::Str(s) => s.chars().map(String::from).collect(),
            Json::Dict(items) => items.iter().map(|(k, _)| k.clone()).collect(),
            other => {
                return Err(CallError::Internal(format!(
                    "TypeError: '{}' object is not iterable",
                    match other {
                        Json::Null => "NoneType",
                        Json::Bool(_) => "bool",
                        Json::Int(_) => "int",
                        _ => "float",
                    }
                )))
            }
        };
        let expected = arg(a, "expected")?.py_str();
        let actual = arg(a, "actual")?.py_str();
        let mut md = vec![
            format!("## {n}. {title} ({severity})"),
            String::new(),
            "재현 단계:".into(),
        ];
        md.extend(steps.iter().map(|s| format!("1. `{s}`")));
        md.push(String::new());
        md.push(format!("- 기대: {expected}"));
        md.push(format!("- 실제: {actual}"));
        if shot.is_some() {
            md.push(format!("- 사진: ![{shot_name}]({shot_name})"));
        }
        if let Some(len) = video_len {
            md.push(format!(
                "- 영상 (보고 직전 {}초): [{video_name}]({video_name})",
                py::float_repr(len)
            ));
        }
        md.push(String::new());
        append(
            &d.join("issues.md"),
            &format!("{}\n", self.mask(&md.join("\n"))),
        );
        let mut row = a.clone();
        row.set("n", Json::int(n as i64));
        row.set(
            "screenshot",
            if shot.is_some() {
                Json::str(&shot_name)
            } else {
                Json::Null
            },
        );
        row.set(
            "video",
            if video_len.is_some() {
                Json::str(&video_name)
            } else {
                Json::Null
            },
        );
        append(
            &d.join("issues.jsonl"),
            &format!("{}\n", self.mask(&row.dumps(None))),
        );
        let rel = build::results_rel(&self.ws, &d).unwrap_or_else(|| "None".into());
        let mut out = format!("문제 {n} 기록: {rel}/issues.md");
        if shot.is_some() {
            out.push_str(&format!(" (사진 {shot_name})"));
        }
        if let Some(len) = video_len {
            out.push_str(&format!(" (영상 {}초)", py::float_repr(len)));
        }
        Ok((text(out), false))
    }
}

fn append(path: &Path, text: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = f.write_all(text.as_bytes());
    }
}

/// `results/ai/<시각>` 이름 (`datetime.now().strftime("%Y-%m-%d_%H-%M-%S")`).
fn save_stamp() -> String {
    let (y, mo, d, h, mi, s) = base::local_now();
    format!("{y:04}-{mo:02}-{d:02}_{h:02}-{mi:02}-{s:02}")
}

/// `steps/*.qa.yml` (이름 차례) → (이름, 경로).
pub fn common_step_files(root: &Path) -> Vec<(String, PathBuf)> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(root.join("steps"))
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
    files
        .into_iter()
        .map(|f| {
            let name = f.file_name().unwrap().to_string_lossy().into_owned();
            (name[..name.len() - ".qa.yml".len()].to_string(), f)
        })
        .collect()
}

/// 시나리오 파일 머리 (`scenario_tools.parse_yaml(...) or {}`). 못 읽으면 빈 사전이에요.
pub fn read_head(f: &Path) -> Json {
    py::read_text(f)
        .ok()
        .and_then(|t| scenario::parse_yaml(&t).ok())
        .filter(|v| v.truthy() && v.is_dict())
        .unwrap_or_else(Json::dict)
}

// ─────────────────────────────── 서버 ───────────────────────────────

/// `qakit mcp` 인자.
pub struct McpArgs {
    pub workspace: Option<String>,
    pub action: String,
    pub claude: bool,
    pub codex: bool,
}

pub fn cmd_mcp(args: &McpArgs) -> Result<()> {
    if args.action == "install" {
        let ws = base::find_workspace(args.workspace.as_deref())?;
        return mcp_install(&ws, args.claude, args.codex);
    }
    // 프로토콜 밖 출력(안내 문구 등)이 stdout에 섞이지 않게요.
    base::set_info_to_stderr(true);
    let ws = base::find_workspace(args.workspace.as_deref())?;
    let mut session = McpSession::new(ws);
    let tools = mcp_tools(session.direct);
    let stdout = std::io::stdout();
    let mut send = |msg: Json| {
        let mut out = stdout.lock();
        let _ = writeln!(out, "{}", msg.dumps(None));
        let _ = out.flush();
    };
    let stdin = std::io::stdin();
    mcp_loop(&mut session, &tools, stdin.lock(), &mut send);
    if let Some(ring) = session.ring.as_mut() {
        ring.stop();
    }
    // 직접 터치가 띄운 터치 확인 줄기(`log stream`)도 끝내요 — AI 도구가 stdin을 닫아 정상 종료할 때 남지 않게.
    crate::landing::stop_all();
    Ok(())
}

fn rpc_error(id: Json, code: i64, message: impl Into<String>) -> Json {
    Json::from_pairs([
        ("jsonrpc", Json::str("2.0")),
        ("id", id),
        (
            "error",
            Json::from_pairs([("code", Json::int(code)), ("message", Json::str(message))]),
        ),
    ])
}

/// JSON-RPC 줄을 읽어 답해요 (`mcp_loop`): initialize · ping · tools/list · tools/call. 알림(id 없음)은 넘겨요.
pub fn mcp_loop(
    session: &mut McpSession,
    tools: &Json,
    input: impl BufRead,
    send: &mut dyn FnMut(Json),
) {
    for raw in input.split(b'\n') {
        let Ok(raw) = raw else {
            break;
        };
        let raw = String::from_utf8_lossy(&raw).into_owned();
        let raw = py::strip(&raw);
        if raw.is_empty() {
            continue;
        }
        let Some(msg) = Json::loads(raw) else {
            send(rpc_error(Json::Null, -32700, "parse error"));
            continue;
        };
        let mid = msg.get("id").cloned().unwrap_or(Json::Null);
        if matches!(mid, Json::Null) {
            continue;
        }
        let method = msg.get("method").cloned().unwrap_or(Json::Null);
        let params = msg
            .get("params")
            .filter(|p| p.truthy())
            .cloned()
            .unwrap_or_else(Json::dict);
        let result = match method.as_str() {
            Some("initialize") => {
                let want = params.get("protocolVersion").and_then(Json::as_str);
                session.client = params
                    .get("clientInfo")
                    .filter(|c| c.truthy())
                    .and_then(|c| c.get("name"))
                    .cloned()
                    .unwrap_or(Json::Null);
                let version = want
                    .filter(|w| MCP_PROTOCOLS.contains(w))
                    .unwrap_or(MCP_PROTOCOLS[0]);
                Ok(Json::from_pairs([
                    ("protocolVersion", Json::str(version)),
                    ("capabilities", Json::from_pairs([("tools", Json::dict())])),
                    (
                        "serverInfo",
                        Json::from_pairs([
                            ("name", Json::str("qakit")),
                            ("version", Json::str(build::kit_version())),
                        ]),
                    ),
                    ("instructions", Json::str(MCP_INSTRUCTIONS)),
                ]))
            }
            Some("ping") => Ok(Json::dict()),
            Some("tools/list") => Ok(Json::from_pairs([("tools", tools.clone())])),
            Some("tools/call") => tools_call(session, &params),
            _ => {
                send(rpc_error(
                    mid,
                    -32601,
                    format!("없는 메서드: {}", method.py_str()),
                ));
                continue;
            }
        };
        match result {
            Ok(result) => send(Json::from_pairs([
                ("jsonrpc", Json::str("2.0")),
                ("id", mid),
                ("result", result),
            ])),
            Err(message) => send(rpc_error(mid, -32603, message)),
        }
    }
}

fn tools_call(session: &mut McpSession, params: &Json) -> std::result::Result<Json, String> {
    let name = params.get("name").cloned().unwrap_or(Json::Null);
    let mut a = params
        .get("arguments")
        .filter(|a| a.truthy() && a.is_dict())
        .cloned()
        .unwrap_or_else(Json::dict);
    let why = a.remove("why");
    let started = Instant::now();
    session.now(Some((&name, &a)));
    let called = session.call(&name.py_str(), &a);
    session.now(None);
    let (content, is_error) = match called {
        Ok(v) => v,
        Err(CallError::Missing(key)) => {
            (text(format!("인자가 빠짐: {}", py::repr_str(&key))), true)
        }
        Err(CallError::Internal(message)) => return Err(message),
    };
    let summary = content
        .iter()
        .find(|c| c.get_str("type") == Some("text"))
        .and_then(|c| c.get_str("text"))
        .unwrap_or("(사진)")
        .to_string();
    session.log(
        &name,
        &a,
        !is_error,
        started.elapsed().as_secs_f64(),
        &summary,
        why.as_ref(),
    );
    Ok(Json::from_pairs([
        ("content", Json::List(content)),
        ("isError", Json::Bool(is_error)),
    ]))
}

/// AI 도구에 qakit MCP 서버를 등록해요 (`mcp_install`). Claude Code: 작업공간 `.mcp.json`. Codex: `codex mcp add`.
/// 등록하는 명령은 `kit_dir/bin/qakit`이에요(설치본 경로, D-39).
pub fn mcp_install(ws: &Workspace, claude: bool, codex: bool) -> Result<()> {
    let command = base::kit_dir()
        .join("bin")
        .join("qakit")
        .display()
        .to_string();
    let mut margs = vec!["-w".to_string(), ws.root.display().to_string()];
    margs.extend(qakit_child_args(ws));
    margs.push("mcp".into());
    if !(claude || codex) {
        return Err(
            Fail::new("어디에 등록할지 고르세요").hint("qakit mcp install --claude  또는  --codex")
        );
    }
    if claude {
        let p = ws.root.join(".mcp.json");
        let mut cfg = if p.exists() {
            let text = py::read_text(&p).unwrap_or_default();
            match Json::loads(&text) {
                Some(v) => v,
                None => {
                    return Err(Fail::new(format!("{} 형식이 잘못됐습니다", p.display()))
                        .hint("고치거나 지운 뒤 다시"))
                }
            }
        } else {
            Json::dict()
        };
        let entry = Json::from_pairs([
            ("command", Json::str(&command)),
            ("args", Json::strs(&margs)),
        ]);
        if cfg.get("mcpServers").is_none() {
            cfg.set("mcpServers", Json::dict());
        }
        if let Some(servers) = dict_mut(&mut cfg, "mcpServers") {
            servers.set("qakit", entry);
        }
        base::write_file(&p, format!("{}\n", cfg.dumps(Some(2))))?;
        base::ok(&format!("Claude Code: {}", p.display()));
        base::info("이 폴더에서 claude를 열면 qakit 도구를 쓸지 묻습니다 (처음 한 번). 확인: /mcp");
        base::info(".mcp.json에는 이 Mac의 경로가 들어 있으니 git에 올리지 않는 편이 좋습니다");
    }
    if codex {
        if base::which("codex").is_some() {
            let mut cmd: Vec<&str> = vec!["codex", "mcp", "add", "qakit", "--", &command];
            cmd.extend(margs.iter().map(String::as_str));
            let r = base::run(&cmd, RunOptions::unchecked());
            if r.is_ok_and(|r| r.code == 0) {
                base::ok("Codex: codex mcp add qakit");
                return Ok(());
            }
            base::warn("codex mcp add 실패 — 아래를 ~/.codex/config.toml에 직접 넣으세요");
        } else {
            base::warn("codex가 없습니다 — 설치 뒤 아래를 ~/.codex/config.toml에 넣으세요");
        }
        println!(
            "\n[mcp_servers.qakit]\ncommand = {}\nargs = {}\n",
            dumps_ascii(&Json::str(&command)),
            Json::strs(&margs).dumps(None)
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_python() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
    }

    #[test]
    fn dumps_ascii_escapes() {
        assert_eq!(dumps_ascii(&Json::str("a/한")), "\"a/\\ud55c\"");
        assert_eq!(dumps_ascii(&Json::str("😀")), "\"\\ud83d\\ude00\"");
    }

    #[test]
    fn mcp_yaml_scalars() {
        assert_eq!(mcp_yaml(&Json::str("a b")), "\"a b\"");
        assert_eq!(mcp_yaml(&Json::Null), "None");
        assert_eq!(mcp_yaml(&Json::str("yes")), "\"yes\"");
        assert_eq!(mcp_yaml(&Json::Float(2.5)), "2.5");
    }
}
