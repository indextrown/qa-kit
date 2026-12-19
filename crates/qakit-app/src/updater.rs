//! 새 버전 확인 · 업데이트 (R23, Swift `Updater.swift`): GitHub 최신 릴리스의 DMG를 받아 앱을 바꾸고 다시 켜요.
//!
//! 앱이 직접 받은 파일에는 격리 속성이 붙지 않아 "처음 열 때 허용"이 다시 필요 없어요.
//! HTTP 크레이트 없이 macOS 기본 `curl`로 받아요.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use gpui::App;
use serde_json::Value;

use crate::kit;
use crate::state::model;

pub const REPO: &str = "indextrown/qa-kit";

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading(f32),
    Installing,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub page: String,
    pub dmg: Option<String>,
    pub dmg_size: u64,
}

#[derive(Debug)]
pub struct Updater {
    pub phase: Phase,
    pub latest: Option<Release>,
    /// 받아 둔 새 앱. 앱이 실제로 끝날 때 바꾸는 셸을 띄워요.
    pub pending: Option<PathBuf>,
}

impl Default for Updater {
    fn default() -> Self {
        Updater {
            phase: Phase::Idle,
            latest: None,
            pending: None,
        }
    }
}

impl Updater {
    pub fn has_update(&self) -> bool {
        self.latest
            .as_ref()
            .is_some_and(|r| newer(&r.version, &kit::version()))
    }

    pub fn status(&self) -> String {
        let current = kit::version();
        match &self.phase {
            Phase::Idle => format!("qakit {current}"),
            Phase::Checking => "확인하는 중…".into(),
            Phase::UpToDate => format!("최신입니다 ({current})"),
            Phase::Available => format!(
                "새 버전 {} — 지금 {current}",
                self.latest
                    .as_ref()
                    .map(|r| r.version.as_str())
                    .unwrap_or("")
            ),
            Phase::Downloading(f) => format!("내려받는 중… {}%", (f * 100.0) as i32),
            Phase::Installing => "바꾸는 중… 앱이 다시 켜집니다".into(),
            Phase::Failed(e) => e.clone(),
        }
    }
}

/// 점으로 나눈 숫자 비교 (`0.70.1` > `0.70.0`).
pub fn newer(a: &str, than: &str) -> bool {
    let parse = |s: &str| -> Vec<i64> { s.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    let (pa, pb) = (parse(a), parse(than));
    for i in 0..pa.len().max(pb.len()) {
        let (x, y) = (
            pa.get(i).copied().unwrap_or(0),
            pb.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x > y;
        }
    }
    false
}

/// GitHub `releases/latest` 응답.
pub fn parse_release(text: &str) -> Option<Release> {
    let v: Value = serde_json::from_str(text).ok()?;
    let tag = v.get("tag_name")?.as_str()?;
    let dmg = v.get("assets").and_then(Value::as_array).and_then(|a| {
        a.iter().find(|x| {
            x.get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| n.ends_with(".dmg"))
        })
    });
    Some(Release {
        version: tag.strip_prefix('v').unwrap_or(tag).to_string(),
        page: v.get("html_url")?.as_str()?.to_string(),
        dmg: dmg
            .and_then(|d| d.get("browser_download_url"))
            .and_then(Value::as_str)
            .map(String::from),
        dmg_size: dmg
            .and_then(|d| d.get("size"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
    })
}

/// 저장소에서 켠 개발용 앱(`cargo run`, 저장소 안 `dist/`)이나 쓸 수 없는 곳의 앱은 바꾸지 않아요.
pub fn can_install() -> bool {
    let Some(app) = kit::app_bundle() else {
        return false;
    };
    let Some(parent) = app.parent() else {
        return false;
    };
    if parent
        .parent()
        .is_some_and(|repo| repo.join(".git").exists())
    {
        return false;
    }
    writable(parent)
}

fn writable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: 널로 끝나는 경로를 넘기고 결과 코드만 읽어요.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

fn run(exe: &str, args: &[&str]) -> (String, i32) {
    match Command::new(exe).args(args).stdin(Stdio::null()).output() {
        Ok(o) => {
            let mut t = String::from_utf8_lossy(&o.stdout).into_owned();
            t.push_str(&String::from_utf8_lossy(&o.stderr));
            (t, o.status.code().unwrap_or(-1))
        }
        Err(e) => (e.to_string(), -1),
    }
}

fn tail(text: &str, n: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars[chars.len().saturating_sub(n)..].iter().collect()
}

fn set_phase(cx: &mut App, phase: Phase) {
    model(cx).update(cx, |m, cx| {
        m.updater.phase = phase;
        cx.notify();
    });
}

/// 켤 때: 하루에 한 번만 (GitHub API는 로그인 없이 시간당 60번).
pub fn check_if_due(cx: &mut App) {
    let s = model(cx).read(cx).settings.clone();
    if !s.update_auto_check {
        return;
    }
    if let Some(last) = s.update_last_checked {
        if qakit_core::base::unix_now() - last < 20.0 * 3600.0 {
            return;
        }
    }
    check(cx);
}

pub fn check(cx: &mut App) {
    if matches!(
        model(cx).read(cx).updater.phase,
        Phase::Downloading(_) | Phase::Installing | Phase::Checking
    ) {
        return;
    }
    set_phase(cx, Phase::Checking);
    let task = cx.background_executor().spawn(async move {
        run(
            "/usr/bin/curl",
            &[
                "-fsSL",
                "--max-time",
                "15",
                "-H",
                "Accept: application/vnd.github+json",
                "-H",
                "User-Agent: qakit-mac-app",
                &format!("https://api.github.com/repos/{REPO}/releases/latest"),
            ],
        )
    });
    cx.spawn(async move |cx| {
        let (out, code) = task.await;
        cx.update(|cx| {
            model(cx).update(cx, |m, cx| {
                m.settings.update_last_checked = Some(qakit_core::base::unix_now());
                m.settings.save();
                match parse_release(&out).filter(|_| code == 0) {
                    Some(rel) => {
                        m.updater.latest = Some(rel);
                        m.updater.phase = if m.updater.has_update() {
                            Phase::Available
                        } else {
                            Phase::UpToDate
                        };
                    }
                    None => {
                        m.updater.phase = Phase::Failed(format!(
                            "릴리스 정보를 읽지 못했습니다 ({})",
                            tail(qakit_core::py::strip(&out), 200)
                        ))
                    }
                }
                cx.notify();
            })
        });
    })
    .detach();
}

pub fn open_release_page(cx: &mut App) {
    let page = model(cx)
        .read(cx)
        .updater
        .latest
        .as_ref()
        .map(|r| r.page.clone())
        .unwrap_or_else(|| format!("https://github.com/{REPO}/releases/latest"));
    cx.open_url(&page);
}

/// 받기 → 붙이기 → 꺼내기 → 확인 → 끌 때 바꾸고 다시 켜기.
pub fn install(cx: &mut App) {
    let rel = model(cx).read(cx).updater.latest.clone();
    let Some((rel, url)) = rel.and_then(|r| r.dmg.clone().map(|u| (r, u))) else {
        return open_release_page(cx);
    };
    if !can_install() {
        return open_release_page(cx);
    }
    let dmg = std::env::temp_dir().join(format!("QA-Kit-{}.dmg", rel.version));
    let _ = std::fs::remove_file(&dmg);
    let child = Command::new("/usr/bin/curl")
        .args(["-fsSL", "-o"])
        .arg(&dmg)
        .arg(&url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return set_phase(cx, Phase::Failed(format!("내려받지 못했습니다: {e}"))),
    };
    set_phase(cx, Phase::Downloading(0.0));
    cx.spawn(async move |cx| {
        let ok = loop {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            match child.try_wait() {
                Ok(Some(status)) => break status.success(),
                Ok(None) => {
                    let got = std::fs::metadata(&dmg).map(|m| m.len()).unwrap_or(0);
                    let f = if rel.dmg_size > 0 {
                        (got as f32 / rel.dmg_size as f32).min(1.0)
                    } else {
                        0.0
                    };
                    cx.update(|cx| set_phase(cx, Phase::Downloading(f)));
                }
                Err(_) => break false,
            }
        };
        if !ok {
            cx.update(|cx| set_phase(cx, Phase::Failed("내려받지 못했습니다".into())));
            return;
        }
        cx.update(|cx| set_phase(cx, Phase::Installing));
        let version = rel.version.clone();
        let result = cx
            .background_executor()
            .spawn(async move { prepare(&dmg, &version) })
            .await;
        cx.update(|cx| match result {
            Ok(new_app) => {
                model(cx).update(cx, |m, cx| {
                    m.updater.pending = Some(new_app);
                    cx.notify();
                });
                cx.dispatch_action(&crate::Quit);
                // 끄기를 취소했으면(도는 작업이 있어서) 다음에 끌 때 바꿔요.
                cx.spawn(async move |cx| {
                    cx.background_executor().timer(Duration::from_secs(15)).await;
                    cx.update(|cx| {
                        let m = model(cx);
                        if m.read(cx).updater.pending.is_some() {
                            let v = m
                                .read(cx)
                                .updater
                                .latest
                                .as_ref()
                                .map(|r| r.version.clone())
                                .unwrap_or_else(|| "새 버전".into());
                            set_phase(cx, Phase::Failed(format!(
                                "끄기를 취소해서 아직 바꾸지 않았습니다. 앱을 끄면 {v}으로 바뀌고 다시 켜집니다."
                            )));
                        }
                    });
                })
                .detach();
            }
            Err(e) => set_phase(cx, Phase::Failed(e)),
        });
    })
    .detach();
}

/// DMG를 붙여 앱을 임시 폴더로 꺼내고, 같은 앱(번들 ID · 버전 · 서명)인지 확인해요.
fn prepare(dmg: &Path, version: &str) -> Result<PathBuf, String> {
    let tmp = std::env::temp_dir();
    let mount = tmp.join(format!("qakit-update-mnt-{}", std::process::id()));
    let dmg_text = dmg.display().to_string();
    let mount_text = mount.display().to_string();
    let (out, code) = run(
        "/usr/bin/hdiutil",
        &[
            "attach",
            "-nobrowse",
            "-readonly",
            "-noautoopen",
            "-mountpoint",
            &mount_text,
            &dmg_text,
        ],
    );
    let _ = std::fs::remove_file(dmg);
    if code != 0 {
        return Err(format!("DMG를 열지 못했습니다\n{}", tail(&out, 500)));
    }
    let result = (|| {
        let src = mount.join("QA Kit.app");
        let stage = tmp.join(format!("qakit-update-{version}"));
        let _ = std::fs::remove_dir_all(&stage);
        let _ = std::fs::create_dir_all(&stage);
        let dst = stage.join("QA Kit.app");
        let (cp, cp_code) = run(
            "/usr/bin/ditto",
            &[&src.display().to_string(), &dst.display().to_string()],
        );
        if cp_code != 0 {
            return Err(format!("앱을 꺼내지 못했습니다\n{}", tail(&cp, 500)));
        }
        let plist = dst.join("Contents/Info.plist").display().to_string();
        let key = |k: &str| {
            let (v, c) = run(
                "/usr/bin/plutil",
                &["-extract", k, "raw", "-o", "-", &plist],
            );
            (c == 0).then(|| v.trim().to_string())
        };
        if key("CFBundleIdentifier").as_deref() != Some(qakit_core::app_open::BUNDLE_ID)
            || key("CFBundleShortVersionString").as_deref() != Some(version)
        {
            return Err(format!("받은 앱이 QA Kit {version}이 아닙니다"));
        }
        let dst_text = dst.display().to_string();
        let (v, v_code) = run("/usr/bin/codesign", &["--verify", "--strict", &dst_text]);
        if v_code != 0 {
            return Err(format!("받은 앱의 서명이 맞지 않습니다\n{}", tail(&v, 500)));
        }
        // 지금 앱이 Developer ID로 서명돼 있으면 새 앱도 같은 팀이어야 해요.
        let team = |p: &str| {
            run("/usr/bin/codesign", &["-dv", p])
                .0
                .lines()
                .find(|l| l.starts_with("TeamIdentifier="))
                .map(String::from)
        };
        if let Some(mine) = kit::app_bundle().and_then(|a| team(&a.display().to_string())) {
            if mine != "TeamIdentifier=not set" && team(&dst_text).as_deref() != Some(&mine) {
                return Err("받은 앱의 서명 팀이 다릅니다".into());
            }
        }
        Ok(dst)
    })();
    let _ = run("/usr/bin/hdiutil", &["detach", "-quiet", &mount_text]);
    result
}

/// 앱이 끝나기를 기다렸다가 바꾸고 다시 켜는 셸. 옛 앱은 옆에 두었다가 새 앱이 자리 잡으면 지워요(실패하면 되돌림).
pub fn launch_pending_swap(new_app: &Path) {
    let Some(app) = kit::app_bundle() else {
        return;
    };
    let script = format!(
        r#"pid={pid}; n=0
while kill -0 $pid 2>/dev/null; do sleep 0.3; n=$((n+1)); [ $n -gt 200 ] && exit 1; done
old="$1.old-$$"
mv "$1" "$old" || exit 1
if /usr/bin/ditto "$2" "$1"; then rm -rf "$old" "$(dirname "$2")"; else rm -rf "$1"; mv "$old" "$1"; fi
/usr/bin/open "$1"
"#,
        pid = std::process::id()
    );
    let _ = Command::new("/bin/sh")
        .args(["-c", &script, "qakit-update"])
        .arg(app)
        .arg(new_app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_compare() {
        assert!(newer("0.70.0", "0.69.9"));
        assert!(newer("1.0", "0.99.99"));
        assert!(newer("0.70.1", "0.70"));
        assert!(!newer("0.70.0", "0.70"));
        assert!(!newer("0.69.0", "0.70.0"));
        assert!(!newer("dev", "0.1.0"));
    }

    #[test]
    fn release_json() {
        let r = parse_release(
            r#"{"tag_name":"v0.70.0","html_url":"https://github.com/x/y/releases/tag/v0.70.0","assets":[
                {"name":"notes.txt","browser_download_url":"https://e/notes.txt","size":3},
                {"name":"QA-Kit-0.70.0.dmg","browser_download_url":"https://e/QA-Kit-0.70.0.dmg","size":1234}]}"#,
        )
        .unwrap();
        assert_eq!(r.version, "0.70.0");
        assert_eq!(r.dmg.as_deref(), Some("https://e/QA-Kit-0.70.0.dmg"));
        assert_eq!(r.dmg_size, 1234);
        assert!(parse_release(r#"{"message":"rate limited"}"#).is_none());
    }
}
