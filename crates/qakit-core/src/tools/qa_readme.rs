//! 작업공간(QA 폴더)의 README.md를 파일만 보고 자동으로 만들어요 (`Tools/scenario/qa_readme.py`).
//!
//! - 시나리오(`scenarios/*.qa.yml`): name, 맨 위 주석(설명), reset 여부, 쓰는 공통 단계, 마지막 실행 결과
//! - 공통 단계(`steps/*.qa.yml`): 맨 위 주석(설명), 쓰는 시나리오
//! - Swift 테스트(`Runner/UITests/Flows/*Tests.swift`): 클래스 · 테스트 함수와 `///` 주석, 마지막 실행 결과
//!
//! 자동 부분은 `<!-- qakit:auto:start -->` ~ `<!-- qakit:auto:end -->` 사이에만 쓰고, 그 밖의 글은 지켜요.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

use super::scenario;
use crate::py::{self, Json};

pub const START: &str = "<!-- qakit:auto:start -->";
pub const END: &str = "<!-- qakit:auto:end -->";

/// 첫 번째 주석 묶음의 앞 줄들(설명). 설명은 맨 위 주석 1~2줄로 쓰는 것이 규칙이에요.
fn top_comments(text: &str, limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut started = false;
    for line in py::splitlines(text) {
        let s = py::strip(line);
        if s.starts_with("steps:") {
            break;
        }
        if s.starts_with('#') {
            started = true;
            let body = py::strip(s.trim_start_matches('#'));
            if !body.is_empty() {
                out.push(body.to_string());
            }
        } else if started {
            break;
        }
    }
    out.truncate(limit);
    out
}

fn uses(steps: Option<&Json>, out: &mut Vec<Json>) {
    let Some(Json::List(items)) = steps else {
        if let Some(Json::Dict(_)) = steps {
            // 파이썬은 사전을 돌면 키(문자열)를 돌아서 아무 일도 하지 않아요.
        }
        return;
    };
    for st in items {
        if st.is_dict() {
            if let Some(u) = st.get("use") {
                if !out.contains(u) {
                    out.push(u.clone());
                }
            }
            for k in ["then", "else", "steps"] {
                uses(st.get(k), out);
            }
            if let Some(repeat @ Json::Dict(_)) = st.get("repeat") {
                uses(repeat.get("steps"), out);
            }
        }
    }
}

fn last_results(root: &Path) -> HashMap<String, Json> {
    let mut last = HashMap::new();
    let f = root.join("history.jsonl");
    if let Ok(text) = py::read_text(&f) {
        for line in py::splitlines(&text) {
            let Some(r) = Json::loads(line) else {
                continue;
            };
            let test = r.get("test").map(Json::py_str).unwrap_or_default();
            last.insert(test, r);
        }
    }
    last
}

fn result_cell(r: Option<&Json>) -> String {
    let Some(r) = r else {
        return "-".into();
    };
    let mark = match r.get("result").and_then(Json::as_str) {
        Some("Passed") => "✅",
        Some("Failed") => "❌",
        Some("Skipped") => "⏭",
        _ => "•",
    };
    let at: String = r
        .get("at")
        .map(Json::py_str)
        .unwrap_or_default()
        .chars()
        .take(16)
        .collect();
    let seconds = r
        .get("seconds")
        .map(Json::py_str)
        .unwrap_or_else(|| "0".into());
    format!("{mark} {} ({seconds}초)", at.replace('T', " "))
}

fn class_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| py::re_static(r"\s*(?:final\s+)?class\s+(\w+)\s*:", ""))
}

fn func_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| py::re_static(r"\s*func\s+(test\w*)\s*\(", ""))
}

/// `Runner/UITests/Flows/*Tests.swift`의 (클래스, 테스트 함수, 설명, 파일 이름).
fn swift_tests(root: &Path) -> Vec<(String, String, String, String)> {
    let flows = root.join("Runner").join("UITests").join("Flows");
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(&flows) else {
        return out;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with("Tests.swift"))
        .map(|e| e.path())
        .collect();
    files.sort();
    for f in files {
        let text = py::read_text_lossy(&f).unwrap_or_default();
        let lines = py::splitlines(&text);
        let mut cls: Option<String> = None;
        let mut cls_doc = String::new();
        let file_doc = lines
            .iter()
            .map(|l| py::strip(l))
            .find(|l| l.starts_with("//") && !l.starts_with("///"))
            .map(|l| py::strip(l.trim_start_matches('/')).to_string())
            .unwrap_or_default();
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        for (i, line) in lines.iter().enumerate() {
            if let Some(m) = py::re_match(class_re(), line) {
                if cls.is_none() {
                    cls = Some(m[1].to_string());
                    let doc = doc_above(&lines, i, true);
                    cls_doc = if doc.is_empty() {
                        file_doc.clone()
                    } else {
                        doc
                    };
                }
            }
            if let Some(m) = py::re_match(func_re(), line) {
                if let Some(c) = &cls {
                    let doc = doc_above(&lines, i, false);
                    let doc = if doc.is_empty() { cls_doc.clone() } else { doc };
                    out.push((c.clone(), m[1].to_string(), doc, name.clone()));
                }
            }
        }
    }
    out
}

fn doc_above(lines: &[&str], i: usize, first_only: bool) -> String {
    let mut doc: Vec<String> = Vec::new();
    let mut j = i as isize - 1;
    while j >= 0 && py::strip(lines[j as usize]).starts_with("///") {
        let body: String = py::strip(lines[j as usize]).chars().skip(3).collect();
        doc.insert(0, py::strip(&body).to_string());
        j -= 1;
    }
    let doc: Vec<String> = doc.into_iter().filter(|d| !d.is_empty()).collect();
    if first_only {
        doc.first().cloned().unwrap_or_default()
    } else {
        doc.join(" ")
    }
}

fn esc(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

fn sorted_glob(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(suffix))
        .map(|e| e.path())
        .collect();
    files.sort();
    files
}

/// 자동 부분 글 (`render`).
pub fn render(root: &Path) -> String {
    let last = last_results(root);
    struct Row {
        stem: String,
        name: Json,
        desc: String,
        reset: bool,
        uses: Vec<Json>,
        stem_result: Option<Json>,
    }
    let mut rows = Vec::new();
    let mut step_users: Vec<(Json, Vec<String>)> = Vec::new();
    for f in sorted_glob(&root.join("scenarios"), ".qa.yml") {
        let text = py::read_text(&f).unwrap_or_default();
        let data = scenario::parse_yaml(&text).unwrap_or_else(|_| Json::dict());
        let fname = f.file_name().unwrap().to_string_lossy().into_owned();
        let stem = fname.replace(".qa.yml", "");
        let mut used = Vec::new();
        uses(data.get("steps"), &mut used);
        for u in &used {
            match step_users.iter_mut().find(|(k, _)| k == u) {
                Some((_, users)) => users.push(stem.clone()),
                None => step_users.push((u.clone(), vec![stem.clone()])),
            }
        }
        rows.push(Row {
            desc: top_comments(&text, 2).join(" "),
            name: data.get("name").cloned().unwrap_or(Json::str("")),
            reset: data.get("reset") == Some(&Json::Bool(true)),
            stem_result: last.get(&stem).cloned(),
            uses: used,
            stem,
        });
    }

    let mut lines: Vec<String> = vec![
        START.into(),
        "".into(),
        "## QA 목록 (자동 생성)".into(),
        "".into(),
        "> `qakit`이 파일을 보고 만든다 (run·test·check·save·restore 때 갱신, 수동: `qakit readme`). 이 표시 사이는 직접 고치지 않는다.".into(),
        "".into(),
    ];
    lines.push("### 시나리오 파일 — `qakit run <이름>`".into());
    lines.push("".into());
    if !rows.is_empty() {
        lines.push("| 이름 | 무엇을 확인하나 | 앱 초기화 | 쓰는 공통 단계 | 마지막 실행 |".into());
        lines.push("|---|---|---|---|---|".into());
        for r in &rows {
            let mut what = format!("**{}**", esc(&r.name.py_str()));
            if !r.desc.is_empty() {
                what.push_str(&format!("<br>{}", esc(&r.desc)));
            }
            let used: Vec<String> = r.uses.iter().map(|u| format!("`{}`", u.py_str())).collect();
            let used = if used.is_empty() {
                "-".to_string()
            } else {
                used.join(", ")
            };
            lines.push(format!(
                "| `{}` | {what} | {} | {used} | {} |",
                r.stem,
                if r.reset { "예 ⚠️" } else { "아니오" },
                result_cell(r.stem_result.as_ref())
            ));
        }
        if rows.iter().any(|r| r.reset) {
            lines.push("".into());
            lines.push("⚠️ 앱 초기화 시나리오는 실행 전에 앱을 재설치하고 키체인을 지운다 (로그아웃 상태부터 시작).".into());
        }
    } else {
        lines.push("(없음)".into());
    }
    lines.push("".into());

    lines.push("### 공통 단계 — 시나리오에서 `- use: <이름>`".into());
    lines.push("".into());
    let step_files = sorted_glob(&root.join("steps"), ".qa.yml");
    if !step_files.is_empty() {
        lines.push("| 이름 | 하는 일 | 쓰는 시나리오 |".into());
        lines.push("|---|---|---|".into());
        for f in step_files {
            let fname = f.file_name().unwrap().to_string_lossy().into_owned();
            let stem = fname.replace(".qa.yml", "");
            let desc = top_comments(&py::read_text(&f).unwrap_or_default(), 2).join(" ");
            let users: Vec<String> = step_users
                .iter()
                .find(|(k, _)| *k == Json::Str(stem.clone()))
                .map(|(_, u)| u.iter().map(|s| format!("`{s}`")).collect())
                .unwrap_or_default();
            let desc = esc(&desc);
            lines.push(format!(
                "| `{stem}` | {} | {} |",
                if desc.is_empty() { "-" } else { &desc },
                if users.is_empty() {
                    "-".to_string()
                } else {
                    users.join(", ")
                }
            ));
        }
    } else {
        lines.push("(없음)".into());
    }
    lines.push("".into());

    let tests = swift_tests(root);
    lines.push("### Swift 테스트 — `qakit test <클래스>[/<테스트>]`".into());
    lines.push("".into());
    if !tests.is_empty() {
        lines.push("| 테스트 | 무엇을 확인하나 | 파일 | 마지막 실행 |".into());
        lines.push("|---|---|---|---|".into());
        for (cls, func, doc, fname) in &tests {
            let r = last.get(&format!("{cls}/{func}()"));
            let doc = esc(doc);
            lines.push(format!(
                "| `{cls}/{func}` | {} | `{fname}` | {} |",
                if doc.is_empty() { "-" } else { &doc },
                result_cell(r)
            ));
        }
    } else {
        lines.push("(없음)".into());
    }
    lines.push("".into());
    lines.push(END.into());
    lines.join("\n")
}

/// README.md를 쓰거나 자동 부분만 바꿔요 (`write`). 바뀌었으면 `true`예요.
pub fn write(root: &Path, name: &str, app_line: &str) -> std::io::Result<bool> {
    let path = root.join("README.md");
    let auto = render(root);
    let new = if path.exists() {
        let text = py::read_text(&path)?;
        match (text.find(START), text.find(END)) {
            (Some(start), Some(end)) => {
                format!("{}{auto}{}", &text[..start], &text[end + END.len()..])
            }
            _ => format!("{}\n\n{auto}\n", py::rstrip(&text)),
        }
    } else {
        format!(
            "# {name} QA\n\n이 폴더는 qa-kit QA 작업공간이다. {app_line}\n\n\
             - 실행: `qakit run <시나리오>` / `qakit test` / 기록 `qakit history`\n\
             - 새 QA 만들기: AI에게 `/qa-kit <시나리오 설명>` (만든 뒤 `qakit save`)\n\
             - 앱 특이사항: `NOTES.md` · 복구: `qakit restore`\n\n{auto}\n"
        )
    };
    if !path.exists() || py::read_text(&path)? != new {
        std::fs::write(&path, new)?;
        return Ok(true);
    }
    Ok(false)
}
