//! AI가 다음 작업 때 참고할 작업공간 경험: 자꾸 느린 단계 · 여러 시나리오가 같이 밟는 앞부분.
//!
//! 둘 다 이미 있는 기록에서 뽑아요 — 실행 결과의 단계별 시간(`output.log`의 `timing:`)과 `scenarios/*.qa.yml`.
//! AI 작업을 시작할 때 작업공간 사정(`ai::ai_workspace_context`)에 붙여서, 느린 구간에 고정 대기를 더 넣지 않고
//! 같은 앞부분은 공통 단계(`use:`)로 지나가게 해요.

use std::collections::BTreeMap;
use std::path::Path;

use crate::base::Workspace;
use crate::py::{self, Json};
use crate::tools::scenario;
use crate::{save, ui_data};

/// 시나리오마다 볼 최근 통과 실행 수
const RUNS: usize = 5;

/// 자꾸 느린 단계: 최근 통과 실행들에서 같은 자리 · 같은 단계의 시간 중앙값.
#[derive(Clone, Debug, PartialEq)]
pub struct SlowStep {
    pub scenario: String,
    pub step: String,
    pub seconds: f64,
    /// 몇 번의 실행에서 쟀나
    pub runs: usize,
}

/// 한 시나리오의 실행 기록들(`output.log` 글) → 중앙값이 `min_secs` 이상인 단계.
/// 단계는 맨 위 단계(공통 단계 안은 빼고)만, 앱 실행은 빼요. 자리(몇 번째 단계)와 글이 같아야 같은 단계예요.
pub fn slow_from_logs(scenario: &str, logs: &[String], min_secs: f64) -> Vec<SlowStep> {
    let mut by_step: BTreeMap<(usize, String), Vec<f64>> = BTreeMap::new();
    for log in logs {
        let rows = ui_data::ui_timings(log);
        let top = rows
            .as_list()
            .into_iter()
            .flatten()
            .filter(|r| r.get("depth").and_then(Json::as_f64) == Some(0.0))
            .filter(|r| r.get_str("name") != Some("앱 실행"));
        for (i, r) in top.enumerate() {
            let name = r.get_str("name").unwrap_or_default().to_string();
            let secs = r.get("seconds").and_then(Json::as_f64).unwrap_or(0.0);
            by_step.entry((i, name)).or_default().push(secs);
        }
    }
    let mut out: Vec<SlowStep> = by_step
        .into_iter()
        .filter_map(|((_, step), mut v)| {
            v.sort_by(f64::total_cmp);
            let mid = v.len() / 2;
            let median = if v.len() % 2 == 0 {
                (v[mid - 1] + v[mid]) / 2.0
            } else {
                v[mid]
            };
            (median >= min_secs).then(|| SlowStep {
                scenario: scenario.to_string(),
                step,
                seconds: median,
                runs: v.len(),
            })
        })
        .collect();
    out.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
    out
}

/// 작업공간 전체에서 자꾸 느린 단계 (느린 순, `limit`개까지).
pub fn slow_steps(ws: &Workspace, min_secs: f64, limit: usize) -> Vec<SlowStep> {
    // 시나리오마다 최근 통과 실행의 결과 폴더 (새것부터)
    let mut dirs: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for r in ui_data::ui_history(ws, 20000).into_iter().rev() {
        if r.get_str("kind") != Some("run")
            || r.get_str("result") != Some("Passed")
            || r.get("draft").is_some_and(Json::truthy)
        {
            continue;
        }
        let (Some(test), Some(dir)) = (r.get_str("test"), r.get_str("dir")) else {
            continue;
        };
        let list = dirs.entry(test.to_string()).or_default();
        if list.len() < RUNS {
            list.push(dir.to_string());
        }
    }
    let mut out = Vec::new();
    for (test, list) in dirs {
        // 지운 시나리오의 옛 기록은 빼요
        if !ws
            .root
            .join("scenarios")
            .join(format!("{test}.qa.yml"))
            .exists()
        {
            continue;
        }
        let logs: Vec<String> = list
            .iter()
            .filter_map(|d| py::read_text(&ws.results_dir.join(d).join("output.log")).ok())
            .collect();
        out.extend(slow_from_logs(&test, &logs, min_secs));
    }
    out.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
    out.truncate(limit);
    out
}

/// 여러 시나리오가 같이 밟는 앞부분 (공통 단계로 뺄 후보).
#[derive(Clone, Debug, PartialEq)]
pub struct SharedPrefix {
    pub scenarios: Vec<String>,
    /// 단계 글 (시나리오에 쓰는 꼴)
    pub steps: Vec<String>,
}

/// 시나리오 이름 · 단계 글 목록들 → 맨 앞부터 `min_len`단계 이상 같은 묶음 (길고 많이 겹치는 것부터).
/// 이미 `use:`로 시작하는 단계는 공통 단계라 세지 않아요(거기서 끊어요).
pub fn shared_from(steps: &[(String, Vec<String>)], min_len: usize) -> Vec<SharedPrefix> {
    let plain = |s: &[String]| -> usize {
        s.iter()
            .take_while(|t| !t.trim_start().starts_with("use:"))
            .count()
    };
    let mut groups: BTreeMap<Vec<String>, Vec<String>> = BTreeMap::new();
    for (i, (a, sa)) in steps.iter().enumerate() {
        for (b, sb) in steps.iter().skip(i + 1) {
            let n = sa
                .iter()
                .zip(sb)
                .take(plain(sa).min(plain(sb)))
                .take_while(|(x, y)| x == y)
                .count();
            if n < min_len {
                continue;
            }
            let g = groups.entry(sa[..n].to_vec()).or_default();
            for name in [a, b] {
                if !g.contains(name) {
                    g.push(name.clone());
                }
            }
        }
    }
    // 더 긴 앞부분이 같은 시나리오들을 다 덮으면 짧은 쪽은 빼요.
    let all: Vec<(Vec<String>, Vec<String>)> = groups.into_iter().collect();
    let mut out: Vec<SharedPrefix> = all
        .iter()
        .filter(|(p, names)| {
            !all.iter().any(|(q, others)| {
                q.len() > p.len() && q.starts_with(p) && names.iter().all(|n| others.contains(n))
            })
        })
        .map(|(p, names)| {
            let mut scenarios = names.clone();
            scenarios.sort();
            SharedPrefix {
                scenarios,
                steps: p.clone(),
            }
        })
        .collect();
    out.sort_by(|a, b| {
        (b.scenarios.len() * b.steps.len())
            .cmp(&(a.scenarios.len() * a.steps.len()))
            .then_with(|| a.scenarios.cmp(&b.scenarios))
    });
    out
}

/// 시나리오 파일의 단계 글 목록.
fn scenario_steps(f: &Path) -> Option<Vec<String>> {
    let text = py::read_text(f).ok()?;
    let doc = scenario::parse_yaml(&text).ok()?;
    let steps = doc.get("steps")?.as_list()?;
    Some(steps.iter().map(step_text).collect())
}

/// 단계 하나를 시나리오에 쓰는 꼴로: 키 하나면 `tap: X`, 여럿이면 `{ tap: X, expect: … }`.
pub fn step_text(step: &Json) -> String {
    match step {
        Json::Dict(items) if items.len() == 1 => {
            format!("{}: {}", items[0].0, save::flow_text(&items[0].1))
        }
        other => save::flow_text(other),
    }
}

/// `scenarios/` 안 시나리오들의 공통 앞부분 (`limit`개까지).
pub fn shared_prefixes(ws: &Workspace, min_len: usize, limit: usize) -> Vec<SharedPrefix> {
    let mut files: Vec<_> = std::fs::read_dir(ws.root.join("scenarios"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".qa.yml"))
        .collect();
    files.sort();
    let steps: Vec<(String, Vec<String>)> = files
        .iter()
        .filter_map(|f| {
            let name = f
                .file_name()?
                .to_string_lossy()
                .trim_end_matches(".qa.yml")
                .to_string();
            Some((name, scenario_steps(f)?))
        })
        .collect();
    let mut out = shared_from(&steps, min_len);
    out.truncate(limit);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(secs: &[(f64, &str)]) -> String {
        let mut s =
            String::from("via: qakit serve · 9초 · 통과\ntiming: 앱 실행 3.4초 · 단계 4초\n");
        s.push_str("    3.4초  앱 실행\n");
        for (t, name) in secs {
            s.push_str(&format!("  {t:5.1}초  {name}\n"));
        }
        s
    }

    #[test]
    fn slow_steps_use_median_per_position() {
        let logs = vec![
            log(&[(0.1, "wait: a"), (3.0, "tap: b"), (0.5, "tap: c")]),
            log(&[(0.1, "wait: a"), (2.6, "tap: b"), (4.0, "tap: c")]),
            log(&[(0.1, "wait: a"), (9.0, "tap: b"), (0.5, "tap: c")]),
        ];
        let slow = slow_from_logs("login-01", &logs, 2.0);
        // tap: b 중앙값 3.0 (한 번 9초여도), tap: c 중앙값 0.5라 빠짐, 앱 실행은 세지 않음
        assert_eq!(
            slow,
            vec![SlowStep {
                scenario: "login-01".into(),
                step: "tap: b".into(),
                seconds: 3.0,
                runs: 3
            }]
        );
        assert!(slow_from_logs("x", &[], 2.0).is_empty());
    }

    #[test]
    fn timings_depth_ignores_number_padding() {
        // "  " + 깊이마다 "  " + 다섯 칸 시간: 3.4초(빈칸 둘)도 12.5초도 맨 위, 공통 단계 안은 깊이 1
        let log = "timing: x\n    3.4초  앱 실행\n   12.5초  use: login\n      0.5초  tap: a\n    1.0초  tap: b\n";
        let rows = ui_data::ui_timings(log);
        let depths: Vec<_> = rows
            .as_list()
            .unwrap()
            .iter()
            .map(|r| r.get("depth").and_then(Json::as_f64).unwrap())
            .collect();
        assert_eq!(depths, [0.0, 0.0, 1.0, 0.0]);
        let slow = slow_from_logs("s", &[log.to_string()], 0.9);
        let names: Vec<_> = slow.iter().map(|s| s.step.as_str()).collect();
        assert_eq!(names, ["use: login", "tap: b"]);
    }

    #[test]
    fn shared_prefixes_find_longest_common_start() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let steps = vec![
            (
                "login-01".to_string(),
                s(&["wait: A", "type: B", "tap: C", "expect: D"]),
            ),
            (
                "login-02".to_string(),
                s(&["wait: A", "type: B", "tap: C", "tap: E"]),
            ),
            ("login-03".to_string(), s(&["wait: A", "type: B", "tap: X"])),
            (
                "home-01".to_string(),
                s(&["use: login", "wait: A", "type: B", "tap: C"]),
            ),
        ];
        let got = shared_from(&steps, 2);
        assert_eq!(got[0].scenarios, ["login-01", "login-02"]);
        assert_eq!(got[0].steps, s(&["wait: A", "type: B", "tap: C"]));
        // 2단계 앞부분은 셋이 같이 밟아요 (login-01 · 02만 덮는 긴 것과 따로)
        assert_eq!(got[1].scenarios, ["login-01", "login-02", "login-03"]);
        assert_eq!(got[1].steps, s(&["wait: A", "type: B"]));
        assert_eq!(got.len(), 2);
        // use:로 시작하는 시나리오는 이미 공통 단계를 써요
        assert!(got
            .iter()
            .all(|g| !g.scenarios.contains(&"home-01".to_string())));
        assert!(shared_from(&steps, 4).is_empty());
    }
}
