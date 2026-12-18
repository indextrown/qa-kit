//! 손으로 기록할 때 앱이 실제로 받은 요소 (AutoID가 `UIApplication.sendEvent:`에서 적어요).
//! tapflow `packages/ios-agent/src/app-observer.m`(MIT)와 같은 방식이에요.
//!
//! 앱 손으로 기록은 누른 자리의 요소를 화면 구조(XCUITest 덤프)의 좌표로 짐작해요. 겹친 요소(팝업 뒤 단추) · 셀 안 단추에서
//! 틀릴 수 있고, 누른 직후 화면 구조를 다시 읽기 전에는 짐작할 수도 없어요. 그래서 AutoID(시뮬레이터에 주입)가 손가락이 닿을
//! 때 UIKit이 터치를 보낸 뷰에서 가장 가까운 요소를 `/tmp/qakit-touch-<udid>/touch-<pid>-<n>.json`으로 적고, 기록할 때 이것을
//! 먼저 따라요. 폴더 안 `on` 파일이 있을 때만 적어요 (손 조작을 쓸 때 켜고 창을 닫을 때 꺼요).
//!
//! 고르는 규칙 ([`choose`]):
//! - 앱이 누른 자리 아래 화면 구조 요소(후보, 단계 대상이 붙어 옴)를 보내면, 그중 보고와 ID가 같은 것 → 라벨이 같은 것.
//!   같은 것이 여럿이면 테두리가 가장 가까운 것. 맞는 후보가 없으면 고르지 않아요 (앱의 짐작을 따름).
//! - 후보가 없으면(화면 구조를 다시 읽기 전) 보고의 ID가 그 창에 하나뿐일 때만 그 ID로.

use std::fs;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use crate::py::Json;

/// 기기의 보고 폴더.
pub fn dir(udid: &str) -> PathBuf {
    PathBuf::from(format!("/tmp/qakit-touch-{udid}"))
}

fn safe_udid(udid: &str) -> bool {
    !udid.is_empty()
        && udid.len() <= 64
        && udid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// 적기를 켜요: 폴더(0700, 내 것)와 `on` 파일. 남의 폴더 · 링크면 켜지 않아요 → 켰으면 `true`.
pub fn enable(udid: &str) -> bool {
    if !safe_udid(udid) {
        return false;
    }
    let d = dir(udid);
    match fs::symlink_metadata(&d) {
        Ok(m) => {
            // SAFETY: getuid는 실패하지 않아요.
            let me = unsafe { libc::getuid() };
            if !m.is_dir() || m.uid() != me {
                return false;
            }
            if m.mode() & 0o077 != 0
                && fs::set_permissions(&d, fs::Permissions::from_mode(0o700)).is_err()
            {
                return false;
            }
        }
        Err(_) => {
            if fs::DirBuilder::new().mode(0o700).create(&d).is_err() {
                return false;
            }
        }
    }
    // 아무도 읽지 않은 보고(AI · 다른 손 조작)는 30초 뒤 지워요.
    if let Ok(rd) = fs::read_dir(&d) {
        let old = SystemTime::now() - Duration::from_secs(30);
        for e in rd.flatten() {
            let stale = e
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t < old);
            if stale && e.file_name().to_string_lossy().starts_with("touch-") {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    let on = d.join("on");
    if fs::symlink_metadata(&on).is_ok_and(|m| m.is_file()) {
        return true;
    }
    fs::write(&on, b"").is_ok()
}

static SEEN: AtomicBool = AtomicBool::new(false);

/// 이 프로세스에서 보고를 하나라도 받았나 (AutoID가 적고 있는지 — 없으면 오래 기다리지 않아요).
pub fn seen() -> bool {
    SEEN.load(Ordering::Relaxed)
}

/// 적기를 끄고 남은 보고를 지워요 (창을 닫을 때).
pub fn disable(udid: &str) {
    if !safe_udid(udid) {
        return;
    }
    let d = dir(udid);
    if !fs::symlink_metadata(&d).is_ok_and(|m| m.is_dir()) {
        return;
    }
    let _ = fs::remove_file(d.join("on"));
    for (path, _) in reports(udid) {
        let _ = fs::remove_file(path);
    }
}

/// AutoID가 적은 보고 하나.
#[derive(Clone, Debug, PartialEq)]
pub struct Touched {
    /// 닿은 때 (벽시계 ms)
    pub at: f64,
    /// 닿은 자리 (기기 세로 화면 대비 0~1)
    pub x: f64,
    pub y: f64,
    pub id: Option<String>,
    pub label: Option<String>,
    /// 테두리 (점): x, y, w, h
    pub frame: Option<[f64; 4]>,
    pub input: bool,
    /// 같은 창에서 같은 ID를 가진 보이는 뷰 수
    pub same: u32,
}

impl Touched {
    pub fn parse(v: &Json) -> Option<Touched> {
        let num = |k: &str| v.get(k).and_then(Json::as_f64);
        let text = |k: &str| v.get_str(k).filter(|s| !s.is_empty()).map(str::to_string);
        let frame = v.get("frame").and_then(Json::as_list).and_then(|l| {
            let f: Vec<f64> = l.iter().filter_map(Json::as_f64).collect();
            (f.len() == 4).then(|| [f[0], f[1], f[2], f[3]])
        });
        Some(Touched {
            at: num("at")?,
            x: num("x")?,
            y: num("y")?,
            id: text("id").filter(|i| !i.starts_with("_Tt")),
            label: text("label"),
            frame,
            input: v.get_truthy("input"),
            same: num("same").unwrap_or(0.0).max(0.0) as u32,
        })
    }
}

/// 폴더의 보고 파일들 (다 쓴 것만, `.tmp` 빼고).
fn reports(udid: &str) -> Vec<(PathBuf, Option<Touched>)> {
    let Ok(rd) = fs::read_dir(dir(udid)) else {
        return Vec::new();
    };
    rd.flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            n.starts_with("touch-") && n.ends_with(".json")
        })
        .map(|e| {
            let t = fs::read_to_string(e.path())
                .ok()
                .and_then(|s| Json::loads(&s))
                .and_then(|j| Touched::parse(&j));
            (e.path(), t)
        })
        .collect()
}

/// 누른 때(`since`, 벽시계 ms) 뒤 `(x, y)` 가까이(화면 대비 0.06 안)에 닿은 보고를 `timeout`까지 기다려요.
/// 본 보고와 그보다 오래된 보고는 지워요.
pub fn wait(udid: &str, since: f64, x: f64, y: f64, timeout: Duration) -> Option<Touched> {
    if !safe_udid(udid) {
        return None;
    }
    let deadline = Instant::now() + timeout;
    loop {
        let all = reports(udid);
        let mut best: Option<(PathBuf, Touched)> = None;
        for (path, t) in &all {
            let Some(t) = t else { continue };
            // 앞선 누름의 보고: 시계 차이를 조금 봐 줘요.
            if t.at + 50.0 < since || (t.x - x).hypot(t.y - y) > 0.06 {
                continue;
            }
            if best.as_ref().is_none_or(|(_, b)| t.at < b.at) {
                best = Some((path.clone(), t.clone()));
            }
        }
        if let Some((_, t)) = &best {
            SEEN.store(true, Ordering::Relaxed);
            for (path, other) in &all {
                if other.as_ref().is_none_or(|o| o.at <= t.at) {
                    let _ = fs::remove_file(path);
                }
            }
            return best.map(|(_, t)| t);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// 앱이 보낸 후보: 누른 자리 아래 화면 구조 요소와 그 단계 대상.
#[derive(Clone, Debug, PartialEq)]
pub struct Cand {
    pub id: Option<String>,
    pub label: Option<String>,
    /// 점: x, y, w, h
    pub frame: [f64; 4],
    pub sel: String,
}

impl Cand {
    /// 요청 본문의 `cands` → 후보들 (`{id, label, frame: [x, y, w, h], sel}`).
    pub fn list(body: &Json) -> Vec<Cand> {
        let Some(items) = body.get("cands").and_then(Json::as_list) else {
            return Vec::new();
        };
        items
            .iter()
            .filter_map(|c| {
                let f: Vec<f64> = c
                    .get("frame")
                    .and_then(Json::as_list)?
                    .iter()
                    .filter_map(Json::as_f64)
                    .collect();
                let text = |k: &str| c.get_str(k).filter(|s| !s.is_empty()).map(str::to_string);
                Some(Cand {
                    id: text("id"),
                    label: text("label"),
                    frame: (f.len() == 4).then(|| [f[0], f[1], f[2], f[3]])?,
                    sel: text("sel")?,
                })
            })
            .collect()
    }
}

fn gap(a: &[f64; 4], b: &[f64; 4]) -> f64 {
    a.iter().zip(b).map(|(p, q)| (p - q).abs()).sum()
}

/// 보고에 맞는 단계 대상 (모듈 설명의 규칙). 못 고르면 `None` — 앱의 짐작을 따라요.
pub fn choose(t: &Touched, cands: &[Cand]) -> Option<String> {
    let nearest = |pick: Vec<&Cand>| -> Option<String> {
        let f = t.frame;
        pick.into_iter()
            .min_by(|a, b| {
                let (ga, gb) = match f {
                    Some(f) => (gap(&a.frame, &f), gap(&b.frame, &f)),
                    None => (0.0, 0.0),
                };
                ga.total_cmp(&gb)
            })
            .map(|c| c.sel.clone())
    };
    if !cands.is_empty() {
        if let Some(id) = &t.id {
            let same: Vec<&Cand> = cands.iter().filter(|c| c.id.as_ref() == Some(id)).collect();
            if !same.is_empty() {
                return nearest(same);
            }
        }
        if let Some(label) = t.label.as_ref().filter(|_| !t.input) {
            let same: Vec<&Cand> = cands
                .iter()
                .filter(|c| c.label.as_ref() == Some(label))
                .collect();
            if !same.is_empty() {
                return nearest(same);
            }
        }
        return None;
    }
    t.id.as_ref()
        .filter(|_| t.same == 1)
        .map(|id| crate::yaml::yq(id))
}

/// 손짓 종류와 대상 → 단계 글 (`tap` · `press`만, 끌기는 화면 구조로 정해요).
pub fn step_for(kind: &str, sel: &str, seconds: f64) -> Option<String> {
    match kind {
        "tap" => Some(format!("tap: {sel}")),
        "press" => Some(format!(
            "long-press: {{ on: {sel}, seconds: {:.1} }}",
            seconds.min(5.0)
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touched(id: Option<&str>, label: Option<&str>, frame: [f64; 4], same: u32) -> Touched {
        Touched {
            at: 1000.0,
            x: 0.5,
            y: 0.5,
            id: id.map(str::to_string),
            label: label.map(str::to_string),
            frame: Some(frame),
            input: false,
            same,
        }
    }

    fn cand(id: Option<&str>, label: Option<&str>, frame: [f64; 4], sel: &str) -> Cand {
        Cand {
            id: id.map(str::to_string),
            label: label.map(str::to_string),
            frame,
            sel: sel.into(),
        }
    }

    #[test]
    fn parses_report_and_drops_swiftui_names() {
        let j = Json::loads(
            r#"{"seq":3,"at":1734500000123.5,"pid":42,"x":0.5,"y":0.25,
                "frame":[20,200,350,44],"cls":"UIButton","id":"LoginView.loginButton",
                "same":1,"order":0,"label":"로그인"}"#,
        )
        .unwrap();
        let t = Touched::parse(&j).unwrap();
        assert_eq!(t.id.as_deref(), Some("LoginView.loginButton"));
        assert_eq!(t.label.as_deref(), Some("로그인"));
        assert_eq!(t.frame, Some([20.0, 200.0, 350.0, 44.0]));
        assert_eq!(t.same, 1);
        assert!(!t.input);
        let j =
            Json::loads(r#"{"at":1,"x":0.1,"y":0.2,"id":"_TtC5Hello4View","input":true}"#).unwrap();
        let t = Touched::parse(&j).unwrap();
        assert_eq!(t.id, None);
        assert!(t.input);
        // 자리 · 때가 없으면 보고로 치지 않아요
        assert!(Touched::parse(&Json::loads(r#"{"id":"a"}"#).unwrap()).is_none());
    }

    #[test]
    fn report_beats_the_guess_under_the_finger() {
        // 화면 구조로는 팝업 뒤 단추가 더 작아서 골라졌지만, 앱은 팝업 닫기 단추를 받았어요.
        let cands = vec![
            cand(
                Some("HomeView.buyButton"),
                Some("구매"),
                [100.0, 400.0, 80.0, 30.0],
                "HomeView.buyButton",
            ),
            cand(
                Some("Popup.closeButton"),
                Some("닫기"),
                [40.0, 380.0, 300.0, 60.0],
                "Popup.closeButton",
            ),
        ];
        let t = touched(
            Some("Popup.closeButton"),
            Some("닫기"),
            [40.0, 380.0, 300.0, 60.0],
            1,
        );
        assert_eq!(choose(&t, &cands).as_deref(), Some("Popup.closeButton"));
        // 같은 ID가 여럿(셀)이면 테두리가 가까운 쪽의 대상 (순서 번호는 앱이 화면 구조로 붙임)
        let cells = vec![
            cand(
                Some("ShipCell"),
                None,
                [0.0, 100.0, 390.0, 60.0],
                "{ id: ShipCell, index: 0 }",
            ),
            cand(
                Some("ShipCell"),
                None,
                [0.0, 160.0, 390.0, 60.0],
                "{ id: ShipCell, index: 1 }",
            ),
        ];
        let t = touched(Some("ShipCell"), None, [0.0, 161.0, 390.0, 60.0], 2);
        assert_eq!(
            choose(&t, &cells).as_deref(),
            Some("{ id: ShipCell, index: 1 }")
        );
        // ID 없는 단추는 라벨로
        let cands = vec![cand(
            None,
            Some("확인"),
            [10.0, 10.0, 50.0, 30.0],
            "{ type: button, label: 확인 }",
        )];
        let t = touched(None, Some("확인"), [10.0, 10.0, 50.0, 30.0], 0);
        assert_eq!(
            choose(&t, &cands).as_deref(),
            Some("{ type: button, label: 확인 }")
        );
        // 맞는 후보가 없으면 고르지 않아요 (앱의 짐작)
        let t = touched(Some("Other.view"), Some("다른 것"), [0.0, 0.0, 1.0, 1.0], 1);
        assert_eq!(choose(&t, &cands), None);
    }

    #[test]
    fn without_screen_only_a_unique_id() {
        let t = touched(Some("LoginView.loginButton"), Some("로그인"), [0.0; 4], 1);
        assert_eq!(choose(&t, &[]).as_deref(), Some("LoginView.loginButton"));
        let t = touched(Some("Login: ok"), None, [0.0; 4], 1);
        assert_eq!(choose(&t, &[]).as_deref(), Some("\"Login: ok\""));
        let t = touched(Some("ShipCell"), None, [0.0; 4], 3);
        assert_eq!(choose(&t, &[]), None);
        let t = touched(None, Some("확인"), [0.0; 4], 0);
        assert_eq!(choose(&t, &[]), None);
        assert_eq!(step_for("tap", "a", 0.0).as_deref(), Some("tap: a"));
        assert_eq!(
            step_for("press", "a", 7.0).as_deref(),
            Some("long-press: { on: a, seconds: 5.0 }")
        );
        assert_eq!(step_for("swipe", "a", 1.0), None);
    }

    #[test]
    fn waits_for_the_report_near_the_touch() {
        let udid = format!("TEST-TOUCHED-{}", std::process::id());
        assert!(enable(&udid));
        let d = dir(&udid);
        let m = fs::symlink_metadata(&d).unwrap();
        assert_eq!(m.mode() & 0o777, 0o700);
        assert!(d.join("on").is_file());
        // 앞선 누름 · 먼 자리의 보고는 아니에요
        fs::write(
            d.join("touch-1-1.json"),
            r#"{"at":500,"x":0.5,"y":0.5,"id":"old"}"#,
        )
        .unwrap();
        fs::write(
            d.join("touch-1-2.json"),
            r#"{"at":1500,"x":0.9,"y":0.9,"id":"far"}"#,
        )
        .unwrap();
        assert_eq!(
            wait(&udid, 1000.0, 0.5, 0.5, Duration::from_millis(30)),
            None
        );
        let w = d.clone();
        let th = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40));
            fs::write(w.join("touch-1-3.json.tmp"), "{").unwrap();
            fs::write(
                w.join("touch-1-3.json"),
                r#"{"at":1200,"x":0.52,"y":0.49,"id":"hit"}"#,
            )
            .unwrap();
        });
        let t = wait(&udid, 1000.0, 0.5, 0.5, Duration::from_secs(2)).unwrap();
        th.join().unwrap();
        assert_eq!(t.id.as_deref(), Some("hit"));
        // 본 것과 오래된 것은 지우고, 뒤의 것(먼 자리, 1500)은 남겨요
        assert!(!d.join("touch-1-1.json").exists());
        assert!(!d.join("touch-1-3.json").exists());
        assert!(d.join("touch-1-2.json").exists());
        disable(&udid);
        assert!(!d.join("on").exists());
        assert!(!d.join("touch-1-2.json").exists());
        let _ = fs::remove_dir_all(&d);
        // 이상한 기기 이름은 받지 않아요
        assert!(!enable("../etc"));
    }
}
