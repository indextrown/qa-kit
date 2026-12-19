//! 터미널 `qakit ui`가 QA Kit 앱을 그 작업공간 창으로 여는 길 (R13, Q6).
//!
//! 브라우저 화면과 HTTP 서버는 없어요(D-8). `qakit ui`는 작업공간과 전역 옵션을 확인하고, 옵션을
//! 열기 요청 파일(`~/.qakit/app-open/<경로 SHA-1>.json`)에 남긴 뒤 `open -a <앱> <작업공간>`으로 앱에 넘겨요.
//! 앱이 이미 켜져 있으면 `open`이 인자를 넘기지 못해서, 옵션은 파일로 건네요. 앱은 그 작업공간을 열 때
//! 요청 파일을 읽고 지워요([`take_request`]).

use std::path::{Path, PathBuf};

use crate::base::{self, BuildMode, Fail, Overrides, Result};
use crate::py::Json;

pub const APP_NAME: &str = "QA Kit";
pub const BUNDLE_ID: &str = "io.github.indextrown.qakit";
pub const RELEASES_URL: &str = "https://github.com/indextrown/qa-kit/releases/latest";

/// 앱이 열기 요청을 믿는 시간 (초). 그보다 오래된 요청은 버려요.
pub const REQUEST_MAX_AGE: f64 = 120.0;

/// `qakit ui`가 앱에 넘기는 작업공간과 전역 옵션.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpenRequest {
    pub root: PathBuf,
    pub build: Option<BuildMode>,
    /// 고른 실기기 UDID (`--device`를 터미널에서 이미 골랐어요).
    pub device: Option<String>,
    /// `--slim`(true) · `--no-slim`(false) · 안 줌(None)
    pub slim: Option<bool>,
    /// `--secrets` 절대 경로
    pub secrets: Option<String>,
    /// `--app` 프로젝트 절대 경로
    pub app: Option<String>,
    /// 만든 시각 (unix 초)
    pub at: f64,
}

impl OpenRequest {
    pub fn to_json(&self) -> Json {
        Json::from_pairs([
            ("root", Json::str(self.root.display().to_string())),
            (
                "build",
                Json::opt_str(self.build.map(|b| b.as_str().to_string())),
            ),
            ("device", Json::opt_str(self.device.clone())),
            ("slim", self.slim.map(Json::Bool).unwrap_or(Json::Null)),
            ("secrets", Json::opt_str(self.secrets.clone())),
            ("app", Json::opt_str(self.app.clone())),
            ("at", Json::Float(self.at)),
        ])
    }

    pub fn from_json(v: &Json) -> Option<OpenRequest> {
        let s = |k: &str| v.get_str(k).map(String::from);
        Some(OpenRequest {
            root: PathBuf::from(v.get_str("root")?),
            build: match v.get_str("build") {
                Some("release") => Some(BuildMode::Release),
                Some("debug") => Some(BuildMode::Debug),
                _ => None,
            },
            device: s("device"),
            slim: match v.get("slim") {
                Some(Json::Bool(b)) => Some(*b),
                _ => None,
            },
            secrets: s("secrets"),
            app: s("app"),
            at: match v.get("at") {
                Some(Json::Float(f)) => *f,
                Some(Json::Int(i)) => i.parse().unwrap_or(0.0),
                _ => 0.0,
            },
        })
    }

    /// 창이 작업공간을 읽을 때 쓸 전역 옵션.
    pub fn overrides(&self) -> Overrides {
        Overrides {
            secrets: self.secrets.clone(),
            app: self.app.clone(),
            build: self.build,
            device: self.device.clone(),
            slim: self.slim,
        }
    }
}

pub fn requests_dir() -> PathBuf {
    base::home_dir().join(".qakit").join("app-open")
}

fn request_file(root: &Path) -> PathBuf {
    let key = crate::ui_data::sha1_hex(root.display().to_string().as_bytes());
    requests_dir().join(format!("{key}.json"))
}

pub fn write_request(req: &OpenRequest) -> std::io::Result<PathBuf> {
    let f = request_file(&req.root);
    std::fs::create_dir_all(requests_dir())?;
    std::fs::write(&f, req.to_json().dumps(Some(1)))?;
    Ok(f)
}

/// 이 작업공간의 열기 요청을 읽고 지워요. 없거나 `max_age`초보다 오래됐으면 `None`이에요.
pub fn take_request(root: &Path, max_age: f64) -> Option<OpenRequest> {
    let f = request_file(root);
    let text = std::fs::read_to_string(&f).ok()?;
    let _ = std::fs::remove_file(&f);
    let req = OpenRequest::from_json(&Json::loads(&text)?)?;
    (base::unix_now() - req.at <= max_age && req.root == root).then_some(req)
}

/// 설치된 QA Kit 앱. `QAKIT_APP`을 주면 그 경로만 봐요(개발 · 테스트).
/// 아니면 이 qakit이 든 앱 번들, 저장소에서 만든 `dist/QA Kit.app`, `/Applications`, `~/Applications` 순이에요.
pub fn find_app() -> Option<PathBuf> {
    if let Some(env) = std::env::var_os("QAKIT_APP").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(env);
        return p.is_dir().then_some(p);
    }
    let kit = base::kit_dir();
    let bundle = kit
        .ancestors()
        .find(|d| d.extension().is_some_and(|e| e == "app"))
        .map(Path::to_path_buf);
    let name = format!("{APP_NAME}.app");
    bundle
        .into_iter()
        .chain([
            kit.join("dist").join(&name),
            PathBuf::from("/Applications").join(&name),
            base::home_dir().join("Applications").join(&name),
        ])
        .find(|p| p.join("Contents").join("Info.plist").is_file())
}

/// `qakit ui`: 작업공간과 전역 옵션을 확인하고 QA Kit 앱 창으로 열어요. 앱이 없으면 설치 안내와 종료 코드 1이에요.
pub fn cmd_ui(explicit: Option<&str>, no_open: bool, port: i64) -> Result<()> {
    let o = base::overrides();
    let cwd = std::env::current_dir().unwrap_or_default();
    // 슬림 시뮬레이터 만들기 · 기기 고르기는 앱 창이 해요. 여기서는 작업공간과 경로만 확인해요.
    let ws = base::find_workspace_with(
        explicit,
        &cwd,
        &Overrides {
            device: None,
            slim: Some(false),
            ..o.clone()
        },
    )?;
    let Some(app) = find_app() else {
        return Err(Fail::new(format!("{APP_NAME} 앱이 없습니다.")).hint(format!(
            "{RELEASES_URL} 에서 QA-Kit-<버전>.dmg를 받아 {APP_NAME}을 Applications로 옮긴 뒤 다시 실행하세요."
        )));
    };
    if no_open || port != 0 {
        base::info("ℹ️  --port · --no-open은 쓰지 않습니다 (브라우저 화면 없이 앱 창으로 엽니다)");
    }
    // `--device`는 터미널에서 골라야 방향키 목록이 떠요. 앱에는 고른 UDID만 넘겨요.
    let device = match o.device.as_deref().filter(|d| !d.is_empty()) {
        Some(arg) => crate::device::choose_device(&ws, arg)?.map(|d| d.udid),
        None => None,
    };
    let req = OpenRequest {
        root: ws.root.clone(),
        build: o.build,
        device,
        slim: o.slim,
        secrets: o
            .secrets
            .as_ref()
            .and(ws.secrets_path.as_ref())
            .map(|p| p.display().to_string()),
        app: ws
            .project
            .as_ref()
            .filter(|_| ws.app_override)
            .map(|p| p.display().to_string()),
        at: base::unix_now(),
    };
    write_request(&req).map_err(|e| Fail::new(format!("열기 요청을 쓰지 못했습니다: {e}")))?;
    let root = ws.root.display().to_string();
    let app_text = app.display().to_string();
    let out = base::run(
        &["open", "-a", &app_text, &root],
        base::RunOptions {
            check: false,
            capture: true,
            cwd: None,
            env: None,
            timeout: Some(std::time::Duration::from_secs(30)),
        },
    )?;
    if out.code != 0 {
        return Err(Fail::new(format!(
            "{APP_NAME} 앱을 열지 못했습니다: {}",
            crate::py::strip(&out.stdout)
        )));
    }
    println!("{APP_NAME} 앱에서 엽니다: {root}");
    Ok(())
}

/// 시뮬레이터 화면 앱: Xcode 27+는 Device Hub, 이전은 Simulator. 없으면 `None` (`simulator_viewer_app`).
pub fn simulator_viewer_app() -> Option<PathBuf> {
    let out = base::run(&["xcode-select", "-p"], base::RunOptions::unchecked())
        .map(|r| crate::py::strip(&r.stdout).to_string())
        .unwrap_or_default();
    let dev = PathBuf::from(if out.is_empty() {
        "/Applications/Xcode.app/Contents/Developer".to_string()
    } else {
        out
    });
    let parent = dev.parent().map(Path::to_path_buf).unwrap_or_default();
    [
        parent.join("Applications").join("DeviceHub.app"),
        dev.join("Applications").join("Simulator.app"),
    ]
    .into_iter()
    .find(|p| p.exists())
}

/// `qakit show`: 시뮬레이터 화면을 띄우고 대상 앱을 실행해요 (로그인 등 사람이 직접 만질 때).
pub fn cmd_show(explicit: Option<&str>, no_launch: bool) -> Result<()> {
    let mut ws = base::find_workspace(explicit)?;
    if ws.device.is_some() {
        return Err(Fail::new(
            "qakit show는 시뮬레이터용입니다. 실기기는 기기 화면을 직접 보세요.",
        ));
    }
    let udid = crate::device::ensure_booted(&mut ws)?;
    match simulator_viewer_app() {
        Some(viewer) => {
            let viewer_s = viewer.display().to_string();
            let _ = base::run(
                &["open", &viewer_s, "--args", "-CurrentDeviceUDID", &udid],
                base::RunOptions::unchecked(),
            );
            let stem = viewer
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            base::ok(&format!("{stem} 열림 → {}", ws.simulator));
        }
        None => base::warn(
            "시뮬레이터 화면 앱(Device Hub / Simulator)을 찾지 못했습니다. Xcode 설치를 확인하세요",
        ),
    }
    if no_launch {
        return Ok(());
    }
    let bundle = ws.bundle_id.py_str();
    if !crate::device::app_installed(&udid, &bundle, None)? {
        return Err(
            Fail::new(format!("시뮬레이터에 {bundle}가 설치되어 있지 않습니다."))
                .hint("qakit build-app"),
        );
    }
    let r = base::run(
        &["xcrun", "simctl", "launch", &udid, &bundle],
        base::RunOptions::unchecked(),
    )?;
    if r.code == 0 {
        base::ok(&format!("{bundle} 실행"));
    } else {
        let text = crate::py::strip(&r.stdout);
        let n = text.chars().count();
        let tail: String = text.chars().skip(n.saturating_sub(200)).collect();
        base::warn(&format!("앱을 실행하지 못했습니다: {tail}"));
    }
    base::info("상주 실행기나 테스트가 도는 동안에는 화면을 만지지 마세요 (입력이 섞임)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_round_trip() {
        let req = OpenRequest {
            root: PathBuf::from("/tmp/ws"),
            build: Some(BuildMode::Release),
            device: Some("00008110-ABC".into()),
            slim: Some(false),
            secrets: None,
            app: Some("/tmp/app/App.xcodeproj".into()),
            at: 1_800_000_000.5,
        };
        let back = OpenRequest::from_json(&Json::loads(&req.to_json().dumps(None)).unwrap());
        assert_eq!(back, Some(req.clone()));
        let o = req.overrides();
        assert_eq!(o.build, Some(BuildMode::Release));
        assert_eq!(o.slim, Some(false));
        assert_eq!(o.device.as_deref(), Some("00008110-ABC"));
    }
}
