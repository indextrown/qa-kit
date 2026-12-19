//! QA Kit 앱이 쓰는 데이터 (`lib/qakit/80_ui_data.py`, `86_ui_server.py`의 데이터 부분). 앱은 HTTP 없이 이 함수를 바로 불러요(D-8).
//! 덤프 파서는 3단계(D-28), 실행 기록 · 시나리오 목록은 5단계에 앞당겨 옮겼고, 나머지는 6단계예요.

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
        // 초안 재생은 시나리오의 결과가 아니에요
        if r.get_str("kind") != Some("run") || r.get("draft").is_some_and(Json::truthy) {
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

// ─────────────────────────────── 결과 목록 · 결과 상세 (6단계) ───────────────────────────────

use std::path::{Path, PathBuf};

use crate::base::Workspace;
use crate::py::Json;

const SERVE_SUMMARY: &str = "summary.txt";

fn run_dir_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^(\d\d)-(\d\d)-(\d\d)_([a-z]+(?:-[0-9a-z]+)?)(?:_(.+))?$").unwrap()
    })
}

fn is_day_name(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        })
}

fn dir_entries(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|it| it.filter_map(|e| e.ok().map(|e| e.path())).collect())
        .unwrap_or_default()
}

fn name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// 최근 실행 목록 (`ui_runs`): `results/<날짜>/<시-분-초>_<종류>_<이름>` 폴더와 실행 기록을 맞춰요. 새 것부터예요.
pub fn ui_runs(ws: &Workspace, limit: usize) -> Json {
    let hist = ui_history(ws, 20000);
    let mut by_dir: Vec<(String, &Json)> = Vec::new();
    let mut by_test: Vec<(String, Vec<(f64, &Json)>)> = Vec::new();
    for r in &hist {
        if let Some(Json::Str(d)) = r.get("dir").filter(|d| d.truthy()) {
            match by_dir.iter_mut().find(|(k, _)| k == d) {
                Some(slot) => slot.1 = r,
                None => by_dir.push((d.clone(), r)),
            }
        }
        let Some(at) = r
            .get("at")
            .and_then(Json::as_str)
            .and_then(crate::ai::parse_iso)
        else {
            continue;
        };
        if at.1 {
            continue;
        }
        let Some(Json::Str(test)) = r.get("test") else {
            continue;
        };
        match by_test.iter_mut().find(|(k, _)| k == test) {
            Some(slot) => slot.1.push((at.0, r)),
            None => by_test.push((test.clone(), vec![(at.0, r)])),
        }
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    for day in dir_entries(&ws.results_dir) {
        if !is_day_name(&name_of(&day)) || !day.is_dir() {
            continue;
        }
        dirs.extend(
            dir_entries(&day)
                .into_iter()
                .filter(|d| d.is_dir() && run_dir_re().is_match(&name_of(d))),
        );
    }
    let key = |d: &PathBuf| (d.parent().map(name_of).unwrap_or_default(), name_of(d));
    dirs.sort_by_key(|d| std::cmp::Reverse(key(d)));
    let mut out = Vec::new();
    for d in dirs.iter().take(limit) {
        let (day, base) = key(d);
        let m = run_dir_re().captures(&base).unwrap();
        let kind = m[4].to_string();
        let rest = m.get(5).map(|g| g.as_str()).unwrap_or("");
        let (name, device) = rest.split_once('_').unwrap_or((rest, ""));
        let rel = format!("{day}/{base}");
        let start_text = format!("{day}T{}:{}:{}", &m[1], &m[2], &m[3]);
        let start = crate::ai::parse_iso(&start_text)
            .map(|s| s.0)
            .unwrap_or(0.0);
        let mut row = by_dir.iter().find(|(k, _)| *k == rel).map(|(_, r)| *r);
        if row.is_none() {
            // 예전 기록(dir 없음): 같은 이름, 시작 뒤 실행 시간 안에 끝난 기록
            if let Some((_, rows)) = by_test.iter().find(|(k, _)| k == name) {
                for (at, r) in rows {
                    let secs = r
                        .get("seconds")
                        .filter(|s| s.truthy())
                        .and_then(|s| s.as_f64().or_else(|| s.as_str().and_then(py::parse_float)))
                        .unwrap_or(0.0);
                    if start <= *at && *at <= start + secs + 600.0 {
                        row = Some(r);
                        break;
                    }
                }
            }
        }
        let field = |k: &str| row.and_then(|r| r.get(k)).cloned().unwrap_or(Json::Null);
        let summary = d.join(SERVE_SUMMARY);
        let mut result = field("result");
        if matches!(result, Json::Null) && summary.exists() {
            let head: String = py::read_text_lossy(&summary)
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect();
            result = Json::str(if head.contains("통과 1 / 실패 0") {
                "Passed"
            } else {
                "Failed"
            });
        }
        let via = match field("via") {
            v if v.truthy() => v,
            _ if summary.exists() => Json::str("serve"),
            _ if d.join("result.xcresult").exists() => Json::str("xcodebuild"),
            _ => Json::Null,
        };
        out.push(Json::from_pairs([
            ("dir", Json::str(&rel)),
            ("kind", Json::str(&kind)),
            (
                "name",
                Json::str(if name.is_empty() { &kind } else { name }),
            ),
            (
                "device",
                Json::opt_str((!device.is_empty()).then_some(device)),
            ),
            ("start", Json::str(start_text)),
            (
                "result",
                if result.truthy() {
                    result
                } else {
                    Json::str("unknown")
                },
            ),
            ("seconds", field("seconds")),
            ("via", via),
            ("app", field("app")),
            ("kit", field("kit")),
            ("screenshot", Json::Bool(d.join("failure.png").exists())),
        ]));
    }
    Json::List(out)
}

/// 결과 폴더 아래의 폴더만 (`ui_safe_dir`). 밖으로 나가거나 없으면 `None`이에요.
pub fn ui_safe_dir(ws: &Workspace, rel: &str) -> Option<PathBuf> {
    let root = ws.results_dir.canonicalize().ok()?;
    let d = ws.results_dir.join(rel).canonicalize().ok()?;
    (d != root && d.starts_with(&root) && d.is_dir()).then_some(d)
}

/// `output.log`의 `timing:` 아래 줄 → `[{depth, seconds, name, interrupts}]` (`ui_timings`).
pub fn ui_timings(log: &str) -> Json {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^( +)([\d.]+)초  (.*?)(?:  \(끼어드는 화면 ([\d.]+)초\))?$").unwrap()
    });
    let mut rows = Vec::new();
    let mut on = false;
    for line in py::splitlines(log) {
        if line.starts_with("timing:") {
            on = true;
            continue;
        }
        if !on {
            continue;
        }
        let Some(m) = re.captures(line) else { break };
        let Some(secs) = py::parse_float(&m[2]) else {
            break;
        };
        // 줄 모양은 "  " + 깊이마다 "  " + 다섯 칸 오른쪽 맞춤 시간이라, 시간이 끝나는 칸으로 깊이를 셉니다
        // (끝 칸 = 7 + 2 × 깊이, 폭이 다른 옛 줄도 반올림으로 맞아요). 예전 파이썬 정규식은 시간 앞 빈칸까지
        // 깊이로 읽어 10초 안쪽 단계를 한 단계 안으로 보였어요.
        let end = (m[1].len() + m[2].chars().count()) as i64;
        let depth = ((end - 6).max(0)) / 2;
        rows.push(Json::from_pairs([
            ("depth", Json::int(depth)),
            ("seconds", Json::Float(secs)),
            ("name", Json::str(&m[3])),
            (
                "interrupts",
                m.get(4)
                    .and_then(|g| py::parse_float(g.as_str()))
                    .map(Json::Float)
                    .unwrap_or_else(|| Json::int(0)),
            ),
        ]));
    }
    Json::List(rows)
}

/// `d` 아래에서 이름이 `suffix`로 끝나는 것 (`rglob("*.png")`), 경로 조각 순서로 정렬해요 (파이썬 Path 비교).
fn rglob(d: &Path, suffix: &str) -> Vec<Vec<String>> {
    fn walk(dir: &Path, parts: &mut Vec<String>, suffix: &str, out: &mut Vec<Vec<String>>) {
        for p in dir_entries(dir) {
            let name = name_of(&p);
            parts.push(name.clone());
            if name.ends_with(suffix) {
                out.push(parts.clone());
            }
            let is_dir = std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir());
            if is_dir {
                walk(&p, parts, suffix, out);
            }
            parts.pop();
        }
    }
    let mut out = Vec::new();
    walk(d, &mut Vec::new(), suffix, &mut out);
    out.sort();
    out
}

/// 결과 상세 (`ui_run_detail`): 요약 · 로그 끝 400줄 · 단계 시간 · 사진 · 영상 · 화면 구조. 글은 비밀값을 가려요.
pub fn ui_run_detail(ws: &Workspace, rel: &str) -> Option<Json> {
    let d = ui_safe_dir(ws, rel)?;
    let secrets = ws.secrets();
    let mask = crate::base::masker(&secrets);
    let read = |f: &Path| {
        f.exists()
            .then(|| mask(&py::read_text_lossy(f).unwrap_or_default()))
    };
    let mut summary = read(&d.join(SERVE_SUMMARY));
    if summary.is_none() && d.join("result.xcresult").exists() {
        summary = Some(
            crate::results::summarize(&d.join("result.xcresult"), &mask)
                .unwrap_or_else(|e| format!("(요약을 만들지 못함: {})", e.msg)),
        );
    }
    let log = read(&d.join("output.log")).unwrap_or_default();
    let not_xc = |parts: &Vec<String>| !parts.iter().any(|p| p == "result.xcresult");
    let join = |items: Vec<Vec<String>>| {
        Json::List(items.into_iter().map(|p| Json::str(p.join("/"))).collect())
    };
    let images = rglob(&d, ".png").into_iter().filter(not_xc).collect();
    let videos = rglob(&d, ".mp4");
    let dumps = rglob(&d, ".txt")
        .into_iter()
        .filter(|p| p.last().map(String::as_str) != Some(SERVE_SUMMARY) && not_xc(p))
        .collect();
    let lines = py::splitlines(&log);
    let timing_head = lines
        .iter()
        .find_map(|l| l.strip_prefix("timing: "))
        .map(Json::str)
        .unwrap_or(Json::Null);
    let tail = lines[lines.len().saturating_sub(400)..].join("\n");
    let mut files: Vec<String> = dir_entries(&d).iter().map(|p| name_of(p)).collect();
    files.sort();
    Some(Json::from_pairs([
        ("dir", Json::str(rel)),
        ("summary", Json::opt_str(summary)),
        ("log", Json::str(tail)),
        ("timingHead", timing_head),
        ("timings", ui_timings(&log)),
        ("images", join(images)),
        ("videos", join(videos)),
        ("dumps", join(dumps)),
        ("files", Json::strs(&files)),
    ]))
}

/// 결과 폴더의 파일 하나 (`/api/file`).
#[derive(Debug, PartialEq)]
pub enum UiFile {
    /// `.png` · `.jpg` 사진 (MIME 형식, 바이트).
    Image(&'static str, Vec<u8>),
    /// `.mp4` 영상: 앱은 맥 기본 플레이어로 열어요(Q7).
    Video(PathBuf),
    /// 그 밖의 글 (비밀값을 가림).
    Text(String),
}

/// 결과 폴더 `dir` 안의 파일 `name` (`/api/file`). 폴더 밖이거나 파일이 아니면 `None`이에요.
pub fn ui_file(ws: &Workspace, dir: &str, name: &str) -> Option<UiFile> {
    let d = ui_safe_dir(ws, dir)?;
    let f = d.join(name).canonicalize().ok()?;
    if !f.starts_with(&d) || f == d || !f.is_file() {
        return None;
    }
    let ext = f.extension().map(|e| e.to_string_lossy().into_owned());
    Some(match ext.as_deref() {
        Some("png") => UiFile::Image("image/png", std::fs::read(&f).ok()?),
        Some("jpg") => UiFile::Image("image/jpeg", std::fs::read(&f).ok()?),
        Some("mp4") => UiFile::Video(f),
        _ => {
            let secrets = ws.secrets();
            UiFile::Text(crate::base::masker(&secrets)(
                &py::read_text_lossy(&f).unwrap_or_default(),
            ))
        }
    })
}

/// 창 머리의 작업공간 정보 (`/api/info`).
pub fn ui_info(ws: &Workspace) -> Json {
    let state = crate::results::app_state(ws);
    let android = ws.platform == "android";
    let sim = if ws.device.is_some() {
        Json::Null
    } else if android {
        Json::str(format!("Android 에뮬레이터 {}", ws.emulator))
    } else {
        Json::str(&ws.simulator)
    };
    let app = Json::from_pairs(
        ["branch", "commit", "dirtyFiles"]
            .map(|k| (k, state.get(k).cloned().unwrap_or(Json::Null))),
    );
    Json::from_pairs([
        ("name", Json::from_yaml(&ws.name)),
        ("simulator", sim),
        ("platform", Json::str(&ws.platform)),
        (
            "device",
            Json::opt_str(ws.device.as_ref().map(|d| d.name.clone())),
        ),
        (
            "bundleId",
            if android {
                Json::str(&ws.package)
            } else {
                Json::from_yaml(&ws.bundle_id)
            },
        ),
        ("kit", Json::str(crate::build::kit_version())),
        (
            "precheck",
            ws.precheck
                .as_ref()
                .map(Json::from_yaml)
                .unwrap_or(Json::Null),
        ),
        ("app", app),
    ])
}

// ─────────────────────────────── 편집기: 시나리오 · 공통 단계 파일 (6단계) ───────────────────────────────

use crate::save::scenario_name_ok;
use crate::tools::scenario;

/// sha1 16진수 (저장 충돌 확인용 해시).
pub fn sha1_hex(data: &[u8]) -> String {
    let mut h = crate::hash::Sha1::new();
    h.update(data);
    h.hexdigest()
}

/// 편집할 파일 (`src_path`): `scenarios/<이름>.qa.yml`(kind `scenario`) 또는 `steps/<이름>.qa.yml`(kind `step`).
pub fn src_path(ws: &Workspace, kind: &str, name: &str) -> Option<PathBuf> {
    let folder = match kind {
        "scenario" => "scenarios",
        "step" => "steps",
        _ => return None,
    };
    scenario_name_ok(name).then(|| ws.root.join(folder).join(format!("{name}.qa.yml")))
}

/// `<폴더>/*.qa.yml`의 이름들 (정렬).
pub fn qa_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = dir_entries(dir)
        .iter()
        .filter_map(|p| name_of(p).strip_suffix(".qa.yml").map(String::from))
        .collect();
    names.sort();
    names
}

/// 편집기 파일 목록 (`/api/src?list=1`).
pub fn src_list(ws: &Workspace) -> Json {
    Json::from_pairs([
        (
            "scenario",
            Json::strs(&qa_names(&ws.root.join("scenarios"))),
        ),
        ("step", Json::strs(&qa_names(&ws.root.join("steps")))),
    ])
}

/// 편집기로 연 파일 `{text, hash, path}` (`/api/src`). 없으면 `None`이에요. `hash`는 저장할 때 충돌을 알아보는 값이에요.
pub fn src_read(ws: &Workspace, kind: &str, name: &str) -> Option<Json> {
    let f = src_path(ws, kind, name)?;
    let text = py::read_text(&f).ok()?;
    let hash = sha1_hex(text.as_bytes());
    Some(Json::from_pairs([
        ("text", Json::str(text)),
        ("hash", Json::str(hash)),
        ("path", Json::str(rel_to(&f, &ws.root))),
    ]))
}

fn rel_to(f: &Path, root: &Path) -> String {
    f.strip_prefix(root).unwrap_or(f).display().to_string()
}

fn yaml_problem(e: &scenario::YamlError) -> String {
    format!("YAML 형식 오류 — 괄호·따옴표·들여쓰기를 확인하세요 ({e})")
}

const NO_STEPS: &str = "맨 위에 steps: 목록이 있어야 합니다";

fn check_failed(problem: String) -> Json {
    Json::from_pairs([
        ("ok", Json::Bool(false)),
        ("problem", Json::str(problem)),
        ("unknownIds", Json::List(Vec::new())),
        ("steps", Json::int(0)),
    ])
}

/// 저장하지 않고 지금 글로 검사해요 (`check_src`): 형식, `use:` 펼치기, 단계 문법, 앱에 없는 ID. 공통 단계는 그 단계만 펼쳐 봐요.
pub fn check_src(ws: &Workspace, kind: &str, name: &str, text: &str) -> Json {
    let data = match scenario::parse_yaml(text) {
        Ok(d) => d,
        Err(e) => return check_failed(yaml_problem(&e)),
    };
    let Some(steps) = data.get("steps").filter(|s| s.as_list().is_some()).cloned() else {
        return check_failed(NO_STEPS.into());
    };
    if !data.is_dict() {
        return check_failed(NO_STEPS.into());
    }
    let top = Json::str(if kind == "step" {
        name.to_string()
    } else {
        format!("{name}.qa.yml")
    });
    let expanded = (|| -> std::result::Result<(Json, Vec<String>, Vec<String>), String> {
        let steps = scenario::expand(&steps, &ws.root, std::slice::from_ref(&top), &ws.root)
            .map_err(|e| e.to_string())?;
        let mut sc = data.clone();
        sc.set("steps", steps.clone());
        if let Some(intr) = data.get("interrupts").filter(|i| i.truthy()) {
            let stack = [Json::str(format!("{name}.qa.yml"))];
            let intr =
                scenario::expand(intr, &ws.root, &stack, &ws.root).map_err(|e| e.to_string())?;
            sc.set("interrupts", intr);
        }
        let known = crate::run::known_ids(ws).map_err(|e| e.msg)?;
        let unknown = scenario::check_ids(&sc, &known, &ws.id_allow);
        Ok((steps, unknown, scenario::check_steps(&sc)))
    })();
    match expanded {
        Err(e) => check_failed(e),
        // 단계 문법 문제는 problem에 (편집기 한 줄이라 첫 것만, 몇 개 더 있는지 붙여요). 단계 수 · 없는 ID는 그대로 알려요.
        Ok((steps, unknown, bad)) => Json::from_pairs([
            ("ok", Json::Bool(unknown.is_empty() && bad.is_empty())),
            (
                "problem",
                match bad.len() {
                    0 => Json::Null,
                    1 => Json::str(&bad[0]),
                    n => Json::str(format!("{} (외 {}개)", bad[0], n - 1)),
                },
            ),
            ("unknownIds", Json::strs(&unknown)),
            ("steps", Json::int(crate::run::count_steps(&steps) as i64)),
            (
                "tags",
                data.get("tags")
                    .filter(|t| t.as_list().is_some())
                    .cloned()
                    .unwrap_or(Json::List(Vec::new())),
            ),
        ]),
    }
}

/// 편집기 저장 (`save_src`). `create`면 새 파일만, 아니면 있는 파일만 써요.
/// `base_hash`가 지금 파일의 해시와 다르면(편집하는 동안 밖에서 바뀜) 덮어쓰지 않아요. 돌려주는 값은 `{saved, hash, check}`예요.
pub fn save_src(
    ws: &Workspace,
    kind: &str,
    name: &str,
    text: Option<&str>,
    create: bool,
    base_hash: Option<&str>,
) -> Result<Json, String> {
    let (Some(f), Some(text)) = (src_path(ws, kind, name), text) else {
        return Err("이름은 영문·숫자·한글·-·_ 만".into());
    };
    let current = if f.exists() {
        py::read_text(&f).ok()
    } else {
        None
    };
    if current.is_some() && create {
        return Err(format!("이미 있습니다: {}", rel_to(&f, &ws.root)));
    }
    if current.is_none() && !create {
        return Err("파일이 없습니다".into());
    }
    if let Some(cur) = &current {
        if base_hash != Some(sha1_hex(cur.as_bytes()).as_str()) {
            return Err("편집하는 동안 파일이 밖에서 바뀌었습니다 — 다시 열어 확인하세요".into());
        }
    }
    let result = check_src(ws, kind, name, text);
    if let Some(problem) = result.get_str("problem") {
        if problem.starts_with("YAML") || problem == NO_STEPS {
            return Err(problem.to_string());
        }
    }
    if let Some(parent) = f.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let body = if text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{text}\n")
    };
    std::fs::write(&f, body).map_err(|e| e.to_string())?;
    crate::build::update_readme(ws, true);
    let new = py::read_text(&f).unwrap_or_default();
    Ok(Json::from_pairs([
        ("saved", Json::str(rel_to(&f, &ws.root))),
        ("hash", Json::str(sha1_hex(new.as_bytes()))),
        ("check", result),
    ]))
}

/// 앱에 있는 ID 찾기 (`/api/ids`): 대소문자 없이 `term`이 든 것, 80개까지. `total`은 전체 수예요.
pub fn ids_search(ws: &Workspace, term: &str) -> Json {
    let ids: Vec<String> = crate::run::known_ids(ws)
        .unwrap_or_default()
        .into_iter()
        .collect();
    let term = term.to_lowercase();
    let hits: Vec<&String> = ids
        .iter()
        .filter(|i| term.is_empty() || i.to_lowercase().contains(&term))
        .take(80)
        .collect();
    Json::from_pairs([
        ("total", Json::int(ids.len() as i64)),
        ("ids", Json::strs(&hits)),
    ])
}

// ─────────────────────────────── qakit do 기록 · 탭 기록 (6단계) ───────────────────────────────

/// 지금 기록된 단계와 남겨 둔 이전 기록 (`/api/do-steps`).
pub fn do_steps(ws: &Workspace) -> Json {
    let (steps, from_launch) = crate::save::do_log_read(ws);
    let prev = crate::save::do_log_prev(ws)
        .into_iter()
        .map(|p| {
            Json::from_pairs([
                ("name", Json::str(&p.name)),
                ("count", Json::int(p.steps.len() as i64)),
                ("first", Json::strs(&p.steps[..p.steps.len().min(3)])),
            ])
        })
        .collect();
    Json::from_pairs([
        ("steps", Json::strs(&steps)),
        ("fromLaunch", Json::Bool(from_launch)),
        ("prev", Json::List(prev)),
    ])
}

/// 기록된 단계 고치기 (`edit_do_steps`): 지우기 · 순서 · 글자. 앱을 다시 켠 뒤부터인지는 그대로 둬요.
pub fn edit_do_steps(ws: &Workspace, steps: &Json) -> Result<Json, String> {
    let bad = || "단계 목록이 이상합니다 (글자 목록, 빈 단계 없이)".to_string();
    let list = steps.as_list().ok_or_else(bad)?;
    if list.len() > 500 {
        return Err(bad());
    }
    let mut clean = Vec::new();
    for x in list {
        let s = x.as_str().ok_or_else(bad)?;
        let t = py::strip(s);
        let n = t.chars().count();
        if n == 0 || n > 2000 {
            return Err(bad());
        }
        clean.push(t.to_string());
    }
    let (_, from_launch) = crate::save::do_log_read(ws);
    let at = Json::str(crate::base::iso_now());
    let mut rows = Vec::new();
    if from_launch {
        rows.push(Json::from_pairs([
            ("event", Json::str("launch")),
            ("at", at.clone()),
        ]));
    }
    for s in &clean {
        rows.push(Json::from_pairs([
            ("step", Json::str(s)),
            ("at", at.clone()),
        ]));
    }
    let f = crate::save::do_log_path(ws);
    if let Some(parent) = f.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let text: String = rows.iter().map(|r| r.dumps(None) + "\n").collect();
    std::fs::write(&f, text).map_err(|e| e.to_string())?;
    Ok(Json::from_pairs([
        ("steps", Json::strs(&clean)),
        ("fromLaunch", Json::Bool(from_launch)),
    ]))
}

/// 이전 기록으로 되돌리기 (`/api/do-steps/restore`). 오류 글이면 없는 기록이에요.
pub fn restore_do_steps(ws: &Workspace, name: &str) -> Result<Json, String> {
    let steps = crate::save::do_log_restore(ws, name)?;
    Ok(Json::from_pairs([
        ("steps", Json::strs(&steps)),
        ("fromLaunch", Json::Bool(crate::save::do_log_read(ws).1)),
    ]))
}

/// 실행기가 누른 자리 (`/api/taps`): `since` 바이트 뒤의 줄, 끝 20개. `since < 0`이면 지금 끝 위치만 알려 줘요.
/// 파일이 줄었으면(비움) 처음부터 읽어요. 쓰는 중인 마지막 줄은 다음에 읽어요.
pub fn taps_since(ws: &Workspace, since: i64) -> Json {
    let p = crate::run::taps_path(ws, false);
    let size = std::fs::metadata(&p).map(|m| m.len() as i64).unwrap_or(0);
    let empty = |offset: i64| {
        Json::from_pairs([
            ("offset", Json::int(offset)),
            ("taps", Json::List(Vec::new())),
        ])
    };
    if since < 0 || since == size {
        return empty(size);
    }
    let since = if since > size { 0 } else { since };
    let Ok(data) = std::fs::read(&p) else {
        return empty(size);
    };
    let chunk = &data[since as usize..(size as usize).min(data.len())];
    let end = chunk
        .iter()
        .rposition(|b| *b == b'\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    let text = String::from_utf8_lossy(&chunk[..end]);
    let taps: Vec<Json> = py::splitlines(&text)
        .into_iter()
        .filter_map(Json::loads)
        .collect();
    let tail = taps[taps.len().saturating_sub(20)..].to_vec();
    Json::from_pairs([
        ("offset", Json::int(since + end as i64)),
        ("taps", Json::List(tail)),
    ])
}

// ─────────────────────────────── 최근 AI 세션 (qakit mcp) (6단계) ───────────────────────────────

/// 가장 최근 AI 세션의 활동 기록 · 지금 하는 일 · 보고한 문제 (`/api/ai`). `since`는 이미 본 기록 줄 수예요.
pub fn ai_latest(ws: &Workspace, since: usize) -> Json {
    let root = ws.results_dir.join("ai");
    let mut sessions: Vec<PathBuf> = dir_entries(&root)
        .into_iter()
        .filter(|d| d.is_dir())
        .collect();
    sessions.sort_by_key(|d| std::cmp::Reverse(name_of(d)));
    let Some(d) = sessions.first() else {
        return Json::from_pairs([("session", Json::Null)]);
    };
    let read_json = |f: &str| py::read_text(&d.join(f)).ok().and_then(|t| Json::loads(&t));
    let rows: Vec<Json> = py::read_text(&d.join("log.jsonl"))
        .map(|t| {
            py::splitlines(&t)
                .into_iter()
                .filter_map(Json::loads)
                .collect()
        })
        .unwrap_or_default();
    let mut now = read_json("now.json");
    let meta = read_json("meta.json");
    let holder = now
        .as_ref()
        .filter(|n| n.truthy())
        .or(meta.as_ref().filter(|m| m.truthy()));
    let pid = holder.and_then(|h| h.get("pid")).filter(|p| p.truthy());
    let alive = pid.is_none_or(|p| crate::run::pid_alive(Some(p)));
    if now.is_some() && !alive {
        now = None;
    }
    let last = rows
        .last()
        .and_then(|r| r.get("at"))
        .or_else(|| meta.as_ref().and_then(|m| m.get("started")))
        .filter(|v| v.truthy())
        .and_then(Json::as_str)
        .and_then(crate::ai::parse_iso);
    let recent = last.is_some_and(|(t, _)| {
        let (y, mo, dd, h, mi, s) = crate::base::local_now();
        let now_text = format!("{y:04}-{mo:02}-{dd:02}T{h:02}:{mi:02}:{s:02}");
        crate::ai::parse_iso(&now_text).is_some_and(|(n, _)| n - t < 120.0)
    });
    let issues: Vec<Json> = py::read_text(&d.join("issues.jsonl"))
        .map(|t| {
            py::splitlines(&t)
                .into_iter()
                .filter_map(Json::loads)
                .map(|r| {
                    Json::from_pairs(
                        ["n", "title", "severity", "screenshot"]
                            .map(|k| (k, r.get(k).cloned().unwrap_or(Json::Null))),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let shown = &rows[since.min(rows.len())..];
    let shown = shown[shown.len().saturating_sub(100)..].to_vec();
    let active = now.as_ref().is_some_and(Json::truthy) || (alive && recent);
    Json::from_pairs([
        ("session", Json::str(name_of(d))),
        ("dir", Json::opt_str(crate::build::results_rel(ws, d))),
        (
            "client",
            meta.as_ref()
                .and_then(|m| m.get("client"))
                .cloned()
                .unwrap_or(Json::Null),
        ),
        ("active", Json::Bool(active)),
        ("now", now.unwrap_or(Json::Null)),
        ("total", Json::int(rows.len() as i64)),
        ("rows", Json::List(shown)),
        ("issues", Json::List(issues)),
    ])
}

// ─────────────────────────────── 작업공간 목록 · worktree 설정 (6단계) ───────────────────────────────

/// 앱으로 연 작업공간을 기억하는 파일 (`WORKSPACES_FILE`).
pub fn workspaces_file() -> PathBuf {
    crate::base::home_dir()
        .join(".qakit")
        .join("workspaces.json")
}

fn read_dict(f: &Path) -> Json {
    py::read_text(f)
        .ok()
        .and_then(|t| Json::loads(&t))
        .filter(Json::is_dict)
        .unwrap_or_else(Json::dict)
}

/// 이 작업공간을 기억해요 (`register_workspace`): 이름 · 플랫폼 · 빌드 종류 · 마지막으로 연 시각. 다시 열 때 같은 빌드로 열어요.
pub fn register_workspace(ws: &Workspace) {
    let f = workspaces_file();
    let mut data = read_dict(&f);
    data.set(
        ws.root.display().to_string(),
        Json::from_pairs([
            ("name", Json::from_yaml(&ws.name)),
            ("platform", Json::str(&ws.platform)),
            ("build", Json::str(ws.build.as_str())),
            ("last", Json::str(crate::base::iso_now())),
        ]),
    );
    if let Some(parent) = f.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&f, data.dumps(Some(1)));
}

/// 이 작업공간에서 마지막으로 연 빌드 종류 (`qakit ui`가 `--build` 없이 열 때 씀).
pub fn last_build(root: &Path) -> Option<crate::base::BuildMode> {
    let data = read_dict(&workspaces_file());
    match data.get(&root.display().to_string())?.get_str("build")? {
        "debug" => Some(crate::base::BuildMode::Debug),
        "release" => Some(crate::base::BuildMode::Release),
        _ => None,
    }
}

/// 맥 앱(Swift)이 기억한 최근 작업공간 (`defaults export io.github.indextrown.qakit`의 `recentWorkspaces`).
pub fn app_recent_workspaces() -> Vec<String> {
    let opts = crate::base::RunOptions {
        check: false,
        capture: true,
        cwd: None,
        env: None,
        timeout: Some(std::time::Duration::from_secs(5)),
    };
    let Ok(out) = crate::base::run(
        &["defaults", "export", "io.github.indextrown.qakit", "-"],
        opts,
    ) else {
        return Vec::new();
    };
    if out.code != 0 {
        return Vec::new();
    }
    let Ok(doc) = roxmltree::Document::parse_with_options(
        &out.stdout,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    ) else {
        return Vec::new();
    };
    let Some(dict) = doc
        .root_element()
        .children()
        .find(|n| n.has_tag_name("dict"))
    else {
        return Vec::new();
    };
    let nodes: Vec<_> = dict.children().filter(|n| n.is_element()).collect();
    for pair in nodes.windows(2) {
        if pair[0].has_tag_name("key")
            && pair[0].text() == Some("recentWorkspaces")
            && pair[1].has_tag_name("array")
        {
            return pair[1]
                .children()
                .filter(|n| n.has_tag_name("string"))
                .map(|n| n.text().unwrap_or("").to_string())
                .collect();
        }
    }
    Vec::new()
}

/// 기억한 작업공간 (`known_workspaces`): 최근 순, `qakit.yml`이 남아 있는 것만. 맥 앱으로만 연 것도 더해요.
pub fn known_workspaces(current: &Path) -> Vec<Json> {
    let mut data = read_dict(&workspaces_file());
    for p in app_recent_workspaces() {
        if data.get(&p).is_some() || !Path::new(&p).join("qakit.yml").exists() {
            continue;
        }
        if let Ok(w) = Workspace::load(Path::new(&p), None) {
            data.set(
                &p,
                Json::from_pairs([
                    ("name", Json::from_yaml(&w.name)),
                    ("platform", Json::str(&w.platform)),
                ]),
            );
        }
    }
    let current = current.display().to_string();
    let Json::Dict(items) = data else {
        return Vec::new();
    };
    let mut out: Vec<Json> = items
        .into_iter()
        .filter(|(k, v)| v.is_dict() && Path::new(k).join("qakit.yml").exists())
        .map(|(k, mut v)| {
            v.set("path", Json::str(&k));
            v.set("current", Json::Bool(k == current));
            v
        })
        .collect();
    let last = |v: &Json| {
        v.get("last")
            .filter(|l| l.truthy())
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string()
    };
    out.sort_by_key(|v| std::cmp::Reverse(last(v)));
    out
}

/// 다른 작업공간 열기 전 확인 (`/api/workspaces/open`): 같은 작업공간이면 `Ok(true)`, 열 수 있으면 `Ok(false)`예요.
pub fn check_workspace_target(ws: &Workspace, target: &str) -> Result<bool, String> {
    let known = known_workspaces(&ws.root)
        .iter()
        .any(|w| w.get_str("path") == Some(target));
    if !known && !Path::new(target).join("qakit.yml").is_file() {
        return Err("qakit 작업공간이 아닙니다 (qakit.yml 없음)".into());
    }
    Ok(target == ws.root.display().to_string())
}

/// 브랜치 이름으로 쓸 수 있는가 (`[A-Za-z0-9._/#*\-]+`).
pub fn branch_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._/#*-".contains(c))
}

/// QA 브랜치 설정 바꾸기 (`/api/worktree/config`): qakit.yml `worktree.base` · `worktree.update`. 돌려주는 값은 새 worktree 상태예요.
pub fn worktree_config(
    ws: &mut Workspace,
    base: Option<&Json>,
    mode: Option<&Json>,
) -> Result<Json, String> {
    let base = base.filter(|b| !matches!(b, Json::Null)).map(Json::py_str);
    let mode = mode.filter(|m| !matches!(m, Json::Null)).map(Json::py_str);
    if base.as_deref().is_some_and(|b| !branch_name_ok(b)) {
        return Err("브랜치 이름이 이상합니다".into());
    }
    if mode
        .as_deref()
        .is_some_and(|m| !["auto", "warn", "off"].contains(&m))
    {
        return Err("update는 auto·warn·off".into());
    }
    crate::results::set_worktree_config(ws, base.as_deref(), mode.as_deref()).map_err(|e| e.msg)?;
    if let Ok(fresh) = Workspace::load(&ws.root, Some(ws.build)) {
        ws.worktree_base = fresh.worktree_base;
        ws.worktree_update = fresh.worktree_update;
    }
    Ok(crate::results::worktree_info(ws, false))
}

// ─────────────────────────────── 초안: 기록 → 시나리오 (6단계) ───────────────────────────────

/// 초안 파일 (`.qakit/drafts/<이름>.qa.yml`, git 제외).
pub fn draft_path(ws: &Workspace, name: &str) -> PathBuf {
    ws.root
        .join(".qakit")
        .join("drafts")
        .join(format!("{name}.qa.yml"))
}

fn tag_ok(t: &str) -> bool {
    !t.is_empty()
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || ('가'..='힣').contains(&c) || "_-".contains(c))
}

/// 초안 만들기 요청 (`/api/draft`의 본문).
#[derive(Clone, Debug, Default)]
pub struct DraftRequest {
    pub name: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub tags: Vec<String>,
    pub start: Option<String>,
    /// AI QA 세션(결과 폴더 기준 경로)에서 통과한 단계로 만들 때.
    pub ai_session: Option<String>,
}

/// 초안 파일을 쓰고 형식 · ID 검사 결과와 함께 돌려줘요 (`draft_result`).
fn draft_result(
    ws: &Workspace,
    name: &str,
    text: &str,
    merged: i64,
    steps: i64,
    from_launch: bool,
) -> Json {
    let f = draft_path(ws, name);
    if let Some(parent) = f.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&f, text);
    let checked = scenario::load_scenario(&f.display().to_string(), &ws.root, &ws.root)
        .map_err(|e| e.to_string())
        .and_then(|sc| {
            let known = crate::run::known_ids(ws).map_err(|e| e.msg)?;
            Ok(scenario::check_ids(&sc, &known, &ws.id_allow))
        });
    let (unknown, problem) = match checked {
        Ok(u) => (u, Json::Null),
        Err(e) => (Vec::new(), Json::str(e)),
    };
    Json::from_pairs([
        ("name", Json::str(name)),
        ("text", Json::str(text)),
        ("merged", Json::int(merged)),
        ("steps", Json::int(steps)),
        ("fromLaunch", Json::Bool(from_launch)),
        ("unknownIds", Json::strs(&unknown)),
        ("problem", problem),
        (
            "exists",
            Json::Bool(
                ws.root
                    .join("scenarios")
                    .join(format!("{name}.qa.yml"))
                    .exists(),
            ),
        ),
    ])
}

/// 기록 → 초안 (`make_draft`). 형식 · ID를 검사해 함께 돌려줘요.
pub fn make_draft(ws: &Workspace, req: &DraftRequest) -> Result<Json, String> {
    let name = py::strip(&req.name);
    if !scenario_name_ok(name) {
        return Err("이름은 영문·숫자·한글·-·_ 만 (예: home-12-banner)".into());
    }
    let start = req
        .start
        .as_deref()
        .map(py::strip)
        .filter(|s| !s.is_empty());
    if let Some(start) = start {
        if !ws
            .root
            .join("steps")
            .join(format!("{start}.qa.yml"))
            .exists()
        {
            return Err(format!("공통 단계가 없습니다: steps/{start}.qa.yml"));
        }
    }
    let tags: Vec<String> = req
        .tags
        .iter()
        .map(|t| py::strip(t).to_string())
        .filter(|t| tag_ok(t))
        .collect();
    let mut recorded = None;
    if let Some(session) = &req.ai_session {
        let ai_root = ws.results_dir.join("ai").canonicalize().ok();
        let d = ui_safe_dir(ws, session).filter(|d| d.parent().map(Path::to_path_buf) == ai_root);
        let Some(d) = d else {
            return Err("AI 세션을 찾지 못함".into());
        };
        let full = crate::ai::ai_session_info(ws, &d, true);
        let steps = full
            .get("stepList")
            .and_then(Json::as_list)
            .map(|l| l.iter().map(Json::py_str).collect())
            .unwrap_or_default();
        recorded = Some((steps, full.get("fromLaunch").is_some_and(Json::truthy)));
    }
    let title = req
        .title
        .as_deref()
        .map(py::strip)
        .filter(|t| !t.is_empty());
    let head = crate::save::ScenarioHead {
        title,
        description: req.description.as_deref().filter(|d| !d.is_empty()),
        tags: &tags,
        start,
    };
    let t = crate::save::build_scenario_text(ws, name, &head, recorded)?;
    Ok(draft_result(
        ws,
        name,
        &t.text,
        t.merged as i64,
        t.steps as i64,
        t.from_launch,
    ))
}

/// 화면에서 고친 초안 글을 그대로 저장하고 다시 검사해요 (`save_draft`, 재생 실패 → 고쳐서 다시 재생).
pub fn save_draft(
    ws: &Workspace,
    name: &str,
    text: Option<&str>,
    merged: i64,
    from_launch: bool,
) -> Result<Json, String> {
    if !scenario_name_ok(name) || !draft_path(ws, name).exists() {
        return Err("초안이 없습니다 — 먼저 초안을 만드세요".into());
    }
    let Some(text) = text.filter(|t| t.chars().count() <= 200_000) else {
        return Err("초안 글이 없거나 너무 깁니다".into());
    };
    let text = if text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{text}\n")
    };
    let (steps, yaml_error) = match scenario::parse_yaml(&text) {
        Ok(data) if data.is_dict() => {
            let steps = data
                .get("steps")
                .filter(|s| s.truthy())
                .cloned()
                .unwrap_or(Json::List(Vec::new()));
            (crate::run::count_steps(&steps) as i64, None)
        }
        Ok(_) => (0, None),
        Err(e) => (0, Some(yaml_problem(&e))),
    };
    let mut res = draft_result(ws, name, &text, merged, steps, from_launch);
    if let Some(problem) = yaml_error {
        res.set("problem", Json::str(problem));
    }
    Ok(res)
}
