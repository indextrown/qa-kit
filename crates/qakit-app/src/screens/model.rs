//! 화면이 쓰는 순수 로직 (8단계): 시나리오 찾기 · 묶기 · 불안정 표시, 실행 기록 필터, 편집기 태그, 커버리지 필터.
//!
//! 웹 화면(`Scenarios.tsx` · `Runs.tsx` · `Editor.tsx` · `Coverage.tsx`)의 계산을 그대로 옮겼어요.
//! core가 돌려주는 JSON(`ui_scenarios` · `ui_runs` · `ai_sessions` · `coverage`)을 읽어요.

use qakit_core::py::Json;

fn num(v: Option<&Json>) -> Option<f64> {
    match v? {
        Json::Int(s) => s.parse().ok(),
        Json::Float(f) => Some(*f),
        _ => None,
    }
}

fn text(v: &Json, key: &str) -> String {
    v.get_str(key).unwrap_or("").to_string()
}

fn opt_text(v: &Json, key: &str) -> Option<String> {
    v.get_str(key).filter(|s| !s.is_empty()).map(String::from)
}

fn strs(v: Option<&Json>) -> Vec<String> {
    match v {
        Some(Json::List(items)) => items.iter().map(Json::py_str).collect(),
        _ => Vec::new(),
    }
}

/// ISO 시각 → `MM-DD HH:MM` (웹 `when`).
pub fn when(iso: &str) -> String {
    iso.replace('T', " ").chars().skip(5).take(11).collect()
}

/// 초 → `12.3s` (웹 `secs`).
pub fn secs(s: Option<f64>) -> String {
    s.map(|s| format!("{s:.1}s")).unwrap_or_default()
}

// ─────────────────────────────── 시나리오 (R15) ───────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct Last {
    pub result: String,
    pub at: String,
    pub dir: Option<String>,
    /// 걸린 초
    pub seconds: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScenarioRow {
    pub name: String,
    pub title: String,
    pub description: String,
    pub tags: Vec<String>,
    /// 최근 10번 (왼쪽이 오래된 것): `pass` · `fail` · `env`
    pub recent: Vec<String>,
    pub last: Option<Last>,
    /// core가 판정해요: 최근 10번에 통과와 실패가 섞임 (환경 실패는 빼고)
    pub flaky: bool,
}

/// 최근 결과 칸의 색.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone {
    Pass,
    Fail,
    Env,
}

impl ScenarioRow {
    pub fn from_json(v: &Json) -> Option<ScenarioRow> {
        let name = v.get_str("name")?.to_string();
        let last = v.get("last").filter(|l| l.is_dict()).map(|l| Last {
            result: text(l, "result"),
            at: text(l, "at"),
            dir: opt_text(l, "dir"),
            seconds: num(l.get("seconds")),
        });
        Some(ScenarioRow {
            title: text(v, "title"),
            description: text(v, "description"),
            tags: strs(v.get("tags")),
            recent: strs(v.get("recent")),
            last,
            flaky: v.get("flaky").is_some_and(Json::truthy),
            name,
        })
    }

    /// 이름 · 제목 · 설명에 검색어가 있나 (대소문자 없이).
    pub fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || format!("{} {} {}", self.name, self.title, self.description)
                .to_lowercase()
                .contains(&query.to_lowercase())
    }

    /// 묶음 이름: 이름의 첫 `-` 앞 (`alert-01` → `alert`).
    pub fn group(&self) -> &str {
        match self.name.split('-').next() {
            Some(g) if !g.is_empty() => g,
            _ => &self.name,
        }
    }

    /// 마지막 실행이 실행 환경 문제로 실패했나 (앱 판정 실패가 아니라 사람이 고칠 일 — 사이드바 '실패 N'도 빼고 세요).
    pub fn last_env(&self) -> bool {
        self.last.as_ref().is_some_and(|l| l.result == "Failed")
            && self.recent.last().map(String::as_str) == Some("env")
    }

    pub fn tones(&self) -> Vec<Tone> {
        self.recent
            .iter()
            .map(|r| match r.as_str() {
                "pass" => Tone::Pass,
                "env" => Tone::Env,
                _ => Tone::Fail,
            })
            .collect()
    }
}

pub fn parse_scenarios(list: &[Json]) -> Vec<ScenarioRow> {
    list.iter().filter_map(ScenarioRow::from_json).collect()
}

pub fn visible<'a>(rows: &'a [ScenarioRow], query: &str) -> Vec<&'a ScenarioRow> {
    rows.iter().filter(|r| r.matches(query)).collect()
}

/// 처음 나온 순서대로 묶어요.
pub fn groups<'a>(rows: &[&'a ScenarioRow]) -> Vec<(String, Vec<&'a ScenarioRow>)> {
    let mut out: Vec<(String, Vec<&'a ScenarioRow>)> = Vec::new();
    for &r in rows {
        match out.iter_mut().find(|(g, _)| g == r.group()) {
            Some((_, items)) => items.push(r),
            None => out.push((r.group().to_string(), vec![r])),
        }
    }
    out
}

/// 모든 태그 (겹치지 않게, 이름순).
pub fn all_tags(rows: &[ScenarioRow]) -> Vec<String> {
    let set: std::collections::BTreeSet<&String> = rows.iter().flat_map(|r| &r.tags).collect();
    set.into_iter().cloned().collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroupSummary {
    pub passed: usize,
    /// 앱 판정 실패 (실행 환경 문제는 `env`로 따로)
    pub failed: usize,
    pub env: usize,
    pub all_passed: bool,
}

pub fn group_summary(items: &[&ScenarioRow]) -> GroupSummary {
    let result = |r: &&ScenarioRow| r.last.as_ref().map(|l| l.result.clone());
    let passed = items
        .iter()
        .filter(|r| result(r).as_deref() == Some("Passed"))
        .count();
    let env = items.iter().filter(|r| r.last_env()).count();
    let failed = items
        .iter()
        .filter(|r| result(r).as_deref() == Some("Failed"))
        .count()
        - env;
    GroupSummary {
        passed,
        failed,
        env,
        all_passed: passed == items.len(),
    }
}

/// `qakit run` 종료 코드 설명 (웹 `CODE`).
pub fn exit_text(code: i64) -> String {
    match code {
        0 => "모두 통과".into(),
        1 => "앱 판정 실패가 있음".into(),
        2 => "실행 환경·설정 문제".into(),
        -2 | -15 | 130 => "멈춤".into(),
        c => format!("종료 코드 {c}"),
    }
}

/// 실패하면: 같은 원인 2번이면 멈춤(기본) · 끝까지 · 첫 실패에서 멈춤.
pub const STOPS: [(&str, &str); 3] = [
    ("", "같은 원인 2번이면 멈춤"),
    ("never", "끝까지"),
    ("first", "첫 실패에서 멈춤"),
];

// ─────────────────────────────── 실행 기록 (R17) ───────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunFilter {
    All,
    Failed,
    Passed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RunRow {
    pub dir: String,
    pub kind: String,
    pub name: String,
    pub device: Option<String>,
    pub start: String,
    pub result: String,
    pub seconds: Option<f64>,
    pub via: Option<String>,
    pub branch: Option<String>,
    pub commit: Option<String>,
    pub kit: Option<String>,
    pub screenshot: bool,
}

impl RunRow {
    pub fn from_json(v: &Json) -> Option<RunRow> {
        let app = v.get("app").filter(|a| a.is_dict());
        Some(RunRow {
            dir: v.get_str("dir")?.to_string(),
            kind: text(v, "kind"),
            name: text(v, "name"),
            device: opt_text(v, "device"),
            start: text(v, "start"),
            result: text(v, "result"),
            seconds: num(v.get("seconds")),
            via: opt_text(v, "via"),
            branch: app.and_then(|a| opt_text(a, "branch")),
            commit: app.and_then(|a| opt_text(a, "commit")),
            kit: opt_text(v, "kit"),
            screenshot: v.get("screenshot").is_some_and(Json::truthy),
        })
    }
}

/// 재현 결과: 필터 · 이름 검색, 시작 시각 최신순. (AI 세션은 `ai_log`가 따로 보여요.)
pub fn filter_runs<'a>(runs: &'a [RunRow], filter: RunFilter, query: &str) -> Vec<&'a RunRow> {
    let q = query.to_lowercase();
    let mut rows: Vec<&RunRow> = runs
        .iter()
        .filter(|r| match filter {
            RunFilter::All => true,
            RunFilter::Failed => r.result == "Failed",
            RunFilter::Passed => r.result == "Passed",
        })
        .filter(|r| q.is_empty() || r.name.to_lowercase().contains(&q))
        .collect();
    // 같은 시각이면 들어온 순서를 지켜요 (안정 정렬).
    rows.sort_by(|a, b| b.start.cmp(&a.start));
    rows
}

/// 필터 단추 글: `전체 N` · `실패 N` · `통과`.
pub fn filter_labels(runs: &[RunRow]) -> [(RunFilter, String); 3] {
    let failed = runs.iter().filter(|r| r.result == "Failed").count();
    [
        (RunFilter::All, format!("전체 {}", runs.len())),
        (RunFilter::Failed, format!("실패 {failed}")),
        (RunFilter::Passed, "통과".into()),
    ]
}

/// 단계 시간 한 줄 (`ui_timings`).
#[derive(Clone, Debug, PartialEq)]
pub struct Timing {
    pub depth: usize,
    pub seconds: f64,
    pub name: String,
    pub interrupts: f64,
}

pub fn parse_timings(v: Option<&Json>) -> Vec<Timing> {
    match v {
        Some(Json::List(items)) => items
            .iter()
            .map(|t| Timing {
                depth: num(t.get("depth")).unwrap_or(0.0) as usize,
                seconds: num(t.get("seconds")).unwrap_or(0.0),
                name: text(t, "name"),
                interrupts: num(t.get("interrupts")).unwrap_or(0.0),
            })
            .collect(),
        _ => Vec::new(),
    }
}

// ─────────────────────────────── 편집기 (R16) ───────────────────────────────

pub fn new_scenario_text(name: &str) -> String {
    format!("name: {name}\n# 무엇을 확인하는지 1~2줄\ntags: [{TAG_CODE}]\nsteps:\n  - use: home\n")
}

// ─────────────────────────────── 만든 방법 ───────────────────────────────

/// 손으로 기록해 저장한 시나리오에 저절로 붙는 태그.
pub const TAG_HAND: &str = "손";
/// AI로 기록해 저장한 시나리오에 저절로 붙는 태그.
pub const TAG_AI: &str = "ai";
/// 편집기에서 새로 만든 시나리오에 붙는 태그.
pub const TAG_CODE: &str = "코드";

/// 만든 방법 태그와 화면에 보일 이름. 보통 태그라서 지워도 되고, `qakit run --tag ai`처럼 CLI에서도 써요.
pub const MADE: [(&str, &str); 3] = [(TAG_HAND, "손으로"), (TAG_AI, "AI로"), (TAG_CODE, "코드로")];

/// 시나리오를 만든 방법 (태그에서 첫 번째로 맞는 것).
pub fn made_by(tags: &[String]) -> Option<&'static str> {
    MADE.iter()
        .map(|(t, _)| *t)
        .find(|t| tags.iter().any(|x| x == t))
}

/// 시나리오 목록의 만든 방법 필터.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MadeFilter {
    All,
    By(&'static str),
    /// 만든 방법 태그가 없음 (이 기능 전에 만든 것 · 터미널에서 만든 것)
    Unknown,
}

pub fn made_matches(row: &ScenarioRow, filter: MadeFilter) -> bool {
    match filter {
        MadeFilter::All => true,
        MadeFilter::By(t) => row.tags.iter().any(|x| x == t),
        MadeFilter::Unknown => made_by(&row.tags).is_none(),
    }
}

/// 필터 단추 글 (개수 포함). 만든 방법이 붙은 것이 하나도 없으면 비워요(단추를 숨김).
pub fn made_labels(rows: &[ScenarioRow]) -> Vec<(MadeFilter, String)> {
    let n = |f| rows.iter().filter(|r| made_matches(r, f)).count();
    if MADE.iter().all(|(t, _)| n(MadeFilter::By(t)) == 0) {
        return Vec::new();
    }
    let mut out = vec![(MadeFilter::All, format!("전체 {}", rows.len()))];
    for (t, label) in MADE {
        out.push((
            MadeFilter::By(t),
            format!("{label} {}", n(MadeFilter::By(t))),
        ));
    }
    let unknown = n(MadeFilter::Unknown);
    if unknown > 0 {
        out.push((MadeFilter::Unknown, format!("표시 없음 {unknown}")));
    }
    out
}

pub const NEW_STEP_TEXT: &str =
    "# 이 공통 단계가 하는 일 1~2줄\nsteps:\n  - wait: { for: , timeout: 10 }\n";

/// `tags: [a, b]` 줄의 태그 (웹 `readTags`, `/^tags:\s*\[(.*)\]/m`).
pub fn read_tags(text: &str) -> Vec<String> {
    for (start, line) in line_starts(text) {
        if !line.starts_with("tags:") {
            continue;
        }
        // `\s*`는 줄바꿈도 건너뛰고, `(.*)\]`는 그 줄의 마지막 `]`까지예요.
        let rest = text[start + "tags:".len()..].trim_start();
        let Some(body) = rest.strip_prefix('[') else {
            continue;
        };
        let first_line = body.split('\n').next().unwrap_or("");
        if let Some(end) = first_line.rfind(']') {
            return first_line[..end]
                .split(',')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(String::from)
                .collect();
        }
    }
    Vec::new()
}

/// 줄마다 (시작 위치, 줄 내용).
fn line_starts(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = 0;
    for line in text.split('\n') {
        out.push((start, line));
        start += line.len() + 1;
    }
    out
}

/// 편집기에서 ID를 눌러 넣을 글. 커서가 `steps:` 아래 빈 줄에 있으면 ID만 넣으면 YAML이 깨지니
/// 바로 위 단계와 같은 들여쓰기로 `- tap: ID`를 넣어요. 그 밖(값 자리 · 글 가운데)은 ID 그대로예요.
/// `line` · `col`은 0부터, `col`은 이미 그 줄에 있는 공백 수예요.
pub fn id_insert_text(text: &str, line: usize, col: usize, id: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let Some(cur) = lines.get(line) else {
        return id.to_string();
    };
    if !cur.trim().is_empty() {
        return id.to_string();
    }
    let above = &lines[..line];
    let Some(steps_at) = above.iter().rposition(|l| l.trim_end() == "steps:") else {
        return id.to_string();
    };
    let indent = above[steps_at + 1..]
        .iter()
        .rev()
        .find(|l| l.trim_start().starts_with("- "))
        .map(|l| l.len() - l.trim_start().len())
        .unwrap_or(2);
    format!("{}- tap: {id}", " ".repeat(indent.saturating_sub(col)))
}

/// 태그 줄을 바꾸거나 `steps:` 앞에 넣어요 (웹 `setTags`). 비우면 줄을 지우고 빈 줄을 줄여요.
pub fn set_tags(text: &str, tags: &[String]) -> String {
    let line = format!("tags: [{}]", tags.join(", "));
    let lines = line_starts(text);
    if let Some((start, old)) = lines.iter().find(|(_, l)| l.starts_with("tags:")) {
        let new = if tags.is_empty() { "" } else { line.as_str() };
        let out = format!("{}{new}{}", &text[..*start], &text[start + old.len()..]);
        // 웹처럼 글 전체의 빈 줄 여러 개를 하나로 줄여요.
        let mut squeezed = String::with_capacity(out.len());
        for c in out.chars() {
            if !(c == '\n' && squeezed.ends_with('\n')) {
                squeezed.push(c);
            }
        }
        return squeezed;
    }
    if tags.is_empty() {
        return text.to_string();
    }
    match lines.iter().find(|(_, l)| l.starts_with("steps:")) {
        Some((start, _)) => format!("{}{line}\n{}", &text[..*start], &text[*start..]),
        None => text.to_string(),
    }
}

// ─────────────────────────────── 커버리지 (R17) ───────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct IdUse {
    pub id: String,
    pub scenarios: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub screen: String,
    pub total: i64,
    pub used: i64,
    pub ids: Vec<IdUse>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Coverage {
    pub total: i64,
    pub used: i64,
    pub scenarios: i64,
    pub screens: Vec<Screen>,
    pub extra: Vec<IdUse>,
}

impl Coverage {
    pub fn from_json(v: &Json) -> Coverage {
        let ids = |v: Option<&Json>| -> Vec<IdUse> {
            v.and_then(Json::as_list)
                .map(|items| {
                    items
                        .iter()
                        .map(|x| IdUse {
                            id: text(x, "id"),
                            scenarios: strs(x.get("scenarios")),
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let n = |v: &Json, k: &str| num(v.get(k)).unwrap_or(0.0) as i64;
        Coverage {
            total: n(v, "total"),
            used: n(v, "used"),
            scenarios: n(v, "scenarios"),
            screens: v
                .get("screens")
                .and_then(Json::as_list)
                .map(|items| {
                    items
                        .iter()
                        .map(|s| Screen {
                            screen: text(s, "screen"),
                            total: n(s, "total"),
                            used: n(s, "used"),
                            ids: ids(s.get("ids")),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            extra: ids(v.get("extra")),
        }
    }

    /// 시나리오가 하나라도 닿은 화면 수.
    pub fn touched(&self) -> usize {
        self.screens.iter().filter(|s| s.used > 0).count()
    }
}

pub fn pct(used: i64, total: i64) -> i64 {
    if total == 0 {
        0
    } else {
        (used as f64 / total as f64 * 100.0).round() as i64
    }
}

pub fn filter_screens<'a>(cov: &'a Coverage, only_gaps: bool, query: &str) -> Vec<&'a Screen> {
    let q = query.to_lowercase();
    cov.screens
        .iter()
        .filter(|s| !only_gaps || s.used < s.total)
        .filter(|s| {
            q.is_empty() || {
                let ids: Vec<&str> = s.ids.iter().map(|x| x.id.as_str()).collect();
                format!("{} {}", s.screen, ids.join(" "))
                    .to_lowercase()
                    .contains(&q)
            }
        })
        .collect()
}

/// AI 화면으로 넘길 모드 · 글 (보내기는 사람이 해요).
#[derive(Clone, Debug, PartialEq)]
pub struct Handoff {
    /// `scenario`(시나리오로) · `task`(맡기기)
    pub mode: &'static str,
    pub text: String,
    /// 맡기기에서 확인한 경로를 시나리오로 남기기
    pub save: bool,
}

/// 빈 요소(시나리오가 없는 ID) 8개까지로 AI에게 줄 글을 만들어요.
pub fn handoff(screen: &Screen, scenario: bool) -> Handoff {
    let gaps: Vec<&str> = screen
        .ids
        .iter()
        .filter(|x| x.scenarios.is_empty())
        .map(|x| x.id.as_str())
        .collect();
    let list = format!(
        "{}{}",
        gaps.iter().take(8).copied().collect::<Vec<_>>().join(", "),
        if gaps.len() > 8 { " 등" } else { "" }
    );
    if scenario {
        Handoff {
            mode: "scenario",
            text: format!(
                "{} 화면까지 가서 아직 시나리오가 없는 요소({list})가 보이고 눌리는지 확인하는 시나리오",
                screen.screen
            ),
            save: false,
        }
    } else {
        Handoff {
            mode: "task",
            text: format!(
                "{} 화면 QA — 아직 시나리오가 없는 요소: {list}. 각 요소를 눌러 보고 화면이 정상으로 열리고 돌아오는지 확인하고, 확인한 경로는 시나리오로 남겨 줘.",
                screen.screen
            ),
            save: true,
        }
    }
}

/// 실행 출력 한 줄의 종류 (`classify_log`) — 줄마다 아이콘 · 색을 달리 그려요.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogKind {
    /// ✅ … (끝 줄이면 결과 폴더가 `path`에)
    Ok,
    /// ⚠️ …
    Warn,
    /// ❌ …
    Fail,
    /// `[qakit-note]` 같은 실행기 메모 — 흐리게
    Note,
    /// 들여 쓴 이어지는 줄 (힌트 · 실패 내용)
    Detail,
    /// 그 밖의 줄 (시나리오 실행: … · 상주 실행기로 실행 …)
    Plain,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogLine {
    pub kind: LogKind,
    pub text: String,
    pub path: Option<String>,
}

/// `qakit run` 출력 한 줄 → 종류 · 보일 글 · 결과 폴더. 빈 줄은 `None`(줄 사이 여백으로 충분해요).
pub fn classify_log(line: &str) -> Option<LogLine> {
    let t = line.trim();
    if t.is_empty() {
        return None;
    }
    let strip = |p: &str| t[p.len()..].trim_start().to_string();
    let (kind, mut text) = if t.starts_with("✅") {
        (LogKind::Ok, strip("✅"))
    } else if t.starts_with("⚠️") {
        (LogKind::Warn, strip("⚠️"))
    } else if t.starts_with("⚠") {
        (LogKind::Warn, strip("⚠"))
    } else if t.starts_with("❌") {
        (LogKind::Fail, strip("❌"))
    } else if t.starts_with("[qakit-") {
        let rest = t.find(']').map_or(t, |i| &t[i + 1..]);
        (LogKind::Note, rest.trim().to_string())
    } else if line.starts_with(' ') || line.starts_with('\t') || t.starts_with('→') {
        (LogKind::Detail, t.to_string())
    } else {
        (LogKind::Plain, t.to_string())
    };
    let mut path = None;
    for sep in [" — 결과: ", " - 결과: "] {
        if let Some(i) = text.find(sep) {
            path = Some(text[i + sep.len()..].trim().to_string());
            text.truncate(i);
            break;
        }
    }
    Some(LogLine { kind, text, path })
}

#[cfg(test)]
mod tests {

    #[test]
    fn id_insert_on_blank_step_line_becomes_a_tap_step() {
        let t = "name: x\nsteps:\n  - wait: A.b\n\nnotes: y";
        assert_eq!(id_insert_text(t, 3, 0, "A.c"), "  - tap: A.c");
        // 이미 공백 두 칸 뒤에 커서가 있으면 그만큼 덜 넣어요.
        assert_eq!(
            id_insert_text("steps:\n  - wait: A\n  ", 2, 2, "B"),
            "- tap: B"
        );
        // 값 자리(글이 있는 줄) · steps 위 빈 줄은 ID 그대로
        assert_eq!(id_insert_text("steps:\n  - tap: ", 1, 9, "B"), "B");
        assert_eq!(id_insert_text("name: x\n\nsteps:\n", 1, 0, "B"), "B");
    }

    fn row(name: &str, tags: &[&str]) -> ScenarioRow {
        ScenarioRow::from_json(&Json::from_pairs([
            ("name", Json::str(name)),
            (
                "tags",
                Json::List(tags.iter().map(|t| Json::str(*t)).collect()),
            ),
        ]))
        .unwrap()
    }

    #[test]
    fn screens_made_by_tags() {
        let rows = vec![
            row("a", &["smoke", "손"]),
            row("b", &["ai"]),
            row("c", &["코드", "home"]),
            row("d", &["smoke"]),
        ];
        assert_eq!(made_by(&rows[0].tags), Some(TAG_HAND));
        assert_eq!(made_by(&rows[3].tags), None);
        assert!(made_matches(&rows[1], MadeFilter::By(TAG_AI)));
        assert!(!made_matches(&rows[1], MadeFilter::By(TAG_HAND)));
        assert!(made_matches(&rows[3], MadeFilter::Unknown));
        let labels: Vec<String> = made_labels(&rows).into_iter().map(|(_, l)| l).collect();
        assert_eq!(
            labels,
            ["전체 4", "손으로 1", "AI로 1", "코드로 1", "표시 없음 1"]
        );
        assert!(made_labels(&rows[3..]).is_empty());
        assert!(new_scenario_text("x").contains("tags: [코드]"));
    }

    use super::*;

    fn j(s: &str) -> Json {
        Json::loads(s).unwrap()
    }

    fn scenarios() -> Vec<ScenarioRow> {
        parse_scenarios(
            j(r#"[
            {"name":"alert-01","title":"알림 켜기","description":"설정에서 알림","tags":["smoke"],
             "recent":["pass","fail","env","pass"],"last":{"result":"Passed","at":"2026-12-17T10:20:30","dir":"2026-12-17/alert-01"},"flaky":true},
            {"name":"alert-02","title":"","description":"","tags":["smoke","alert"],"recent":["fail"],
             "last":{"result":"Failed","at":"2026-12-17T11:00:00"},"flaky":false},
            {"name":"login","title":"로그인","description":"Login Flow","tags":[],"recent":[],"last":null,"flaky":false}
        ]"#,
            )
            .as_list()
            .unwrap(),
        )
    }

    #[test]
    fn scenario_filter_groups_and_tags() {
        let rows = scenarios();
        assert_eq!(rows[1].title, "");
        assert_eq!(
            rows[0].last.as_ref().unwrap().dir.as_deref(),
            Some("2026-12-17/alert-01")
        );
        assert_eq!(rows[1].last.as_ref().unwrap().dir, None);
        // 이름 · 제목 · 설명, 대소문자 없이
        let names = |q: &str| {
            visible(&rows, q)
                .iter()
                .map(|r| r.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(""), ["alert-01", "alert-02", "login"]);
        assert_eq!(names("ALERT"), ["alert-01", "alert-02"]);
        assert_eq!(names("login flow"), ["login"]);
        assert_eq!(names("알림"), ["alert-01"]);
        assert!(names("없는것").is_empty());
        let all = visible(&rows, "");
        let g = groups(&all);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].0, "alert");
        assert_eq!(g[0].1.len(), 2);
        assert_eq!(g[1].0, "login");
        assert_eq!(all_tags(&rows), ["alert", "smoke"]);
    }

    #[test]
    fn scenario_flaky_badge_and_recent_tones() {
        let rows = scenarios();
        // 불안정 판정은 core가 하고 화면은 그 값으로 배지를 달아요
        assert!(rows[0].flaky);
        assert!(!rows[1].flaky);
        assert_eq!(
            rows[0].tones(),
            [Tone::Pass, Tone::Fail, Tone::Env, Tone::Pass]
        );
        let all = visible(&rows, "");
        let g = groups(&all);
        assert_eq!(
            group_summary(&g[0].1),
            GroupSummary {
                passed: 1,
                failed: 1,
                env: 0,
                all_passed: false
            }
        );
        // 기록이 없으면 '모두 통과'가 아니에요
        assert_eq!(
            group_summary(&g[1].1),
            GroupSummary {
                passed: 0,
                failed: 0,
                env: 0,
                all_passed: false
            }
        );
        let one = [&rows[0]];
        assert!(group_summary(&one).all_passed);
        // 마지막이 실행 환경 문제면 실패가 아니라 따로 (사이드바 '실패 N'과 같은 셈)
        let mut env_last = rows[0].clone();
        env_last.recent.push("env".into());
        env_last.last.as_mut().unwrap().result = "Failed".into();
        assert!(env_last.last_env());
        assert!(!rows[0].last_env());
        let s = group_summary(&[&env_last, &rows[1]]);
        assert_eq!((s.failed, s.env, s.all_passed), (1, 1, false));
        assert_eq!(exit_text(0), "모두 통과");
        let l = |s: &str| classify_log(s).unwrap();
        assert_eq!(l("⚠️  앱 재사용은 start:가 있어야").kind, LogKind::Warn);
        assert_eq!(
            l("⚠️  앱 재사용은 start:가 있어야").text,
            "앱 재사용은 start:가 있어야"
        );
        let n = l("  [qakit-note] 앱 다시 실행 (start: 조건이 없음)");
        assert_eq!(
            (n.kind, n.text.as_str()),
            (LogKind::Note, "앱 다시 실행 (start: 조건이 없음)")
        );
        let done =
            l("✅ 통과 (5.7초, 상주 실행기) — 결과: /tmp/QA/results/2026-12-18/00-56-36_run_a");
        assert_eq!(done.kind, LogKind::Ok);
        assert_eq!(done.text, "통과 (5.7초, 상주 실행기)");
        assert_eq!(
            done.path.as_deref(),
            Some("/tmp/QA/results/2026-12-18/00-56-36_run_a")
        );
        assert_eq!(l("❌ 실패: tap 로그인").kind, LogKind::Fail);
        assert_eq!(l("   → qakit init --worktree").kind, LogKind::Detail);
        assert_eq!(l("시나리오 실행: 홈 (home.qa.yml)").kind, LogKind::Plain);
        assert!(classify_log("   ").is_none());
        assert_eq!(exit_text(130), "멈춤");
        assert_eq!(exit_text(7), "종료 코드 7");
    }

    #[test]
    fn run_filter_and_search() {
        let runs: Vec<RunRow> = j(r#"[
            {"dir":"d1","kind":"run","name":"login","device":null,"start":"2026-12-17T09:00:00","result":"Passed","seconds":3.25,"via":"상주","app":{"branch":"main","commit":"abc"},"kit":"0.68.0","screenshot":false},
            {"dir":"d2","kind":"run","name":"alert-01","device":"iPhone","start":"2026-12-17T11:00:00","result":"Failed","seconds":null,"via":null,"app":null,"kit":null,"screenshot":true},
            {"dir":"d3","kind":"run","name":"login-02","device":null,"start":"2026-12-17T10:00:00","result":"Passed","seconds":1,"via":null,"app":null,"kit":null,"screenshot":false}
        ]"#)
        .as_list()
        .unwrap()
        .iter()
        .filter_map(RunRow::from_json)
        .collect();
        assert_eq!(runs[0].branch.as_deref(), Some("main"));
        assert_eq!(runs[1].seconds, None);
        let dirs = |f, q: &str| {
            filter_runs(&runs, f, q)
                .into_iter()
                .map(|r| r.dir.clone())
                .collect::<Vec<_>>()
        };
        // 시작 시각 최신순
        assert_eq!(dirs(RunFilter::All, ""), ["d2", "d3", "d1"]);
        assert_eq!(dirs(RunFilter::Failed, ""), ["d2"]);
        assert_eq!(dirs(RunFilter::Passed, ""), ["d3", "d1"]);
        // 이름 검색 (대소문자 무시)
        assert_eq!(dirs(RunFilter::All, "LOGIN"), ["d3", "d1"]);
        let labels = filter_labels(&runs);
        assert_eq!(labels[0].1, "전체 3");
        assert_eq!(labels[1].1, "실패 1");
        assert_eq!(labels[2].1, "통과");
        assert_eq!(when("2026-12-17T09:05:30"), "12-17 09:05");
        assert_eq!(when(""), "");
        assert_eq!(secs(Some(3.25)), "3.2s");
        assert_eq!(secs(None), "");
    }

    #[test]
    fn editor_tags_like_web() {
        let t = "name: a\ntags: [smoke, alert]\nsteps:\n  - use: home\n";
        assert_eq!(read_tags(t), ["smoke", "alert"]);
        assert_eq!(read_tags("steps: []\n"), Vec::<String>::new());
        let added = set_tags(t, &["smoke".into(), "alert".into(), "new".into()]);
        assert_eq!(
            added,
            "name: a\ntags: [smoke, alert, new]\nsteps:\n  - use: home\n"
        );
        // 줄이 없으면 steps: 앞에 넣어요
        let none = "name: a\nsteps:\n  - use: home\n";
        assert_eq!(
            set_tags(none, &["x".into()]),
            "name: a\ntags: [x]\nsteps:\n  - use: home\n"
        );
        assert_eq!(set_tags(none, &[]), none);
        // 다 지우면 줄을 지우고 빈 줄을 줄여요
        assert_eq!(set_tags(t, &[]), "name: a\nsteps:\n  - use: home\n");
        assert_eq!(
            read_tags(&new_scenario_text("b")),
            vec![TAG_CODE.to_string()]
        );
    }

    #[test]
    fn coverage_filter_and_ai_handoff() {
        let cov = Coverage::from_json(&j(r#"{"total":5,"used":2,"scenarios":3,
            "screens":[
              {"screen":"HomeView","total":3,"used":1,"ids":[{"id":"HomeView.search","scenarios":["login"]},{"id":"HomeView.sort","scenarios":[]},{"id":"HomeView.add","scenarios":[]}]},
              {"screen":"SettingsView","total":2,"used":2,"ids":[{"id":"SettingsView.alert","scenarios":["alert-01"]},{"id":"SettingsView.back","scenarios":["alert-01","login"]}]}
            ],
            "extra":[{"id":"custom.id","scenarios":["login"]}]}"#));
        assert_eq!(pct(cov.used, cov.total), 40);
        assert_eq!(pct(0, 0), 0);
        assert_eq!(cov.touched(), 2);
        let names = |gaps, q: &str| {
            filter_screens(&cov, gaps, q)
                .iter()
                .map(|s| s.screen.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(true, ""), ["HomeView"]);
        assert_eq!(names(false, ""), ["HomeView", "SettingsView"]);
        assert_eq!(names(false, "settingsview.BACK"), ["SettingsView"]);
        let s = handoff(&cov.screens[0], true);
        assert_eq!(s.mode, "scenario");
        assert!(!s.save);
        assert_eq!(
            s.text,
            "HomeView 화면까지 가서 아직 시나리오가 없는 요소(HomeView.sort, HomeView.add)가 보이고 눌리는지 확인하는 시나리오"
        );
        let q = handoff(&cov.screens[0], false);
        assert_eq!(q.mode, "task");
        assert!(q.save);
        assert!(q.text.starts_with(
            "HomeView 화면 QA — 아직 시나리오가 없는 요소: HomeView.sort, HomeView.add."
        ));
    }
}

/// 두 글의 줄 차이 (가장 긴 공통 줄 기준): `(' ' | '-' | '+', 줄)`. AI가 고친 초안을 원본과 견줄 때 써요.
pub fn line_diff(old: &str, new: &str) -> Vec<(char, String)> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    // lcs[i][j] = a[i..] · b[j..]의 공통 줄 수
    let mut lcs = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out.push((' ', a[i].to_string()));
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || lcs[i + 1][j] >= lcs[i][j + 1]) {
            // 지운 줄을 먼저 (전 → 후 순서로 읽혀요)
            out.push(('-', a[i].to_string()));
            i += 1;
        } else {
            out.push(('+', b[j].to_string()));
            j += 1;
        }
    }
    out
}

#[cfg(test)]
mod diff_tests {
    use super::line_diff;

    #[test]
    fn line_diff_marks_changed_lines() {
        let old = "name: a\nsteps:\n  - tap: Old.button\n  - expect: X\n";
        let new = "name: a\nsteps:\n  - tap: New.button\n  - expect: X\n  - wait: Y\n";
        let d = line_diff(old, new);
        let marks: String = d.iter().map(|(m, _)| *m).collect();
        assert_eq!(marks, "  -+ +");
        assert_eq!(d[2].1, "  - tap: Old.button");
        assert_eq!(d[3].1, "  - tap: New.button");
        assert!(line_diff("", "").is_empty());
    }
}
