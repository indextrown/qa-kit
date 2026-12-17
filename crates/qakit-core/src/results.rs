//! 결과 요약 · 앱 상태 · QA 워크트리 최신화 · 동기화 · ID 생성 (`lib/qakit/40_results_sync.py`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use regex::Regex;

use crate::base::{self, info, ok, sh, warn, Fail, Result, Workspace, RUNNER_SCHEME};
use crate::build;
use crate::device;
use crate::difflib;
use crate::hash::Sha1;
use crate::py::{self, Json};
use crate::setup;
use crate::tools::gen_ids;
use crate::ui_data;

fn cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_default()
}

fn rx(slot: &'static OnceLock<Regex>, pattern: &str, flags: &str) -> &'static Regex {
    slot.get_or_init(|| py::re_static(pattern, flags))
}

/// 있으면 실제 경로(심볼릭 링크 풀기), 없으면 글자로만 정리한 절대 경로 (`Path.resolve()`).
pub fn real(path: &Path) -> PathBuf {
    path.canonicalize()
        .unwrap_or_else(|_| base::resolve(path, &cwd()))
}

// ─────────────────────────────── 명령: summarize ───────────────────────────────

/// `qakit summarize [결과]`.
pub fn cmd_summarize(workspace: Option<&str>, xcresult: Option<&str>) -> Result<()> {
    let ws = base::find_workspace(workspace)?;
    let target = match xcresult {
        Some(x) => PathBuf::from(x),
        None => ws.results_dir.join("latest"),
    };
    let summary = target.join(crate::run::SERVE_SUMMARY);
    if target.is_dir() && summary.exists() && !target.join("result.xcresult").exists() {
        print!(
            "{}",
            py::read_text(&summary).map_err(|e| Fail::new(e.to_string()))?
        );
        info(&format!("결과 폴더: {}", real(&target).display()));
        return Ok(());
    }
    let path = if target.join("result.xcresult").exists() {
        real(&target.join("result.xcresult"))
    } else if xcresult.is_some() {
        real(&target)
    } else {
        real(&ws.results_dir.join("latest.xcresult"))
    };
    if !path.exists() {
        return Err(Fail::new(format!("결과 파일 없음: {}", path.display()))
            .hint("qakit test를 먼저 실행하세요."));
    }
    let mask = base::masker(&ws.secrets());
    info(&summarize(&path, &mask)?);
    Ok(())
}

/// xcresult 요약 (`summarize`): 통과 · 실패 수, 실패마다 원인 · 마지막 단계 · 제안 · 화면 구조 · 스크린샷.
pub fn summarize(xcresult: &Path, mask: &dyn Fn(&str) -> String) -> Result<String> {
    if !xcresult.exists() {
        return Ok("(결과 파일 없음 — 빌드 단계에서 실패했을 수 있음)".into());
    }
    let r = base::sh_ok(&[
        "xcrun",
        "xcresulttool",
        "get",
        "test-results",
        "tests",
        "--path",
        &xcresult.display().to_string(),
    ])?;
    let tree =
        Json::loads(&r.stdout).ok_or_else(|| Fail::new("xcresult 결과를 읽지 못했습니다"))?;
    let cases = build::test_cases(&tree);
    let passed = cases
        .iter()
        .filter(|c| c.get_str("result") == Some("Passed"))
        .count();
    let failed: Vec<&Json> = cases
        .iter()
        .filter(|c| c.get_str("result") == Some("Failed"))
        .collect();
    let mut out = vec![format!(
        "── 결과: 통과 {passed} / 실패 {} / 전체 {}",
        failed.len(),
        cases.len()
    )];
    if failed.is_empty() {
        return Ok(out.join("\n"));
    }
    let attachments = export_attachments(xcresult)?;
    for c in failed {
        let test_id = c
            .get("nodeIdentifier")
            .or_else(|| c.get("name"))
            .map(Json::py_str)
            .unwrap_or_else(|| "None".into());
        out.push(format!("\n❌ {test_id}"));
        let mut reason = String::new();
        for child in c
            .get("children")
            .and_then(Json::as_list)
            .into_iter()
            .flatten()
        {
            if child.get_str("nodeType") == Some("Failure Message") {
                reason = child
                    .get("name")
                    .filter(|n| n.truthy())
                    .map(Json::py_str)
                    .unwrap_or_default();
                out.push(format!("   원인: {reason}"));
            }
        }
        let steps = last_steps(xcresult, &test_id)?;
        if !steps.is_empty() {
            out.push("   마지막 단계:".into());
            out.extend(steps.iter().map(|s| format!("     - {s}")));
        }
        let found = attachments.get(&test_id);
        let tree_text = found.and_then(|a| a.tree.clone());
        out.extend(suggestion_lines(&reason, tree_text.as_deref()));
        if let Some(text) = &tree_text {
            out.push("   실패 시점 화면 구조 (ID/라벨 있는 요소):".into());
            let mut compact = compact_tree(text);
            if compact.len() > 60 {
                let skipped = compact.len() - 60;
                compact = std::iter::once(format!("...(앞 {skipped}줄 생략)"))
                    .chain(compact[skipped..].iter().cloned())
                    .collect();
            }
            out.extend(compact.iter().map(|l| format!("     {l}")));
        }
        if let Some(shot) = found.and_then(|a| a.screenshot.clone()) {
            out.push(format!("   스크린샷: {shot}"));
        }
    }
    Ok(mask(&out.join("\n")))
}

#[derive(Default, Clone)]
pub struct Attachments {
    pub tree: Option<String>,
    pub screenshot: Option<String>,
}

/// xcresult 첨부를 `<이름>-attachments/`로 꺼내요 (`export_attachments`). 테스트 ID → 화면 구조 · 스크린샷 경로.
pub fn export_attachments(xcresult: &Path) -> Result<HashMap<String, Attachments>> {
    let stem = xcresult
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dest = xcresult
        .parent()
        .unwrap_or(Path::new("."))
        .join(format!("{stem}-attachments"));
    if dest.exists() {
        let _ = std::fs::remove_dir_all(&dest);
    }
    std::fs::create_dir(&dest).map_err(|e| Fail::new(e.to_string()))?;
    let r = sh(&[
        "xcrun",
        "xcresulttool",
        "export",
        "attachments",
        "--path",
        &xcresult.display().to_string(),
        "--output-path",
        &dest.display().to_string(),
    ])?;
    let manifest = dest.join("manifest.json");
    let mut result: HashMap<String, Attachments> = HashMap::new();
    if r.code != 0 || !manifest.exists() {
        return Ok(result);
    }
    let text = py::read_text(&manifest).map_err(|e| Fail::new(e.to_string()))?;
    let entries = Json::loads(&text).ok_or_else(|| Fail::new("manifest.json을 읽지 못했습니다"))?;
    for entry in entries.as_list().into_iter().flatten() {
        let tid = entry
            .get("testIdentifier")
            .map(Json::py_str)
            .unwrap_or_else(|| "None".into());
        for a in entry
            .get("attachments")
            .and_then(Json::as_list)
            .into_iter()
            .flatten()
        {
            let name = a.get_str("suggestedHumanReadableName").unwrap_or_default();
            let f = dest.join(a.get_str("exportedFileName").unwrap_or_default());
            if name.starts_with("qakit-ui-tree") {
                let text = py::read_text_lossy(&f).map_err(|e| Fail::new(e.to_string()))?;
                result.entry(tid.clone()).or_default().tree = Some(text);
            } else if name.starts_with("qakit-screenshot") {
                result.entry(tid.clone()).or_default().screenshot = Some(f.display().to_string());
            }
        }
    }
    Ok(result)
}

fn noise_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        r"^(Find|Check|Wait for|Synthesize|Requesting|Get |Snapshot|Collecting|Added attachment|kXCT|qakit-|Capturing|Start Test|Set Up|Tear Down|Debug description|App UI hierarchy|UI Snapshot)",
        "",
    )
}

/// 실패한 테스트의 마지막 단계(활동 제목) `limit`개 (`last_steps`).
pub fn last_steps(xcresult: &Path, test_id: &str) -> Result<Vec<String>> {
    let r = sh(&[
        "xcrun",
        "xcresulttool",
        "get",
        "test-results",
        "activities",
        "--path",
        &xcresult.display().to_string(),
        "--test-id",
        test_id,
        "--compact",
    ])?;
    if r.code != 0 {
        return Ok(Vec::new());
    }
    fn walk(acts: &[Json], depth: usize, titles: &mut Vec<String>) {
        for a in acts {
            let t = a
                .get("title")
                .filter(|t| t.truthy())
                .map(Json::py_str)
                .unwrap_or_default();
            let t = py::strip(&t);
            if !t.is_empty() && py::re_match(noise_re(), t).is_none() {
                titles.push(format!("{}{t}", "  ".repeat(depth.min(3))));
            }
            if let Some(children) = a.get("childActivities").and_then(Json::as_list) {
                walk(children, depth + 1, titles);
            }
        }
    }
    let Some(data) = Json::loads(&r.stdout) else {
        return Ok(Vec::new());
    };
    let mut titles = Vec::new();
    for run in data
        .get("testRuns")
        .and_then(Json::as_list)
        .into_iter()
        .flatten()
    {
        if let Some(acts) = run.get("activities").and_then(Json::as_list) {
            walk(acts, 0, &mut titles);
        }
    }
    let skip = titles.len().saturating_sub(8);
    Ok(titles[skip..].to_vec())
}

// 실패하면 "대신 이 대상" 제안: 실패 시점 화면에서 비슷하고, 그 화면에 하나만 있는 요소 (AI 없이).

pub fn dump_type(t: &str) -> &'static str {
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

fn fail_target_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        r"(?:나타나지 않음|찾지 못함|기대 조건 실패|기대 효과가 나타나지 않음[^:]*): (.+)$",
        "m",
    )
}

fn xcui_line_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(&R, r"^\s*(\w[\w ]*?), 0x[0-9a-f]+, .*$", "")
}

fn identifier_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(&R, r"identifier: '((?:[^'\\]|\\.)*)'", "")
}

fn label_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(&R, r"label: '((?:[^'\\]|\\.)*)'", "")
}

/// 화면 구조 요소 하나.
#[derive(Clone, Debug)]
pub struct Element {
    pub typ: String,
    pub id: Option<String>,
    pub label: Option<String>,
}

impl Element {
    fn first_label(&self) -> String {
        self.label
            .as_deref()
            .unwrap_or_default()
            .split('\n')
            .next()
            .unwrap_or_default()
            .to_string()
    }
}

/// 화면 구조 텍스트(qakit 덤프 또는 XCUITest debugDescription) → 요소 목록 (`dump_elements`).
pub fn elements(text: &str) -> Vec<Element> {
    let mut els: Vec<Element> = ui_data::parse_dump(text)
        .elements
        .into_iter()
        .map(|e| Element {
            typ: e.typ,
            id: e.id,
            label: e.label_raw,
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
            els.push(Element {
                typ: py::strip(&m[1]).to_string(),
                id: i.map(|c| c[1].to_string()),
                label: lab.map(|c| c[1].to_string()),
            });
        }
    }
    els
}

/// `[{type, id, label}]` (`dump_elements`).
pub fn dump_elements(text: &str) -> Vec<Json> {
    elements(text)
        .into_iter()
        .map(|e| {
            Json::from_pairs([
                ("type", Json::str(e.typ)),
                ("id", Json::opt_str(e.id)),
                ("label", Json::opt_str(e.label)),
            ])
        })
        .collect()
}

/// 찾지 못한 대상: `("id", 값)` 또는 `("label", 값, type)`.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Id(String),
    Label(String, Json),
}

impl Target {
    pub fn value(&self) -> &str {
        match self {
            Target::Id(v) | Target::Label(v, _) => v,
        }
    }

    pub fn to_json(&self) -> Json {
        match self {
            Target::Id(v) => Json::List(vec![Json::str("id"), Json::str(v)]),
            Target::Label(v, t) => Json::List(vec![Json::str("label"), Json::str(v), t.clone()]),
        }
    }
}

/// 원인 문구 → 찾지 못한 대상들 (`failed_targets`).
pub fn failed_targets(message: &str) -> Vec<Target> {
    let Some(m) = fail_target_re().captures(message) else {
        return Vec::new();
    };
    let raw = py::strip(&m[1]).to_string();
    let mut out = Vec::new();
    fn walk(v: &Json, out: &mut Vec<Target>) {
        match v {
            Json::Str(s) => out.push(Target::Id(s.clone())),
            Json::Dict(_) => {
                if let Some(Json::Str(id)) = v.get("id") {
                    out.push(Target::Id(id.clone()));
                } else if v.get("label").is_some() || v.get("contains").is_some() {
                    let lab = match v.get("label") {
                        Some(l) if l.truthy() => Some(l.clone()),
                        _ => v.get("contains").cloned(),
                    };
                    match lab {
                        Some(d @ Json::Dict(_)) => {
                            walk(d.get("target").unwrap_or(&Json::Null), out)
                        }
                        Some(
                            l @ (Json::Str(_) | Json::Int(_) | Json::Float(_) | Json::Bool(_)),
                        ) => out.push(Target::Label(
                            l.py_str(),
                            v.get("type").cloned().unwrap_or(Json::Null),
                        )),
                        _ => {}
                    }
                } else {
                    for k in [
                        "visible", "exists", "hittable", "for", "target", "on", "not",
                    ] {
                        if let Some(x) = v.get(k) {
                            walk(x, out);
                        }
                    }
                    for k in ["all", "any"] {
                        if let Some(Json::List(items)) = v.get(k) {
                            for x in items {
                                walk(x, out);
                            }
                        }
                    }
                }
            }
            Json::List(items) => {
                for x in items {
                    walk(x, out);
                }
            }
            _ => {}
        }
    }
    match Json::loads(&raw) {
        Some(v) => walk(&v, &mut out),
        None => {
            let s = if !raw.is_empty() && !raw.starts_with('{') {
                raw.split(", ").next().unwrap_or_default().to_string()
            } else {
                raw.clone()
            };
            walk(&Json::Str(s), &mut out);
        }
    }
    out
}

fn plain_id_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(&R, r"^[A-Za-z0-9_.\-]+$", "")
}

/// 실패 대상과 비슷한 요소 → 시나리오에 쓸 대상 글자 (`suggest_targets`). 실패 시점 화면에서 하나만 맞는 것만이에요.
pub fn suggest_targets(message: &str, dump_text: Option<&str>) -> Vec<String> {
    let limit = 3;
    let els = elements(dump_text.unwrap_or_default());
    if els.is_empty() {
        return Vec::new();
    }
    let yq = |v: &str| {
        if plain_id_re().is_match(v) {
            v.to_string()
        } else {
            Json::str(v).dumps(None)
        }
    };
    let mut found: Vec<String> = Vec::new();
    let mut used: HashSet<usize> = HashSet::new();
    for t in failed_targets(message) {
        let want = t.value().to_lowercase();
        if want.is_empty() {
            continue;
        }
        let t_kind = match t {
            Target::Id(_) => "id",
            Target::Label(..) => "label",
        };
        let mut scored: Vec<(f64, &str, String, usize)> = Vec::new();
        for (idx, e) in els.iter().enumerate() {
            for (kind, val) in [("id", &e.id), ("label", &e.label)] {
                let Some(val) = val.as_deref().filter(|v| !v.is_empty()) else {
                    continue;
                };
                if val.starts_with("_Tt") {
                    continue;
                }
                let v = val.split('\n').next().unwrap_or_default().to_string();
                let low = v.to_lowercase();
                if low == want && kind == t_kind {
                    continue;
                }
                let mut r = difflib::ratio(&want, &low);
                if want.contains(&low) || low.contains(&want) {
                    r = r.max(0.75);
                }
                if r >= 0.75 {
                    scored.push((r, kind, v, idx));
                }
            }
        }
        let best = scored.iter().map(|x| x.0).fold(0.0, f64::max);
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (r, kind, v, idx) in scored {
            if used.contains(&idx) || r < best - 0.1 {
                continue;
            }
            let e = &els[idx];
            let sel = if kind == "id" {
                if els
                    .iter()
                    .filter(|x| x.id.as_deref() == Some(v.as_str()))
                    .count()
                    != 1
                {
                    continue;
                }
                yq(&v)
            } else {
                let typ = dump_type(&e.typ);
                let same = els
                    .iter()
                    .filter(|x| x.first_label() == v && dump_type(&x.typ) == typ)
                    .count();
                if same != 1 {
                    continue;
                }
                let key = if e.label.as_deref().unwrap_or_default().contains('\n') {
                    "contains"
                } else {
                    "label"
                };
                format!("{{ type: {typ}, {key}: {} }}", Json::str(&v).dumps(None))
            };
            let mut desc = e.typ.clone();
            if let Some(label) = e.label.as_deref().filter(|l| !l.is_empty()) {
                if kind == "id" {
                    let first = py::splitlines(label).first().copied().unwrap_or_default();
                    let short: String = first.chars().take(30).collect();
                    desc.push_str(&format!(" \"{short}\""));
                }
            }
            let line = format!("{sel}  ({desc}, 비슷함 {}%)", (r * 100.0) as i64);
            if !found
                .iter()
                .any(|x| x.split("  (").next().unwrap_or_default() == sel)
            {
                found.push(line);
                used.insert(idx);
            }
            if found.len() >= limit {
                return found;
            }
        }
    }
    found
}

/// 실패 원인 아래에 붙일 제안 줄 (`suggestion_lines`).
pub fn suggestion_lines(message: &str, dump_text: Option<&str>) -> Vec<String> {
    let els = elements(dump_text.unwrap_or_default());
    let text = dump_text.unwrap_or_default();
    let present: Vec<String> = failed_targets(message)
        .into_iter()
        .filter(|t| {
            let v = t.value();
            if v.is_empty() {
                return false;
            }
            let in_els = els.iter().any(|e| match t {
                Target::Id(_) => e.id.as_deref() == Some(v),
                Target::Label(..) => e.first_label() == v,
            });
            in_els
                || (matches!(t, Target::Id(_))
                    && py::re(
                        &format!(r"(#|identifier: '){}(\s|'|$)", regex::escape(v)),
                        "m",
                    )
                    .is_ok_and(|re| re.is_match(text)))
        })
        .map(|t| t.value().to_string())
        .collect();
    if let Some(first) = present.first() {
        return vec![format!(
            "   '{first}'은(는) 실패 시점 화면 구조에 있습니다 → 이름 문제가 아님. 가려졌거나(팝업·시트) 화면 밖이면 \
             scroll-to·swipe, 늦게 뜨면 timeout을 늘리세요"
        )];
    }
    let tips = suggest_targets(message, dump_text);
    if tips.is_empty() {
        return Vec::new();
    }
    std::iter::once("   대신 이 대상? (실패 시점 화면에 하나만 있는 비슷한 요소):".to_string())
        .chain(tips.iter().map(|t| format!("     → {t}")))
        .collect()
}

fn compact_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(
        &R,
        r"^(\s*)(\w[\w ]*?), 0x[0-9a-f]+, \{\{([-\d.]+), ([-\d.]+)\}, \{([-\d.]+), ([-\d.]+)\}\}(.*)$",
        "",
    )
}

fn state_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(&R, r", (Selected|Disabled|Enabled)", "")
}

fn int_of(text: &str) -> i64 {
    text.parse::<f64>().map(|f| f.trunc() as i64).unwrap_or(0)
}

/// XCUITest debugDescription → ID/라벨이 있는 줄만, 좌표는 줄여서 (`compact_tree`).
pub fn compact_tree(text: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for raw in py::splitlines(text) {
        let Some(m) = py::re_match(compact_re(), raw) else {
            continue;
        };
        let (indent, kind, rest) = (&m[1], &m[2], &m[7]);
        if !rest.contains("identifier:") && !rest.contains("label:") {
            continue;
        }
        if ["Other", "Image", "ScrollView", "Window"].contains(&py::strip(kind))
            && !rest.contains("label:")
        {
            continue;
        }
        let rest = state_re().replace_all(rest, " $1");
        lines.push(format!(
            "{indent}{kind}{rest} @{},{} {}x{}",
            int_of(&m[3]),
            int_of(&m[4]),
            int_of(&m[5]),
            int_of(&m[6])
        ));
    }
    lines
}

// ─────────────────────────────── 앱 상태 / 동기화 ───────────────────────────────

/// `git -C <폴더> <인자...>`의 출력(앞뒤 공백 뺌). 실패하면 `None`이에요 (`git`).
pub fn git<S: AsRef<str>>(app_dir: &Path, args: &[S]) -> Option<String> {
    let mut cmd = vec![
        "git".to_string(),
        "-C".into(),
        app_dir.display().to_string(),
    ];
    cmd.extend(args.iter().map(|a| a.as_ref().to_string()));
    let r = sh(&cmd).ok()?;
    (r.code == 0).then(|| py::strip(&r.stdout).to_string())
}

static APP_STATE_CACHE: Mutex<Option<HashMap<String, Json>>> = Mutex::new(None);

/// 앱 커밋이 바뀌었을 때(워크트리 최신화) 다음 [`app_state`]가 다시 계산하게 해요 (`forget_app_state`).
pub fn forget_app_state() {
    *APP_STATE_CACHE.lock().unwrap() = None;
}

/// 앱 소스 상태: 경로, 브랜치, 커밋, 미커밋 변경 해시 (`app_state`). 한 번 실행 안에서는 다시 써요.
pub fn app_state(ws: &Workspace) -> Json {
    let key = format!(
        "{:?}\0{:?}\0{}\0{}",
        ws.app_dir(),
        ws.project,
        ws.scheme.py_repr(),
        ws.configuration.py_repr()
    );
    if let Some(hit) = APP_STATE_CACHE
        .lock()
        .unwrap()
        .get_or_insert_default()
        .get(&key)
    {
        return hit.clone();
    }
    let state = compute_app_state(ws);
    APP_STATE_CACHE
        .lock()
        .unwrap()
        .get_or_insert_default()
        .insert(key, state.clone());
    state
}

fn path_text(p: &Option<PathBuf>) -> String {
    p.as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "None".into())
}

/// 파이썬 `os.stat().st_mtime`(초 + 나노초 × 1e-9).
pub fn st_mtime(meta: &std::fs::Metadata) -> f64 {
    use std::os::unix::fs::MetadataExt;
    meta.mtime() as f64 + meta.mtime_nsec() as f64 * 1e-9
}

fn compute_app_state(ws: &Workspace) -> Json {
    let d = ws.app_dir().unwrap_or_default();
    let mut state = Json::from_pairs([
        ("appPath", Json::str(path_text(&ws.project))),
        ("scheme", Json::from_yaml(&ws.scheme)),
        ("configuration", Json::from_yaml(&ws.configuration)),
    ]);
    if ws.platform == "android" {
        state.set("scheme", Json::str(&ws.module));
        state.set("configuration", Json::str(&ws.variant));
    }
    if let Some(branch) = git(&d, &["rev-parse", "--abbrev-ref", "HEAD"]) {
        state.set("branch", Json::str(branch));
        state.set(
            "commit",
            Json::opt_str(git(&d, &["rev-parse", "--short", "HEAD"])),
        );
        let spec = app_pathspec(ws);
        state.set("appTree", Json::opt_str(app_tree_hash(ws, "HEAD")));
        let mut status_args = vec![
            "status".to_string(),
            "--porcelain".into(),
            "--untracked-files=normal".into(),
            "--".into(),
        ];
        status_args.extend(spec.iter().cloned());
        let status = git(&d, &status_args).unwrap_or_default();
        let mut diff_args = vec!["diff".to_string(), "HEAD".into(), "--".into()];
        diff_args.extend(spec.iter().cloned());
        let diff = git(&d, &diff_args).unwrap_or_default();
        let dirty = if status.is_empty() {
            String::new()
        } else {
            let mut h = Sha1::new();
            h.update(format!("{status}{diff}").as_bytes());
            h.hexdigest()[..12].to_string()
        };
        state.set("dirty", Json::str(dirty));
        state.set(
            "dirtyFiles",
            Json::int(if status.is_empty() {
                0
            } else {
                py::splitlines(&status).len() as i64
            }),
        );
    } else {
        let mut files = gen_ids::iter_swift_files(std::slice::from_ref(&d), &cwd());
        base::sort_paths(&mut files);
        let mut h = Sha1::new();
        for f in files {
            let m = std::fs::metadata(&f).map(|m| st_mtime(&m)).unwrap_or(0.0);
            h.update(format!("{}:{}", f.display(), py::float_repr(m)).as_bytes());
        }
        state.set("sourceHash", Json::str(&h.hexdigest()[..12]));
    }
    state
}

/// 그 커밋에서 앱 파일만의 내용 해시 (`app_tree_hash`). QA 폴더처럼 뺀 경로는 빠져요.
pub fn app_tree_hash(ws: &Workspace, rev: &str) -> Option<String> {
    let excluded: Vec<String> = app_pathspec(ws)
        .iter()
        .filter(|x| x.starts_with(":(exclude)"))
        .map(|x| {
            format!(
                "{}/",
                x.split_once(')')
                    .map(|(_, r)| r)
                    .unwrap_or_default()
                    .trim_end_matches('/')
            )
        })
        .collect();
    let listing = git(&ws.app_dir().unwrap_or_default(), &["ls-tree", "-r", rev])?;
    let tree: Vec<&str> = py::splitlines(&listing)
        .into_iter()
        .filter(|l| {
            let path = l.split_once('\t').map(|(_, p)| p).unwrap_or(l);
            !excluded.iter().any(|e| path.starts_with(e.as_str()))
        })
        .collect();
    let mut h = Sha1::new();
    h.update(tree.join("\n").as_bytes());
    Some(h.hexdigest()[..12].to_string())
}

/// 작업공간이 앱 레포 안(QA 폴더)이면 앱 변경 감지에서 빼요 (`app_pathspec`).
pub fn app_pathspec(ws: &Workspace) -> Vec<String> {
    let app_dir = ws.app_dir().unwrap_or_default();
    match ws.root.strip_prefix(&app_dir) {
        Ok(rel) => {
            let rel = if rel.as_os_str().is_empty() {
                ".".to_string()
            } else {
                rel.display().to_string()
            };
            vec![".".into(), format!(":(exclude){rel}")]
        }
        Err(_) => vec![".".into()],
    }
}

pub const SAME_KEYS: [&str; 6] = [
    "appPath",
    "scheme",
    "configuration",
    "appTree",
    "dirty",
    "sourceHash",
];

/// `.qakit/<이름>.json` (`load_state`).
pub fn load_state(ws: &Workspace, name: &str) -> Option<Json> {
    let f = ws.state_dir().join(format!("{name}.json"));
    Json::loads(&py::read_text(&f).ok()?)
}

/// `.qakit/<이름>.json`에 `savedAt`을 붙여 써요 (`save_state`).
pub fn save_state(ws: &Workspace, name: &str, data: &Json) -> Result<()> {
    let _ = std::fs::create_dir(ws.state_dir());
    let mut data = data.clone();
    data.set("savedAt", Json::str(base::iso_now()));
    base::write_file(
        &ws.state_dir().join(format!("{name}.json")),
        data.dumps(Some(2)),
    )
}

fn get_or_null<'a>(d: &'a Json, k: &str) -> &'a Json {
    d.get(k).unwrap_or(&Json::Null)
}

fn parent_name(path: &str) -> String {
    Path::new(path)
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// 빌드 기록과 지금 앱 상태의 다른 점 (`describe_change`).
pub fn describe_change(old: Option<&Json>, new: &Json) -> String {
    let Some(old) = old.filter(|o| o.truthy()) else {
        return "빌드 기록 없음".into();
    };
    let mut parts = Vec::new();
    let differ = |k: &str| get_or_null(old, k) != get_or_null(new, k);
    if differ("appPath") {
        parts.push(format!(
            "앱 경로 {} → {}",
            parent_name(old.get_str("appPath").unwrap_or_default()),
            parent_name(new.get_str("appPath").unwrap_or_default())
        ));
    }
    let or_git = |v: &Json| {
        if v.truthy() {
            v.py_str()
        } else {
            "(git 아님)".into()
        }
    };
    if differ("branch") {
        parts.push(format!(
            "브랜치 {} → {}",
            or_git(get_or_null(old, "branch")),
            or_git(get_or_null(new, "branch"))
        ));
    } else if differ("commit") && differ("appTree") {
        parts.push(format!(
            "커밋 {} → {}",
            get_or_null(old, "commit").py_str(),
            get_or_null(new, "commit").py_str()
        ));
    }
    if differ("dirty") {
        parts.push(format!(
            "미커밋 변경 {}개 파일",
            new.get("dirtyFiles")
                .cloned()
                .unwrap_or(Json::int(0))
                .py_str()
        ));
    }
    if differ("sourceHash") {
        parts.push("소스 변경".into());
    }
    for k in ["scheme", "configuration"] {
        if differ(k) {
            parts.push(format!(
                "{k} {} → {}",
                get_or_null(old, k).py_str(),
                get_or_null(new, k).py_str()
            ));
        }
    }
    parts.join(", ")
}

/// 앱이 마지막 빌드 뒤 바뀌었나 (`app_changed`) → `(바뀜, 까닭, 지금 상태)`.
pub fn app_changed(ws: &Workspace) -> (bool, String, Json) {
    let old = load_state(ws, &ws.state_name);
    let new = app_state(ws);
    let same = |k: &str| -> bool {
        let Some(old) = old.as_ref() else {
            return false;
        };
        if k == "appTree" && old.get("appTree").is_none() {
            return old.get_truthy("commit")
                && Json::opt_str(app_tree_hash(ws, &old.get("commit").unwrap().py_str()))
                    == *get_or_null(&new, "appTree");
        }
        get_or_null(old, k) == get_or_null(&new, k)
    };
    let changed = old.as_ref().is_none_or(|o| !o.truthy()) || !SAME_KEYS.iter().all(|k| same(k));
    let why = if changed {
        describe_change(old.as_ref(), &new)
    } else {
        String::new()
    };
    (changed, why, new)
}

// ─────────────────────────────── QA 워크트리 최신화 ───────────────────────────────
// QA 워크트리 브랜치(qa/workspace)는 그대로 둬요. 따라갈 브랜치(develop)가 앞서 있으면 그 커밋을 QA 쪽으로 가져와요.
// 다른 브랜치로 병합하거나 push하지 않아요.

type FetchKey = (String, Option<String>);

static PREFETCH: Mutex<Option<HashMap<FetchKey, JoinHandle<()>>>> = Mutex::new(None);
static FETCHED: Mutex<Option<HashSet<FetchKey>>> = Mutex::new(None);

fn app_override() -> bool {
    base::overrides().app.is_some_and(|a| !a.is_empty())
}

/// test · run 시작 때 QA 워크트리의 `git fetch`를 미리 뒤에서 시작해요 (`prefetch_worktree`).
pub fn prefetch_worktree(ws: &Workspace) {
    let Some(app_dir) = ws.app_dir() else {
        return;
    };
    if ws.worktree_update == "off" || app_override() || !build::is_qa_worktree(&app_dir) {
        return;
    }
    let base = &ws.worktree_base;
    let key: FetchKey = (
        app_dir.display().to_string(),
        (!base.contains('*')).then(|| base.clone()),
    );
    let mut pre = PREFETCH.lock().unwrap();
    let pre = pre.get_or_insert_default();
    let fetched = FETCHED.lock().unwrap();
    if pre.contains_key(&key) || fetched.as_ref().is_some_and(|f| f.contains(&key)) {
        return;
    }
    let (repo, branch) = key.clone();
    let handle = std::thread::spawn(move || git_fetch_now(&repo, branch.as_deref()));
    pre.insert(key, handle);
}

/// `branch`가 없으면 origin 전체를 가져와요. 미리 시작한 fetch가 있으면 그것을 기다려요 (`_git_quiet_fetch`).
fn git_quiet_fetch(repo_dir: &Path, branch: Option<&str>) {
    let key: FetchKey = (repo_dir.display().to_string(), branch.map(String::from));
    FETCHED
        .lock()
        .unwrap()
        .get_or_insert_default()
        .insert(key.clone());
    let handle = PREFETCH
        .lock()
        .unwrap()
        .get_or_insert_default()
        .remove(&key);
    if let Some(handle) = handle {
        // 35초까지만 기다려요.
        let deadline = std::time::Instant::now() + Duration::from_secs(35);
        while !handle.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        return;
    }
    git_fetch_now(&repo_dir.display().to_string(), branch);
}

fn git_fetch_now(repo_dir: &str, branch: Option<&str>) {
    if git(Path::new(repo_dir), &["remote"])
        .filter(|r| !r.is_empty())
        .is_none()
    {
        return;
    }
    let mut env: Vec<(String, String)> = std::env::vars().collect();
    env.retain(|(k, _)| k != "GIT_TERMINAL_PROMPT");
    env.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
    let mut cmd = vec![
        "git", "-C", repo_dir, "fetch", "--quiet", "--prune", "origin",
    ];
    if let Some(b) = branch {
        cmd.push(b);
    }
    let _ = base::capture(
        &cmd,
        None,
        Some(&env),
        None,
        Some(Duration::from_secs(30)),
        true,
    );
}

#[derive(PartialEq, PartialOrd)]
enum NaturalPart {
    Text(String),
    Number(u128),
}

/// `release/*` 같은 패턴에 맞는 브랜치 중 버전이 가장 높은 것 (`latest_matching_branch`).
pub fn latest_matching_branch(repo_dir: &Path, pattern: &str) -> Option<String> {
    let out = git(
        repo_dir,
        &[
            "for-each-ref",
            "--sort=-version:refname",
            "--format=%(refname)",
            &format!("refs/remotes/origin/{pattern}"),
            &format!("refs/heads/{pattern}"),
        ],
    )
    .unwrap_or_default();
    let mut names: Vec<String> = Vec::new();
    for r in py::splitlines(&out) {
        let name = r
            .strip_prefix("refs/remotes/origin/")
            .or_else(|| r.strip_prefix("refs/heads/"))
            .unwrap_or(r)
            .to_string();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let digits = Regex::new(r"\d+").unwrap();
    let key = |n: &str| -> Vec<NaturalPart> {
        let mut parts = Vec::new();
        let mut last = 0;
        for m in digits.find_iter(n) {
            parts.push(NaturalPart::Text(n[last..m.start()].to_string()));
            parts.push(NaturalPart::Number(m.as_str().parse().unwrap_or(u128::MAX)));
            last = m.end();
        }
        parts.push(NaturalPart::Text(n[last..].to_string()));
        parts
    };
    let mut best: Option<(Vec<NaturalPart>, String)> = None;
    for n in names {
        let k = key(&n);
        if best.as_ref().is_none_or(|(bk, _)| k > *bk) {
            best = Some((k, n));
        }
    }
    best.map(|(_, n)| n)
}

/// QA 워크트리 상태 (`worktree_status`).
#[derive(Clone, Debug)]
pub struct WorktreeStatus {
    pub base: String,
    pub reference: Option<String>,
    pub branch: Option<String>,
    pub behind: i64,
}

/// QA 워크트리가 따라갈 브랜치보다 몇 커밋 뒤처졌는지 (`worktree_status`). QA 워크트리가 아니면 `None`이에요.
pub fn worktree_status(ws: &Workspace, base: Option<&str>, fetch: bool) -> Option<WorktreeStatus> {
    let d = ws.app_dir()?;
    if app_override() || !build::is_qa_worktree(&d) {
        return None;
    }
    let mut base = base
        .filter(|b| !b.is_empty())
        .unwrap_or(&ws.worktree_base)
        .to_string();
    if fetch {
        git_quiet_fetch(&d, (!base.contains('*')).then_some(base.as_str()));
    }
    if base.contains('*') {
        base = latest_matching_branch(&d, &base).unwrap_or(base);
    }
    let refs: Vec<String> = [format!("origin/{base}"), base.clone()]
        .into_iter()
        .filter(|r| git(&d, &["rev-parse", "--verify", "--quiet", r]).is_some())
        .collect();
    let mut reference = refs.first().cloned();
    for other in refs.iter().skip(1) {
        if let Some(r) = &reference {
            if git(&d, &["merge-base", "--is-ancestor", r, other]).is_some() {
                reference = Some(other.clone());
            }
        }
    }
    let branch = git(&d, &["rev-parse", "--abbrev-ref", "HEAD"]);
    let behind = match &reference {
        Some(r) => git(&d, &["rev-list", "--count", &format!("HEAD..{r}")])
            .filter(|s| !s.is_empty())
            .map(|s| s.parse().unwrap_or(0))
            .unwrap_or(0),
        None => 0,
    };
    Some(WorktreeStatus {
        base,
        reference,
        branch,
        behind,
    })
}

fn opt(s: &Option<String>) -> String {
    s.clone().unwrap_or_else(|| "None".into())
}

/// 따라갈 브랜치의 새 커밋을 QA 워크트리로 가져와요 (`update_worktree`). `strict`가 아니면 실패해도 경고만 해요.
pub fn update_worktree(
    ws: &Workspace,
    base: Option<&str>,
    check_only: bool,
    strict: bool,
) -> Result<bool> {
    let stop = |msg: String, hint: Option<String>| -> Result<bool> {
        if strict {
            let mut f = Fail::new(msg);
            if let Some(h) = hint {
                f = f.hint(h);
            }
            return Err(f);
        }
        warn(&format!(
            "{msg}{}",
            hint.map(|h| format!(" → {h}")).unwrap_or_default()
        ));
        Ok(false)
    };
    let Some(st) = worktree_status(ws, base, true) else {
        return stop(
            "앱 폴더가 QA 워크트리가 아닙니다.".into(),
            Some("qakit init <앱> --worktree 로 만든 작업공간에서 실행하세요".into()),
        );
    };
    let Some(reference) = st.reference.clone() else {
        return stop(
            format!("따라갈 브랜치 '{}'를 찾지 못했습니다.", st.base),
            Some("qakit.yml의 worktree.base 또는 --from <브랜치>".into()),
        );
    };
    let d = ws.app_dir().unwrap_or_default();
    let branch = opt(&st.branch);
    let n = st.behind;
    if n == 0 {
        if strict {
            ok(&format!(
                "QA 워크트리({branch})가 {reference} 기준 최신입니다"
            ));
        }
        return Ok(true);
    }
    if check_only {
        warn(&format!(
            "QA 워크트리({branch})가 {reference}보다 {n}커밋 뒤처져 있습니다 → qakit worktree-update"
        ));
        return Ok(true);
    }
    let mut args = vec![
        "status".to_string(),
        "--porcelain".into(),
        "--untracked-files=no".into(),
        "--".into(),
    ];
    args.extend(app_pathspec(ws));
    if git(&d, &args).is_some_and(|s| !s.is_empty()) {
        return stop(
            format!("QA 워크트리({branch})가 {reference}보다 {n}커밋 뒤처졌지만, 앱 소스에 미커밋 변경이 있어 가져오지 않았습니다."),
            Some("변경을 커밋하거나 정리한 뒤 qakit worktree-update".into()),
        );
    }
    if ws.swiftui_manifest().exists() {
        return stop(
            "SwiftUI ID 삽입이 복원되지 않은 상태라 가져오지 않았습니다.".into(),
            Some("qakit swiftui-ids --restore 후 다시".into()),
        );
    }
    let before = opt(&git(&d, &["rev-parse", "--short", "HEAD"]));
    info(&format!(
        "🔄 QA 워크트리({branch})가 {reference}보다 {n}커밋 뒤처짐 → {reference}에서 가져와 최신화 (QA 브랜치 유지, push 안 함)"
    ));
    let d_text = d.display().to_string();
    let r = sh(&[
        "git",
        "-C",
        &d_text,
        "merge",
        "--no-edit",
        "-m",
        &format!("Merge {reference} into {branch} (qakit worktree-update)"),
        &reference,
    ])?;
    if r.code != 0 {
        sh(&["git", "-C", &d_text, "merge", "--abort"])?;
        let conflicts: Vec<&str> = py::splitlines(&r.stdout)
            .into_iter()
            .filter(|l| l.contains("CONFLICT"))
            .take(5)
            .collect();
        let extra = if conflicts.is_empty() {
            String::new()
        } else {
            format!("\n   {}", conflicts.join("\n   "))
        };
        return stop(
            format!("{reference}를 가져오다 충돌이 나서 되돌렸습니다.{extra}"),
            Some(format!("직접 해결: git -C {d_text} merge {reference}")),
        );
    }
    forget_app_state();
    ok(&format!(
        "{reference}의 {n}커밋을 가져옴 ({before} → {}). 다음 test/run이 앱을 다시 빌드합니다",
        opt(&git(&d, &["rev-parse", "--short", "HEAD"]))
    ));
    Ok(true)
}

/// test · run 전에: QA 워크트리가 뒤처졌으면 가져와요 (`follow_worktree`, qakit.yml `worktree.update`).
/// QA 워크트리가 아닌 작업공간(`init --in-project` 등)은 조용히 넘어가요 — 직접 부르는 `qakit worktree-update`만 알려요.
pub fn follow_worktree(ws: &Workspace) -> Result<()> {
    if ws.worktree_update == "off" || app_override() {
        return Ok(());
    }
    if !ws.app_dir().is_some_and(|d| build::is_qa_worktree(&d)) {
        return Ok(());
    }
    update_worktree(ws, None, ws.worktree_update == "warn", false)?;
    Ok(())
}

/// UI용 QA 워크트리 상태 (`worktree_info`). QA 워크트리가 아니면 `{"worktree": false}`예요.
pub fn worktree_info(ws: &Workspace, fetch: bool) -> Json {
    let Some(st) = worktree_status(ws, None, fetch) else {
        return Json::from_pairs([("worktree", Json::Bool(false))]);
    };
    let d = ws.app_dir().unwrap_or_default();
    let fmt = "%h\x1f%s\x1f%an\x1f%cr";
    let mut incoming = Vec::new();
    if let (Some(r), true) = (&st.reference, st.behind > 0) {
        let log = git(
            &d,
            &[
                "log",
                &format!("--format={fmt}"),
                "-n",
                "15",
                &format!("HEAD..{r}"),
            ],
        )
        .unwrap_or_default();
        for line in py::splitlines(&log) {
            let mut parts: Vec<&str> = line.split('\x1f').collect();
            parts.resize(parts.len().max(4), "");
            incoming.push(Json::from_pairs([
                ("hash", Json::str(parts[0])),
                ("subject", Json::str(parts[1])),
                ("author", Json::str(parts[2])),
                ("when", Json::str(parts[3])),
            ]));
        }
    }
    let head_text = git(&d, &["log", "-1", &format!("--format={fmt}")]).unwrap_or_default();
    let head: Vec<&str> = head_text.split('\x1f').collect();
    let mut branches = Vec::new();
    let refs = git(
        &d,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--count=60",
            "--format=%(refname:short)\x1f%(committerdate:relative)",
            "refs/remotes/origin",
        ],
    )
    .unwrap_or_default();
    for line in py::splitlines(&refs) {
        let mut parts: Vec<&str> = line.split('\x1f').collect();
        parts.resize(parts.len().max(2), "");
        let name = parts[0].strip_prefix("origin/").unwrap_or(parts[0]);
        if !name.is_empty()
            && name != "HEAD"
            && name != "origin"
            && Some(name) != st.branch.as_deref()
        {
            branches.push(Json::from_pairs([
                ("name", Json::str(name)),
                ("when", Json::str(parts[1])),
            ]));
        }
    }
    let mut args = vec![
        "status".to_string(),
        "--porcelain".into(),
        "--untracked-files=no".into(),
        "--".into(),
    ];
    args.extend(app_pathspec(ws));
    let dirty = git(&d, &args).is_some_and(|s| !s.is_empty());
    Json::from_pairs([
        ("base", Json::str(&st.base)),
        ("ref", Json::opt_str(st.reference.clone())),
        ("branch", Json::opt_str(st.branch.clone())),
        ("behind", Json::int(st.behind)),
        ("worktree", Json::Bool(true)),
        ("configured", Json::str(&ws.worktree_base)),
        ("mode", Json::str(&ws.worktree_update)),
        ("dirty", Json::Bool(dirty)),
        ("incoming", Json::List(incoming)),
        (
            "head",
            Json::from_pairs([
                ("hash", Json::str(head.first().copied().unwrap_or_default())),
                (
                    "subject",
                    Json::str(head.get(1).copied().unwrap_or_default()),
                ),
                ("when", Json::str(head.get(3).copied().unwrap_or_default())),
            ]),
        ),
        ("branches", Json::List(branches)),
        ("appDir", Json::str(d.display().to_string())),
    ])
}

fn worktree_line_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(&R, r"^worktree:\s*(#.*)?$", "")
}

fn comment_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(&R, r"\s+#.*$", "")
}

/// qakit.yml의 `worktree.base` · `update`만 고쳐요 (`set_worktree_config`). 나머지 줄 · 주석은 그대로예요.
pub fn set_worktree_config(ws: &Workspace, base: Option<&str>, mode: Option<&str>) -> Result<()> {
    let p = &ws.config_path;
    let text = py::read_text(p).map_err(|e| Fail::new(e.to_string()))?;
    let mut lines: Vec<String> = py::splitlines_keepends(&text)
        .into_iter()
        .map(String::from)
        .collect();
    let start = match lines.iter().position(|l| {
        // `$`는 끝의 줄바꿈 앞에서도 맞아요(파이썬 re).
        let body = l.strip_suffix('\n').unwrap_or(l);
        worktree_line_re().is_match(body)
    }) {
        Some(i) => i,
        None => {
            lines.push("\nworktree:\n".into());
            lines.len() - 1
        }
    };
    let mut end = start + 1;
    while end < lines.len()
        && (lines[end].starts_with([' ', '\t']) || py::strip(&lines[end]).is_empty())
    {
        end += 1;
    }
    for (key, val) in [("base", base), ("update", mode)] {
        let Some(val) = val else { continue };
        let key_re = py::re_static(&format!(r"^\s+{key}:"), "");
        let idx = (start + 1..end).find(|&i| key_re.is_match(&lines[i]));
        let new = format!("  {key}: {val}\n");
        match idx {
            None => {
                lines.insert(start + 1, new);
                end += 1;
            }
            Some(i) => {
                let line = lines[i].trim_end_matches('\n').to_string();
                let comment = comment_re()
                    .find(&line)
                    .map(|m| m.as_str().to_string())
                    .unwrap_or_default();
                lines[i] = format!("{}{comment}\n", new.trim_end_matches('\n'));
            }
        }
    }
    base::write_file(p, lines.concat())
}

/// `qakit worktree-update`.
pub fn cmd_worktree_update(workspace: Option<&str>, base: Option<&str>, check: bool) -> Result<()> {
    let ws = base::find_workspace(workspace)?;
    update_worktree(&ws, base, check, true)?;
    Ok(())
}

static AUTO_SYNCED: Mutex<Option<HashSet<PathBuf>>> = Mutex::new(None);

/// test · run 전 앱 변경 반영 (`auto_sync`). 한 명령 안에서는 한 번만 해요.
pub fn auto_sync(ws: &mut Workspace) -> Result<()> {
    if !AUTO_SYNCED
        .lock()
        .unwrap()
        .get_or_insert_default()
        .insert(ws.root.clone())
    {
        return Ok(());
    }
    follow_worktree(ws)?;
    if build::value_is(&ws.sync_mode, "off") {
        return Ok(());
    }
    let (changed, why, _) = app_changed(ws);
    if !changed {
        return Ok(());
    }
    if build::value_is(&ws.sync_mode, "warn") {
        warn(&format!(
            "앱이 마지막 빌드 이후 바뀌었습니다 ({why}). 최신 상태로 테스트하려면 qakit sync"
        ));
        return Ok(());
    }
    info(&format!("🔄 앱 변경 감지 ({why}) → 동기화"));
    do_sync(ws, false, false, false)
}

/// `qakit sync`.
pub fn cmd_sync(workspace: Option<&str>, rebuild: bool, skip_build: bool) -> Result<()> {
    let mut ws = base::find_workspace(workspace)?;
    do_sync(&mut ws, true, rebuild, skip_build)
}

fn runner_prefix_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(&R, r"^.*/Runner/", "")
}

/// 앱 빌드 · ID 다시 만들기 · 테스트 코드 컴파일 확인 (`do_sync`).
pub fn do_sync(
    ws: &mut Workspace,
    compile_check: bool,
    force_build: bool,
    skip_build: bool,
) -> Result<()> {
    let (changed, why, state) = app_changed(ws);
    let branch = state.get("branch").filter(|b| b.truthy()).map(Json::py_str);
    let mut line = format!("앱: {}", path_text(&ws.project));
    if let Some(b) = &branch {
        line.push_str(&format!(
            "  [{b} @ {}{}]",
            get_or_null(&state, "commit").py_str(),
            if state.get_truthy("dirty") {
                format!(", 미커밋 {}개", get_or_null(&state, "dirtyFiles").py_str())
            } else {
                String::new()
            }
        ));
    }
    info(&line);
    if skip_build {
        info(&format!(
            "1) 앱 빌드 생략 (--skip-build){}",
            if changed {
                format!(" — 주의: 설치된 앱과 소스가 다름 ({why})")
            } else {
                String::new()
            }
        ));
    } else if changed || force_build {
        info(&format!(
            "1) 앱 재빌드: {}",
            if why.is_empty() { "요청" } else { &why }
        ));
        setup::cmd_build_app_ws(ws)?;
    } else {
        ok("1) 설치된 앱이 최신");
    }
    if ws.platform == "android" {
        ok("동기화 완료");
        return Ok(());
    }
    info("2) ID 상수 재생성");
    generate_ids(ws, false)?;
    let mut broken = false;
    if compile_check {
        info("3) 테스트 코드 컴파일 확인");
        let udid = device::ensure_booted(ws)?;
        build::ensure_runner(ws)?;
        let r = sh(&[
            "xcodebuild".to_string(),
            "build-for-testing".into(),
            "-project".into(),
            ws.runner_project().display().to_string(),
            "-scheme".into(),
            RUNNER_SCHEME.into(),
            "-destination".into(),
            format!("id={udid}"),
            "-derivedDataPath".into(),
            ws.build_dir.join("runner").display().to_string(),
        ])?;
        if r.code == 0 {
            ok("   테스트 코드 정상");
        } else {
            let errors = build::unique(
                py::splitlines(&r.stdout)
                    .into_iter()
                    .filter(|l| l.contains("error:"))
                    .map(py::strip),
            );
            let id_errors = errors.iter().filter(|e| e.contains("QAID")).count();
            info(&format!(
                "❌ 테스트 코드 컴파일 실패 {}건{}",
                errors.len(),
                if id_errors > 0 {
                    format!(" (ID 변경 때문 {id_errors}건)")
                } else {
                    String::new()
                }
            ));
            for e in errors.iter().take(15) {
                info(&format!("   {}", runner_prefix_re().replace(e, "Runner/")));
            }
            info("   → 위 Page/Flow에서 바뀐 ID를 새 QAID로 고치세요 (2)의 삭제/추가 목록 참고)");
            broken = true;
        }
    }
    let workspace_branch = git(&ws.root, &["rev-parse", "--abbrev-ref", "HEAD"]);
    if let (Some(b), Some(wb)) = (&branch, &workspace_branch) {
        if !wb.is_empty()
            && wb != b
            && git(&ws.root, &["rev-parse", "--verify", "--quiet", b]).is_some()
        {
            warn(&format!(
                "작업공간 브랜치({wb})가 앱 브랜치({b})와 다릅니다. 같은 이름의 작업공간 브랜치가 있습니다: git -C {} switch {b}",
                ws.root.display()
            ));
        }
    }
    if broken {
        return Err(Fail::new("동기화는 됐지만 테스트 코드 수정이 필요합니다."));
    }
    ok("동기화 완료");
    Ok(())
}

// ─────────────────────────────── 명령: gen-ids ───────────────────────────────

/// `qakit swiftui-ids --list|--insert|--restore`.
pub fn cmd_swiftui_ids(workspace: Option<&str>, restore: bool, insert: bool) -> Result<()> {
    let ws = base::find_workspace(workspace)?;
    if restore {
        let manifest = ws.swiftui_manifest();
        if !manifest.exists() {
            ok("복원할 삽입이 없습니다 (manifest 없음)");
            return Ok(());
        }
        build::swiftui_restore(&ws, Some(&manifest))?;
        ok("SwiftUI ID 삽입을 되돌렸습니다");
    } else if insert {
        match build::swiftui_insert(&ws)? {
            None => warn("SwiftUI 소스가 없거나 swiftui: off 입니다"),
            Some(_) => ok(&format!(
                "삽입한 채 둡니다. 확인 뒤: qakit swiftui-ids --restore  (git -C {} diff 로 보기)",
                path_text(&ws.app_dir())
            )),
        }
    } else {
        if ws.swiftui == "off" {
            warn("qakit.yml: swiftui: off");
        }
        let items = build::swiftui_list(&ws)?;
        let app_dir = ws.app_dir().unwrap_or_default();
        for x in &items {
            let file = get_or_null(x, "file").py_str();
            let rel = base::relpath(Path::new(&file), &app_dir);
            info(&format!(
                "{}\t{}{}\t{}:{}",
                get_or_null(x, "id").py_str(),
                get_or_null(x, "kind").py_str(),
                if x.get_truthy("overridable") {
                    "  (호출부 ID가 우선)"
                } else {
                    ""
                },
                rel.display(),
                get_or_null(x, "line").py_str()
            ));
        }
        info(&format!("SwiftUI ID {}개", items.len()));
    }
    Ok(())
}

/// `qakit gen-ids [--verify]`.
pub fn cmd_gen_ids(workspace: Option<&str>, verify: bool) -> Result<()> {
    let ws = base::find_workspace(workspace)?;
    let (trees, model) = generate_ids(&ws, false)?;
    if verify {
        verify_ids(&ws, &trees, &model)?;
    }
    Ok(())
}

/// 앱 소스에서 ID 상수 파일(QAIDs.swift)을 만들어요 (`generate_ids`).
pub fn generate_ids(ws: &Workspace, quiet: bool) -> Result<(Vec<gen_ids::Node>, gen_ids::Model)> {
    let sources: Vec<PathBuf> = if ws.id_sources.is_empty() {
        vec![ws.app_dir().unwrap_or_default()]
    } else {
        ws.id_sources.iter().flatten().cloned().collect()
    };
    let here = cwd();
    let (mut trees, model, nfiles) =
        gen_ids::build(&sources, std::slice::from_ref(&ws.root), &here);
    let swiftui = build::swiftui_list(ws)?;
    if !swiftui.is_empty() {
        let ids: Vec<String> = swiftui
            .iter()
            .map(|x| get_or_null(x, "id").py_str())
            .collect();
        gen_ids::merge_ids(&mut trees, &ids, "swiftui");
    }
    let ids: Vec<String> = gen_ids::all_ids(&trees).into_iter().collect();
    let state = app_state(ws);
    let project_parent = ws
        .project
        .as_ref()
        .and_then(|p| p.parent())
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut note = format!("앱: {project_parent}");
    if state.get_truthy("branch") {
        note.push_str(&format!(
            " [{} @ {}]",
            get_or_null(&state, "branch").py_str(),
            get_or_null(&state, "commit").py_str()
        ));
    }
    let ids_file = ws.ids_file();
    base::mkdirs(ids_file.parent().unwrap())?;
    base::write_file(&ids_file, gen_ids::render_swift(&trees, &note))?;

    let prev = load_state(ws, "ids");
    let prev_ids: Option<Vec<String>> = prev.as_ref().filter(|p| p.truthy()).map(|p| {
        p.get("ids")
            .and_then(Json::as_list)
            .map(|l| l.iter().map(Json::py_str).collect())
            .unwrap_or_default()
    });
    save_state(
        ws,
        "ids",
        &Json::from_pairs([("ids", Json::strs(&ids)), ("app", Json::str(&note))]),
    )?;
    if quiet {
        return Ok((trees, model));
    }
    let rel = ids_file.strip_prefix(&ws.root).unwrap_or(&ids_file);
    info(&format!(
        "   소스 {nfiles}개 → ID {}개{} → {}",
        ids.len(),
        if swiftui.is_empty() {
            String::new()
        } else {
            format!(" (SwiftUI {}개 포함)", swiftui.len())
        },
        rel.display()
    ));
    if let Some(prev_ids) = prev_ids {
        let prev: HashSet<&String> = prev_ids.iter().collect();
        let now: HashSet<&String> = ids.iter().collect();
        let mut added: Vec<&String> = now.difference(&prev).copied().collect();
        let mut removed: Vec<&String> = prev.difference(&now).copied().collect();
        added.sort();
        removed.sort();
        if added.is_empty() && removed.is_empty() {
            ok("   ID 변경 없음");
        } else {
            info(&format!(
                "   ID 변경: 추가 {}, 삭제 {}",
                added.len(),
                removed.len()
            ));
            for x in removed.iter().take(30) {
                info(&format!("     - {x}"));
            }
            for x in added.iter().take(30) {
                info(&format!("     + {x}"));
            }
            if removed.len() > 30 || added.len() > 30 {
                info("     ...(일부 생략)");
            }
            let used = used_ids(ws);
            let mut broken: Vec<&String> = removed
                .iter()
                .copied()
                .filter(|r| used.contains(*r))
                .collect();
            broken.sort();
            if !broken.is_empty() {
                warn(&format!(
                    "   테스트에서 쓰던 ID가 삭제됨: {}",
                    broken
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }
    }
    Ok((trees, model))
}

fn used_id_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(&R, r#""([A-Z]\w*(?:\.\w+)+)""#, "")
}

/// 테스트 코드에 글자로 직접 쓴 ID (`used_ids`).
pub fn used_ids(ws: &Workspace) -> HashSet<String> {
    let mut found = HashSet::new();
    if !build::has_swift_runner(ws) {
        return found;
    }
    for f in base::rglob(&ws.runner_dir.join("UITests")) {
        if f.extension().is_none_or(|e| e != "swift") {
            continue;
        }
        if f.components().any(|c| c.as_os_str() == "Generated") {
            continue;
        }
        let text = py::read_text_lossy(&f).unwrap_or_default();
        for c in used_id_re().captures_iter(&text) {
            found.insert(c[1].to_string());
        }
    }
    found
}

/// 만든 ID를 화면 덤프의 런타임 ID와 비교해요 (`verify_ids`).
pub fn verify_ids(ws: &Workspace, trees: &[gen_ids::Node], model: &gen_ids::Model) -> Result<()> {
    let mut dumps = base::glob_sorted(&ws.results_dir.join("dumps"), ".txt");
    if ws.results_dir.join("ui-dump.txt").exists() {
        dumps.push(ws.results_dir.join("ui-dump.txt"));
    }
    if dumps.is_empty() {
        return Err(Fail::new("비교할 화면 덤프가 없습니다.")
            .hint("qakit dump-ui 를 화면별로 몇 번 실행한 뒤 다시 시도하세요."));
    }
    let (matched, missing, external) = gen_ids::verify(
        &gen_ids::all_ids(trees),
        model,
        &dumps,
        &gen_ids::id_types(trees),
    );
    info(&format!(
        "검증 (덤프 {}개): 일치 {}, 불일치 {}, 앱 소스 밖·위치 규칙·선언 타입 차이 {}",
        dumps.len(),
        matched.len(),
        missing.len(),
        external.len()
    ));
    for x in &missing {
        info(&format!("   ❌ 런타임에만 있음: {x}"));
    }
    if !missing.is_empty() {
        return Err(Fail::new("생성 ID와 런타임 ID가 다릅니다.")
            .hint("AutoID 규칙과 gen-ids 규칙 차이 — 도구 버그로 보고하세요."));
    }
    ok("생성 ID가 런타임 ID와 일치");
    Ok(())
}
