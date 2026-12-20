//! qakit 시나리오 언어(`.qa.yml`) 처리 (`Tools/scenario/scenario_tools.py`, D-4).
//!
//! - [`parse_yaml`]: 시나리오에 필요한 YAML 부분 집합 파서(블록 맵 · 리스트, `{}` `[]` 인라인, 따옴표, 주석)
//! - [`load_scenario`]: 파일 읽기 + `use:` 공통 단계(`steps/*.qa.yml`) 펼치기 → 실행기(Swift)가 읽을 JSON 구조
//! - [`collect_ids`] · [`check_ids`]: 시나리오에 적힌 ID가 앱에 있는지 실행 전에 확인
//! - [`check_steps`]: 단계 이름 · 값 모양 · 조건이 실행기(iOS · 안드로이드)가 아는 것인지 실행 전에 확인
//!
//! 파이썬이 `IndexError`로 끝나던 입력(`{`나 `[`로 끝나는 인라인 값)은 같은 자리의 형식 오류 문구를 내요.

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

use super::pathlib;
use crate::base;
use crate::difflib;
use crate::py::{self, Json};

/// 시나리오 형식 오류 (`YamlError`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct YamlError(pub String);

impl fmt::Display for YamlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

type Result<T> = std::result::Result<T, YamlError>;

fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(YamlError(msg.into()))
}

// ─────────────────────────── YAML 부분 집합 파서 ───────────────────────────

fn strip_comment(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut quote: Option<char> = None;
    for (i, &c) in chars.iter().enumerate() {
        if let Some(q) = quote {
            out.push(c);
            if c == q && !(q == '"' && i > 0 && chars[i - 1] == '\\') {
                quote = None;
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
            out.push(c);
        } else if c == '#' && (i == 0 || chars[i - 1] == ' ' || chars[i - 1] == '\t') {
            break;
        } else {
            out.push(c);
        }
    }
    py::rstrip(&out).to_string()
}

fn int_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^-?[0-9]+$").unwrap())
}

fn float_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^-?[0-9]+\.[0-9]+$").unwrap())
}

/// `int("-007")` → `-7`.
fn normalize_int(t: &str) -> String {
    let (neg, digits) = match t.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, t),
    };
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        "0".into()
    } else if neg {
        format!("-{digits}")
    } else {
        digits.into()
    }
}

fn scalar(text: &str) -> Result<Json> {
    let t = py::strip(text);
    if t.is_empty() {
        return Ok(Json::str(""));
    }
    if t.starts_with('"') || t.starts_with('\'') {
        return parse_flow(t);
    }
    Ok(match t {
        "true" | "yes" => Json::Bool(true),
        "false" | "no" => Json::Bool(false),
        "null" | "~" => Json::Null,
        _ if int_re().is_match(t) => Json::Int(normalize_int(t)),
        _ if float_re().is_match(t) => Json::Float(t.parse().unwrap()),
        _ => Json::str(t),
    })
}

/// `{a: b, c: [x, y]}` · `[a, b]` · `"따옴표"` 인라인 값.
pub fn parse_flow(text: &str) -> Result<Json> {
    let s: Vec<char> = py::strip(text).chars().collect();
    let mut p = Flow {
        s: &s,
        pos: 0,
        text,
    };
    let result = p.value("")?;
    p.skip();
    if p.pos != s.len() {
        let rest: String = s[p.pos..].iter().collect();
        return err(format!(
            "해석하지 못한 부분: {} (원문: {text})",
            py::repr_str(&rest)
        ));
    }
    Ok(result)
}

struct Flow<'a> {
    s: &'a [char],
    pos: usize,
    text: &'a str,
}

impl Flow<'_> {
    fn at(&self) -> Option<char> {
        self.s.get(self.pos).copied()
    }

    fn skip(&mut self) {
        while matches!(self.at(), Some(' ') | Some('\t')) {
            self.pos += 1;
        }
    }

    fn quoted(&mut self) -> Result<String> {
        let q = self.s[self.pos];
        self.pos += 1;
        let mut buf = String::new();
        while self.pos < self.s.len() {
            let c = self.s[self.pos];
            if q == '"' && c == '\\' && self.pos + 1 < self.s.len() {
                let next = self.s[self.pos + 1];
                match next {
                    'n' => buf.push('\n'),
                    't' => buf.push('\t'),
                    '"' => buf.push('"'),
                    '\\' => buf.push('\\'),
                    other => {
                        buf.push('\\');
                        buf.push(other);
                    }
                }
                self.pos += 2;
                continue;
            }
            if q == '\'' && c == '\'' && self.s.get(self.pos + 1) == Some(&'\'') {
                buf.push('\'');
                self.pos += 2;
                continue;
            }
            if c == q {
                self.pos += 1;
                return Ok(buf);
            }
            buf.push(c);
            self.pos += 1;
        }
        err(format!("따옴표가 닫히지 않음: {}", self.text))
    }

    fn plain(&mut self, stops: &str) -> Result<Json> {
        let start = self.pos;
        while self.pos < self.s.len() {
            let c = self.s[self.pos];
            if stops.contains(c) {
                break;
            }
            if c == ':'
                && stops.contains(':')
                && (self.pos + 1 == self.s.len() || " ,}]".contains(self.s[self.pos + 1]))
            {
                break;
            }
            self.pos += 1;
        }
        let piece: String = self.s[start..self.pos].iter().collect();
        scalar(&piece)
    }

    fn value(&mut self, stops: &str) -> Result<Json> {
        self.skip();
        let Some(c) = self.at() else {
            return Ok(Json::str(""));
        };
        if c == '{' {
            self.pos += 1;
            let mut obj = Json::dict();
            loop {
                self.skip();
                match self.at() {
                    Some('}') => {
                        self.pos += 1;
                        return Ok(obj);
                    }
                    None => return err(format!("{{}} 형식 오류: {}", self.text)),
                    _ => {}
                }
                let key = if matches!(self.at(), Some('"') | Some('\'')) {
                    self.quoted()?
                } else {
                    self.plain(":,}")?.py_str()
                };
                self.skip();
                if self.at() == Some(':') {
                    self.pos += 1;
                    let v = self.value(",}")?;
                    obj.set(key, v);
                } else {
                    obj.set(key, Json::Null);
                }
                self.skip();
                match self.at() {
                    Some(',') => self.pos += 1,
                    Some('}') => continue,
                    _ => return err(format!("{{}} 형식 오류: {}", self.text)),
                }
            }
        }
        if c == '[' {
            self.pos += 1;
            let mut arr = Vec::new();
            loop {
                self.skip();
                match self.at() {
                    Some(']') => {
                        self.pos += 1;
                        return Ok(Json::List(arr));
                    }
                    None => return err(format!("[] 형식 오류: {}", self.text)),
                    _ => {}
                }
                // [ key: value ] → 한 쌍짜리 맵 (YAML 규칙)
                let start = self.pos;
                if !"{[\"'".contains(self.s[self.pos]) {
                    let key = self.plain(":,]")?;
                    if self.at() == Some(':') {
                        self.pos += 1;
                        let v = self.value(",]")?;
                        arr.push(Json::from_pairs([(key.py_str(), v)]));
                        self.skip();
                        if self.at() == Some(',') {
                            self.pos += 1;
                        }
                        continue;
                    }
                    self.pos = start;
                }
                let v = self.value(",]")?;
                arr.push(v);
                self.skip();
                match self.at() {
                    Some(',') => self.pos += 1,
                    Some(']') => continue,
                    _ => return err(format!("[] 형식 오류: {}", self.text)),
                }
            }
        }
        if c == '"' || c == '\'' {
            return Ok(Json::Str(self.quoted()?));
        }
        self.plain(stops)
    }
}

fn key_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        py::re_static(
            r#"^(?:"([^"]+)"|'([^']+)'|([^\s:{}\[\],#][^:]*?))\s*:(?:\s+(.*)|$)"#,
            "",
        )
    })
}

#[derive(Clone)]
struct Line {
    indent: usize,
    text: String,
    no: usize,
}

fn is_item(text: &str) -> bool {
    text.starts_with("- ") || text == "-"
}

fn starts_with_flow(text: &str) -> bool {
    text.starts_with(['{', '[', '"', '\''])
}

/// 시나리오 YAML → 값.
pub fn parse_yaml(text: &str) -> Result<Json> {
    let mut lines = Vec::new();
    for (n, raw) in py::splitlines(text).into_iter().enumerate() {
        let no = n + 1;
        let lead_len = raw.chars().count() - py::lstrip(raw).chars().count();
        if raw.chars().take(lead_len).any(|c| c == '\t') {
            return err(format!("{no}번째 줄: 들여쓰기에 탭을 쓰지 마세요"));
        }
        let line = strip_comment(raw);
        if !py::strip(&line).is_empty() {
            let indent = line.chars().count() - line.trim_start_matches(' ').chars().count();
            lines.push(Line {
                indent,
                text: py::strip(&line).to_string(),
                no,
            });
        }
    }
    if lines.is_empty() {
        return Ok(Json::dict());
    }
    if lines.len() == 1 && lines[0].text.starts_with('{') {
        // 한 줄짜리 { ... } (qakit do '{ tap: X, expect: … }')
        return parse_flow(&lines[0].text.clone());
    }
    let first_indent = lines[0].indent;
    let (value, i) = block(&mut lines, 0, first_indent)?;
    if i != lines.len() {
        return err(format!("{}번째 줄: 들여쓰기가 맞지 않음", lines[i].no));
    }
    Ok(value)
}

fn block(lines: &mut [Line], i: usize, indent: usize) -> Result<(Json, usize)> {
    if is_item(&lines[i].text) {
        seq(lines, i, indent)
    } else {
        map(lines, i, indent)
    }
}

fn seq(lines: &mut [Line], mut i: usize, indent: usize) -> Result<(Json, usize)> {
    let mut out = Vec::new();
    while i < lines.len() && lines[i].indent == indent && is_item(&lines[i].text) {
        let after_dash: String = lines[i].text.chars().skip(1).collect();
        let content = py::strip(&after_dash).to_string();
        if content.is_empty() {
            i += 1;
            let v = if i < lines.len() && lines[i].indent > indent {
                let sub = lines[i].indent;
                let (v, next) = block(lines, i, sub)?;
                i = next;
                v
            } else {
                Json::Null
            };
            out.push(v);
        } else if key_re().is_match(&content) && !starts_with_flow(&content) {
            // "- key: value" → 이 위치에서 시작하는 맵
            let sub_indent = indent + (lines[i].text.chars().count() - content.chars().count());
            lines[i] = Line {
                indent: sub_indent,
                text: content,
                no: lines[i].no,
            };
            let (v, next) = map(lines, i, sub_indent)?;
            i = next;
            out.push(v);
        } else {
            out.push(if starts_with_flow(&content) {
                parse_flow(&content)?
            } else {
                scalar(&content)?
            });
            i += 1;
        }
    }
    Ok((Json::List(out), i))
}

fn map(lines: &mut [Line], mut i: usize, indent: usize) -> Result<(Json, usize)> {
    let mut out = Json::dict();
    while i < lines.len() && lines[i].indent == indent && !lines[i].text.starts_with("- ") {
        let Some(m) = key_re().captures(&lines[i].text) else {
            return err(format!(
                "{}번째 줄을 읽을 수 없음: {}",
                lines[i].no, lines[i].text
            ));
        };
        let key = py::strip(
            m.get(1)
                .or_else(|| m.get(2))
                .or_else(|| m.get(3))
                .map(|g| g.as_str())
                .unwrap_or(""),
        )
        .to_string();
        let rest = py::strip(m.get(4).map(|g| g.as_str()).unwrap_or("")).to_string();
        i += 1;
        let v = if rest.is_empty() {
            if i < lines.len()
                && (lines[i].indent > indent
                    || (lines[i].indent == indent && lines[i].text.starts_with("- ")))
            {
                let sub = lines[i].indent;
                let (v, next) = block(lines, i, sub)?;
                i = next;
                v
            } else {
                Json::Null
            }
        } else if starts_with_flow(&rest) {
            parse_flow(&rest)?
        } else {
            scalar(&rest)?
        };
        out.set(key, v);
    }
    Ok((out, i))
}

/// `json.dumps(scenario, ensure_ascii=False, indent=2)` (`to_json`).
pub fn to_json(scenario: &Json) -> String {
    scenario.dumps(Some(2))
}

// ─────────────────────────── 시나리오 불러오기 ───────────────────────────

/// 시나리오 이름이나 경로 → 파일 (`find_scenario`). 경로가 있으면 그것, 없으면 `scenarios/` 아래에서 찾아요.
pub fn find_scenario(qa_root: &Path, name: &str, cwd: &Path) -> Option<PathBuf> {
    let p = base::expand_user(name);
    let p = if p.is_absolute() { p } else { cwd.join(p) };
    if p.exists() {
        return Some(base::resolve(&p, cwd));
    }
    let dir = qa_root.join("scenarios");
    for cand in [dir.join(name), dir.join(format!("{name}.qa.yml"))] {
        let abs = if cand.is_absolute() {
            cand.clone()
        } else {
            cwd.join(&cand)
        };
        if abs.exists() {
            return Some(base::resolve(&abs, cwd));
        }
    }
    None
}

fn read_yaml(path: &Path) -> Result<Json> {
    let text = py::read_text(path)
        .map_err(|e| YamlError(format!("{}: 읽을 수 없음 ({e})", path.display())))?;
    parse_yaml(&text)
}

fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// 시나리오 파일 → 실행 구조 (`load_scenario`). `use: <이름>`은 `steps/<이름>.qa.yml` 내용을 group으로 펼쳐요.
/// `path` · `qa_root`가 상대 경로면 `cwd` 기준이에요.
pub fn load_scenario(path: &str, qa_root: &Path, cwd: &Path) -> Result<Json> {
    let full = cwd.join(path);
    let mut data = read_yaml(&full)?;
    if !data.is_dict() || data.get("steps").is_none() {
        return err(format!("{path}: 맨 위에 steps: 가 있어야 합니다"));
    }
    if data.get("name").is_none() {
        let stem = Path::new(path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        data.set("name", Json::Str(stem.replace(".qa", "")));
    }
    let root = Root { qa_root, cwd };
    let stack = vec![Json::Str(file_name(path))];
    if !data.get("start").is_some_and(Json::truthy) {
        // 시작 화면 조건(launch: reuse · --reuse-app용)이 없으면 첫 공통 단계(use:)의 start:를 물려받아요.
        let inherited = root.inherited_start(data.get("steps").unwrap(), &stack)?;
        if let Some(start) = inherited.filter(Json::truthy) {
            data.set("start", start);
        }
    }
    let steps = root.expand(data.get("steps").unwrap(), &stack)?;
    data.set("steps", steps);
    if let Some(interrupts) = data
        .get("interrupts")
        .filter(|v| **v != Json::Null)
        .cloned()
    {
        let expanded = root.expand(&interrupts, &stack)?;
        data.set("interrupts", expanded);
    }
    Ok(data)
}

/// `_expand(steps, qa_root, stack)`: `use:`를 펼친 단계 목록 (qakit.yml `precheck`가 써요).
pub fn expand(steps: &Json, qa_root: &Path, stack: &[Json], cwd: &Path) -> Result<Json> {
    Root { qa_root, cwd }.expand(steps, stack)
}

struct Root<'a> {
    qa_root: &'a Path,
    cwd: &'a Path,
}

impl Root<'_> {
    fn step_file(&self, name: &Json) -> PathBuf {
        pathlib(
            &self
                .qa_root
                .join("steps")
                .join(format!("{}.qa.yml", name.py_str())),
        )
    }

    fn exists(&self, path: &Path) -> bool {
        self.cwd.join(path).exists()
    }

    /// 첫 단계(note는 건너뜀)가 `use: X`면 `steps/X`의 `start:`. X에도 없으면 X의 첫 `use:`를 따라 내려가요.
    fn inherited_start(&self, steps: &Json, stack: &[Json]) -> Result<Option<Json>> {
        let first = steps.as_list().and_then(|items| {
            items.iter().find(|s| match s {
                Json::Dict(pairs) => !pairs.iter().all(|(k, _)| k == "note"),
                _ => true,
            })
        });
        let Some(name) = first.and_then(|f| if f.is_dict() { f.get("use") } else { None }) else {
            return Ok(None);
        };
        let f = self.step_file(name);
        if !self.exists(&f) || stack.contains(name) {
            return Ok(None);
        }
        let sub = read_yaml(&self.cwd.join(&f))?;
        if !sub.is_dict() {
            return Ok(None);
        }
        if let Some(start) = sub.get("start").filter(|s| s.truthy()) {
            return Ok(Some(start.clone()));
        }
        let mut next = stack.to_vec();
        next.push(name.clone());
        let steps = sub.get("steps").cloned().unwrap_or(Json::List(Vec::new()));
        self.inherited_start(&steps, &next)
    }

    fn expand(&self, steps: &Json, stack: &[Json]) -> Result<Json> {
        let Some(items) = steps.as_list() else {
            return err(format!("steps는 목록이어야 합니다: {}", steps.py_repr()));
        };
        let mut out = Vec::new();
        for step in items {
            if let Some(name) = step.get("use") {
                let f = self.step_file(name);
                if !self.exists(&f) {
                    return err(format!(
                        "공통 단계 '{}'이(가) 없습니다: {}",
                        name.py_str(),
                        f.display()
                    ));
                }
                if stack.contains(name) {
                    let mut chain: Vec<String> = stack.iter().map(Json::py_str).collect();
                    chain.push(name.py_str());
                    return err(format!(
                        "공통 단계가 자기 자신을 부릅니다: {}",
                        chain.join(" → ")
                    ));
                }
                let sub = read_yaml(&self.cwd.join(&f))?;
                let mut next = stack.to_vec();
                next.push(name.clone());
                let sub_steps = sub.get("steps").cloned().unwrap_or(Json::List(Vec::new()));
                let mut group = Json::from_pairs([
                    ("group", name.clone()),
                    ("steps", self.expand(&sub_steps, &next)?),
                ]);
                let mut vars = match sub.get("vars") {
                    Some(v @ Json::Dict(_)) => v.clone(),
                    _ => Json::dict(),
                };
                if let Some(Json::Dict(with)) = step.get("with") {
                    for (k, v) in with {
                        vars.set(k.clone(), v.clone());
                    }
                }
                if vars.truthy() {
                    group.set("vars", vars);
                }
                out.push(group);
                continue;
            }
            let mut step = step.clone();
            if step.is_dict() {
                for k in ["then", "else", "steps"] {
                    if let Some(list @ Json::List(_)) = step.get(k).cloned() {
                        let expanded = self.expand(&list, stack)?;
                        step.set(k, expanded);
                    }
                }
                if let Some(repeat @ Json::Dict(_)) = step.get("repeat").cloned() {
                    if let Some(list @ Json::List(_)) = repeat.get("steps").cloned() {
                        let mut repeat = repeat;
                        repeat.set("steps", self.expand(&list, stack)?);
                        step.set("repeat", repeat);
                    }
                }
            }
            out.push(step);
        }
        Ok(Json::List(out))
    }
}

// ─────────────────────────── ID 정적 검사 ───────────────────────────

const ID_KEYS: [&str; 15] = [
    "id", "cell", "segment", "tap", "wait", "on", "of", "from", "in", "target", "exists",
    "missing", "visible", "selected", "hittable",
];

fn looks_id() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        py::re_static(
            r"^[A-Z][A-Za-z0-9_]*(\.[A-Za-z0-9_]+)+$|^[A-Z][A-Za-z0-9_]*(Cell|View)$",
            "",
        )
    })
}

/// 위치 규칙 ID(`Tab.` · `.cell` · `.nav.right.0` …): 실행 중 위치로 정해져서 앱 소스에 없어요.
pub fn rule_id() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        py::re_static(
            r"^Tab\.|\.(cell|header|footer|textField)$|\.(nav\.(left|right)|toolbar)\.\d+$",
            "",
        )
    })
}

/// 시나리오에 적힌 ID 모으기 (`collect_ids`).
pub fn collect_ids(node: &Json) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    collect_into(node, None, &mut out);
    out
}

fn collect_into(node: &Json, key: Option<&str>, out: &mut BTreeSet<String>) {
    match node {
        Json::Dict(pairs) => {
            for (k, v) in pairs {
                collect_into(v, Some(k), out);
            }
        }
        Json::List(items) => {
            for v in items {
                collect_into(v, key, out);
            }
        }
        Json::Str(s)
            if key.is_some_and(|k| ID_KEYS.contains(&k))
                && py::re_match(looks_id(), s).is_some()
                && !s.contains('{') =>
        {
            out.insert(s.clone());
        }
        _ => {}
    }
}

/// 알 수 없는 ID 목록 (`check_ids`). 위치 규칙 ID, 외부 SDK 접두어(`extra_ok`)는 통과예요.
pub fn check_ids(scenario: &Json, known: &BTreeSet<String>, extra_ok: &[String]) -> Vec<String> {
    let mut nodes = Vec::new();
    if let Some(Json::List(steps)) = scenario.get("steps") {
        nodes.extend(steps.iter().cloned());
    }
    if let Some(Json::List(interrupts)) = scenario.get("interrupts") {
        nodes.extend(interrupts.iter().cloned());
    }
    if let Some(start) = scenario.get("start").filter(|s| s.truthy()) {
        // launch: reuse의 시작 화면 조건
        nodes.push(Json::from_pairs([("expect", start.clone())]));
    }
    collect_ids(&Json::List(nodes))
        .into_iter()
        .filter(|id| {
            !(known.contains(id)
                || rule_id().is_match(id)
                || extra_ok.iter().any(|p| id.starts_with(p.as_str())))
        })
        .collect()
}

// ─────────────────────────── 단계 문법 정적 검사 ───────────────────────────

/// 실행기가 아는 단계 (`QAScenarioRunner.runStep` · 안드로이드 `Scenario.runStep`이 고르는 순서). `true`면 값이 `{ … }`여야 해요
/// — 실행기는 그 키가 있어도 값이 맵이 아니면 다음 갈래로 넘어가 끝내 "알 수 없는 단계"로 실패해요.
const STEP_KINDS: [(&str, bool); 25] = [
    ("group", false),
    ("tap", false),
    ("input", true),
    ("type", true),
    ("wait", false),
    ("wait-any", true),
    ("if", false),
    ("unless", false),
    ("read", true),
    ("scroll-to", true),
    ("swipe", true),
    ("long-press", false),
    ("drag", true),
    ("pinch", true),
    ("two-finger-tap", false),
    ("pinch-to", true),
    ("snapshot", true),
    ("expect", false),
    ("note", false),
    ("dump", false),
    ("repeat", true),
    ("read-pref", true),
    ("hide-keyboard", false),
    ("relaunch", false),
    ("fail", false),
];

/// 실행기가 아는 조건 (`check(_:)`). 조건은 키 하나짜리 맵이에요.
const CONDITION_KINDS: [&str; 15] = [
    "exists",
    "missing",
    "visible",
    "hidden",
    "selected",
    "hittable",
    "not-hittable",
    "right-of",
    "contains",
    "equals",
    "changed",
    "pref",
    "not",
    "all",
    "any",
];

/// 단계 문법 문제 목록 (`use:`를 펼친 시나리오). 실행기가 "알 수 없는 단계" · "알 수 없는 조건" · "조건 형식 오류"로
/// 실패할 것을 실행 전에 찾아요. 실행하지 않는 갈래(`if`의 `else` 등) 안도 봐요.
pub fn check_steps(scenario: &Json) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(steps) = scenario.get("steps") {
        steps_problems(steps, "", &mut out);
    }
    match scenario.get("interrupts") {
        Some(Json::List(items)) => {
            for (i, item) in items.iter().enumerate() {
                interrupt_problems(item, &format!("interrupts {}", i + 1), &mut out);
            }
        }
        Some(Json::Null) | None => {}
        Some(other) => out.push(format!(
            "interrupts는 목록이어야 합니다: {}",
            other.dumps(None)
        )),
    }
    if let Some(start) = scenario.get("start").filter(|s| s.truthy()) {
        condition_problems(start, "start", &mut out);
    }
    out
}

fn at(path: &str, i: usize) -> String {
    if path.is_empty() {
        format!("단계 {i}")
    } else {
        format!("{path} › {i}")
    }
}

fn steps_problems(steps: &Json, path: &str, out: &mut Vec<String>) {
    let Some(items) = steps.as_list() else {
        out.push(format!(
            "{}steps는 목록이어야 합니다",
            if path.is_empty() {
                String::new()
            } else {
                format!("{path}: ")
            }
        ));
        return;
    };
    for (i, step) in items.iter().enumerate() {
        step_problems(step, &at(path, i + 1), out);
    }
}

fn step_problems(step: &Json, here: &str, out: &mut Vec<String>) {
    let Some(pairs) = step.as_dict() else {
        out.push(format!(
            "{here}: 단계는 `이름: 값` 꼴이어야 합니다 (지금: {})",
            step.dumps(None)
        ));
        return;
    };
    // 실행기가 고르는 갈래 (위 순서로 처음 맞는 것)
    let kind = STEP_KINDS
        .iter()
        .find(|(k, needs_map)| step.get(k).is_some_and(|v| !*needs_map || v.is_dict()));
    let Some((kind, _)) = kind else {
        // 맵이어야 하는 단계에 다른 값을 줬는지 먼저 봐요 (`swipe: up`)
        if let Some((k, _)) = STEP_KINDS
            .iter()
            .find(|(k, needs_map)| *needs_map && step.get(k).is_some())
        {
            out.push(format!(
                "{here}: {k}는 {{ … }} 꼴이어야 합니다 (지금: {k}: {})",
                step.get(k).unwrap().dumps(None)
            ));
            return;
        }
        let names: Vec<&str> = pairs.iter().map(|(k, _)| k.as_str()).collect();
        let pool: Vec<&str> = STEP_KINDS
            .iter()
            .map(|(k, _)| *k)
            .filter(|k| *k != "group")
            .collect();
        let close: Vec<String> = names
            .iter()
            .flat_map(|n| difflib::get_close_matches(n, &pool, 2, 0.6))
            .collect();
        out.push(format!(
            "{here}: 알 수 없는 단계 {}{}",
            names.join(" · "),
            if close.is_empty() {
                String::new()
            } else {
                format!(" (비슷한 단계: {})", close.join(", "))
            }
        ));
        return;
    };
    match *kind {
        "group" => {
            let name = step.get("group").map(Json::py_str).unwrap_or_default();
            if let Some(steps) = step.get("steps") {
                steps_problems(steps, &format!("{here} (use: {name})"), out);
            }
        }
        "if" | "unless" => {
            condition_problems(step.get(kind).unwrap(), &format!("{here} {kind}"), out);
            for branch in ["then", "else"] {
                if let Some(list) = step.get(branch) {
                    steps_problems(list, &format!("{here} {branch}"), out);
                }
            }
        }
        "tap" | "long-press" => {
            if let Some(effect) = step.get("expect") {
                condition_problems(effect, &format!("{here} {kind}의 expect"), out);
            }
        }
        "expect" => condition_problems(step.get("expect").unwrap(), &format!("{here} expect"), out),
        "repeat" => {
            let spec = step.get("repeat").unwrap();
            match spec.get("until") {
                Some(until) => condition_problems(until, &format!("{here} repeat until"), out),
                None => out.push(format!("{here}: repeat에 until: 조건이 필요합니다")),
            }
            if let Some(list) = spec.get("steps") {
                steps_problems(list, &format!("{here} repeat"), out);
            }
        }
        _ => {}
    }
}

fn interrupt_problems(item: &Json, here: &str, out: &mut Vec<String>) {
    if let Some(Json::List(steps)) = item.get("steps").filter(|_| item.get("group").is_some()) {
        for (i, s) in steps.iter().enumerate() {
            interrupt_problems(s, &format!("{here} › {}", i + 1), out);
        }
        return;
    }
    let Some(kind) = ["if", "unless"].into_iter().find(|k| item.get(k).is_some()) else {
        out.push(format!(
            "{here}: 끼어든 화면 처리는 if:(또는 unless:) + then: 꼴이어야 합니다 (지금: {})",
            item.dumps(None)
        ));
        return;
    };
    condition_problems(item.get(kind).unwrap(), &format!("{here} {kind}"), out);
    if let Some(list) = item.get("then") {
        steps_problems(list, &format!("{here} then"), out);
    }
}

fn condition_problems(cond: &Json, here: &str, out: &mut Vec<String>) {
    let pairs = match cond.as_dict() {
        Some(p) if p.len() == 1 => p,
        Some(p) if p.is_empty() => {
            out.push(format!("{here}: 조건이 비어 있습니다"));
            return;
        }
        Some(p) => {
            let keys: Vec<&str> = p.iter().map(|(k, _)| k.as_str()).collect();
            out.push(format!(
                "{here}: 조건은 키 하나여야 합니다 (지금: {}). 예) {{ visible: X }} · 여럿이면 {{ all: [ … ] }}",
                keys.join(", ")
            ));
            return;
        }
        None => {
            out.push(format!(
                "{here}: 조건은 {{ visible: X }} 꼴이어야 합니다 (지금: {})",
                cond.dumps(None)
            ));
            return;
        }
    };
    let (key, value) = &pairs[0];
    match key.as_str() {
        "not" => condition_problems(value, &format!("{here} › not"), out),
        "all" | "any" => match value.as_list() {
            Some(items) => {
                for (i, c) in items.iter().enumerate() {
                    condition_problems(c, &format!("{here} › {key} {}", i + 1), out);
                }
            }
            None => out.push(format!(
                "{here}: {key}는 조건 목록이어야 합니다 ({key}: [ … ])"
            )),
        },
        k if CONDITION_KINDS.contains(&k) => {}
        k => {
            let close = difflib::get_close_matches(k, CONDITION_KINDS, 2, 0.6);
            out.push(format!(
                "{here}: 알 수 없는 조건 {k}{}",
                if close.is_empty() {
                    String::new()
                } else {
                    format!(" (비슷한 조건: {})", close.join(", "))
                }
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problems(yaml: &str) -> Vec<String> {
        check_steps(&parse_yaml(yaml).unwrap())
    }

    #[test]
    fn check_steps_accepts_known_grammar() {
        let ok = "steps:\n  - tap: A.b\n    expect: { visible: A.c }\n  - wait: { for: A.c, timeout: 5 }\n  - type: { into: A.f, text: x }\n  - swipe: { on: A.l, dir: up }\n  - if: { exists: A.p }\n    then:\n      - tap: A.p\n    else:\n      - note: 없음\n  - expect: { all: [ { visible: A.c }, { not: { exists: A.x } } ] }\n  - repeat: { until: { pref: { key: z, gte: 3 } }, steps: [ { tap: A.z } ] }\n  - group: g\n    steps:\n      - relaunch: true\n  - hide-keyboard: true\n  - fail: 여기서 멈춤\ninterrupts:\n  - if: { exists: { alert-button: 허용 } }\n    then:\n      - tap: { alert-button: 허용 }\nstart: { visible: A.home }\n";
        assert_eq!(problems(ok), Vec::<String>::new());
    }

    #[test]
    fn check_steps_finds_unknown_steps_and_bad_conditions() {
        let bad = "steps:\n  - launch: fresh\n  - tapp: A.b\n  - swipe: up\n  - expect: { id: A.c, visible: true }\n  - expect: { visibel: A.c }\n  - if: A.c\n    then: []\n  - group: open\n    steps:\n      - foo: bar\n  - repeat: { steps: [] }\n  - tap\ninterrupts:\n  - tap: A.x\nstart: { exists: A.a, visible: A.b }\n";
        assert_eq!(
            problems(bad),
            vec![
                "단계 1: 알 수 없는 단계 launch (비슷한 단계: relaunch)",
                "단계 2: 알 수 없는 단계 tapp (비슷한 단계: tap)",
                "단계 3: swipe는 { … } 꼴이어야 합니다 (지금: swipe: \"up\")",
                "단계 4 expect: 조건은 키 하나여야 합니다 (지금: id, visible). 예) { visible: X } · 여럿이면 { all: [ … ] }",
                "단계 5 expect: 알 수 없는 조건 visibel (비슷한 조건: visible)",
                "단계 6 if: 조건은 { visible: X } 꼴이어야 합니다 (지금: \"A.c\")",
                "단계 7 (use: open) › 1: 알 수 없는 단계 foo",
                "단계 8: repeat에 until: 조건이 필요합니다",
                "단계 9: 단계는 `이름: 값` 꼴이어야 합니다 (지금: \"tap\")",
                "interrupts 1: 끼어든 화면 처리는 if:(또는 unless:) + then: 꼴이어야 합니다 (지금: {\"tap\": \"A.x\"})",
                "start: 조건은 키 하나여야 합니다 (지금: exists, visible). 예) { visible: X } · 여럿이면 { all: [ … ] }",
            ]
        );
    }

    #[test]
    fn flow_and_block() {
        let v = parse_yaml("a: {x: [1, y]}\nb:\n  - c: d\n    e: 2.50\n").unwrap();
        assert_eq!(
            v.dumps(None),
            r#"{"a": {"x": [1, "y"]}, "b": [{"c": "d", "e": 2.5}]}"#
        );
    }

    #[test]
    fn errors_match_python() {
        assert_eq!(
            parse_yaml("a: [x] z").unwrap_err().0,
            "해석하지 못한 부분: 'z' (원문: [x] z)"
        );
        assert_eq!(
            parse_yaml("a:\n\tb: 1").unwrap_err().0,
            "2번째 줄: 들여쓰기에 탭을 쓰지 마세요"
        );
    }
}
