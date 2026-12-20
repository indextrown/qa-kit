//! 시뮬레이터 · 슬림 시뮬레이터 · 실기기 (`lib/qakit/10_device.py`, `00_base.py`의 슬림 선택, R7).
//!
//! 실기기 실행기 빌드(`ensure_device_runner`)는 빌드 모듈과 함께 4단계에서 옮겨요.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value as JsonValue;

use crate::base::{self, Fail, Overrides, Result, RunError, RunOptions, Workspace};
use crate::py::{self, Json};

pub const SLIM_SUFFIX: &str = " (qakit slim)";
/// 만드는 동안의 이름. 끊겨도 슬림 시뮬레이터로 쓰이지 않게 해요.
pub const SLIM_TEMP_SUFFIX: &str = " (qakit slim 만드는 중)";
/// SimSlim 설정이 재부팅 뒤에도 남는 첫 런타임(README).
pub const SLIM_MIN_IOS: (i64, i64) = (18, 5);
pub const SIMSLIM_INSTALL: &str = "brew install mobai-app/tap/simslim";
pub const DEVICE_AUTOID_PATH: &str = "@executable_path/Frameworks/QAAutoID.dylib";

fn is_udid(text: &str) -> bool {
    let groups: Vec<&str> = text.split('-').collect();
    let lens = [8, 4, 4, 4, 12];
    groups.len() == 5
        && groups
            .iter()
            .zip(lens)
            .all(|(g, n)| g.len() == n && g.chars().all(|c| c.is_ascii_hexdigit()))
}

// ─────────────────────────────── 시뮬레이터 ───────────────────────────────

/// 찾은 시뮬레이터 하나.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimInfo {
    pub udid: String,
    pub name: String,
    pub state: String,
    pub device_type: Option<String>,
    pub runtime: String,
}

fn str_of(v: &JsonValue) -> String {
    match v {
        JsonValue::String(s) => s.clone(),
        other => Json::from_serde(other).py_str(),
    }
}

/// `simctl list devices available -j`에서 iOS 기기를 udid(먼저) · 이름(가장 최신 iOS)으로 찾아요.
fn find_sim(
    name_or_udid: &str,
    timeout: Option<Duration>,
) -> std::result::Result<Option<SimInfo>, RunError> {
    let out = base::run(
        &["xcrun", "simctl", "list", "devices", "available", "-j"],
        RunOptions {
            timeout,
            ..RunOptions::checked()
        },
    )?;
    let data: JsonValue = serde_json::from_str(&out.stdout)
        .map_err(|e| RunError::Failed(Fail::new(format!("simctl 목록을 읽지 못했습니다: {e}"))))?;
    let mut candidates: Vec<SimInfo> = Vec::new();
    if let Some(runtimes) = data.get("devices").and_then(JsonValue::as_object) {
        for (runtime, devices) in runtimes {
            if !runtime.contains("iOS") {
                continue;
            }
            for d in devices.as_array().into_iter().flatten() {
                let found = SimInfo {
                    udid: str_of(&d["udid"]),
                    name: str_of(&d["name"]),
                    state: str_of(&d["state"]),
                    device_type: d
                        .get("deviceTypeIdentifier")
                        .and_then(|v| v.as_str())
                        .map(String::from),
                    runtime: runtime.clone(),
                };
                if found.udid == name_or_udid {
                    return Ok(Some(found));
                }
                if found.name == name_or_udid {
                    candidates.push(found);
                }
            }
        }
    }
    candidates.sort_by(|a, b| a.runtime.cmp(&b.runtime)); // 가장 최신 iOS가 마지막
    Ok(candidates.pop())
}

/// `simulator_udid` → `(udid, state)`. 없으면 `None`이에요.
pub fn simulator_udid(
    name_or_udid: &str,
    timeout: Option<Duration>,
) -> std::result::Result<Option<(String, String)>, RunError> {
    Ok(find_sim(name_or_udid, timeout)?.map(|s| (s.udid, s.state)))
}

/// `simulator_info`: 같은 규칙으로 찾은 기기.
pub fn simulator_info(
    name_or_udid: &str,
    timeout: Option<Duration>,
) -> std::result::Result<Option<SimInfo>, RunError> {
    find_sim(name_or_udid, timeout)
}

/// `com.apple.CoreSimulator.SimRuntime.iOS-26-5` → `(26, 5)`. 모르면 `(0, 0)`이에요.
pub fn ios_runtime_version(runtime: &str) -> (i64, i64) {
    let re = py::re_static(r"iOS-(\d+)-(\d+)", "");
    re.captures(runtime)
        .and_then(|m| Some((m[1].parse().ok()?, m[2].parse().ok()?)))
        .unwrap_or((0, 0))
}

/// 작업공간이 슬림 시뮬레이터 이름과 따로 된 설치 기록을 쓰게 해요 (`use_slim_simulator`).
/// 만들기는 처음 부팅할 때([`ensure_slim_simulator`])예요.
pub fn use_slim_simulator(ws: &mut Workspace, o: &Overrides) -> Result<()> {
    if ws.platform == "android" {
        return Err(Fail::new("--slim은 iOS 시뮬레이터 전용입니다.")
            .hint("안드로이드 작업공간에서는 --slim을 빼고 실행하세요."));
    }
    if o.device.as_deref().is_some_and(|d| !d.is_empty()) {
        // 실기기 목록을 띄우기 전에 멈춰요.
        return Err(
            Fail::new("--slim은 시뮬레이터에서만 씁니다. --device와 함께 쓸 수 없습니다.")
                .hint("--slim과 --device 중 하나를 빼세요."),
        );
    }
    let mut name = ws.simulator.clone();
    if is_udid(&name) {
        // qakit.yml에 udid를 적었으면 그 기기의 이름으로
        if let Some(stock) = simulator_info(&name, None)? {
            name = stock.name;
        }
    }
    ws.slim = true;
    ws.slim_explicit = o.slim == Some(true);
    ws.stock_simulator = ws.simulator.clone();
    ws.simulator = name + SLIM_SUFFIX;
    ws.state_name.push_str("-slim");
    Ok(())
}

/// 기본(슬림)으로 열었는데 슬림 시뮬레이터를 쓸 수 없을 때 기본 시뮬레이터로 되돌려요(`--slim`을 직접 줬으면 멈춤).
pub fn use_stock_simulator(ws: &mut Workspace, reason: (&str, &str)) -> Result<()> {
    if ws.slim_explicit {
        return Err(Fail::new(reason.0).hint(reason.1));
    }
    base::warn(&format!(
        "{} → 기본 시뮬레이터로 실행합니다\n   → {}",
        reason.0, reason.1
    ));
    ws.slim = false;
    ws.simulator = ws.stock_simulator.clone();
    if let Some(stripped) = ws.state_name.strip_suffix("-slim") {
        ws.state_name = stripped.to_string();
    }
    Ok(())
}

fn not_found(name: &str) -> Fail {
    Fail::new(format!("시뮬레이터 '{name}'를 찾지 못했습니다.")).hint(
        "xcrun simctl list devices available 로 이름을 확인하고 qakit.yml의 simulator를 고치세요.",
    )
}

/// 파일 잠금 (`fcntl.flock`). 버리면 풀려요.
struct FileLock {
    file: File,
}

impl FileLock {
    fn open(path: &Path) -> std::io::Result<File> {
        OpenOptions::new()
            .read(true)
            .append(true)
            .create(true)
            .open(path)
    }

    fn lock(file: File) -> FileLock {
        // SAFETY: 열린 파일 기술자에 flock만 걸어요.
        unsafe {
            libc::flock(file.as_raw_fd(), libc::LOCK_EX);
        }
        FileLock { file }
    }

    fn try_lock(file: File) -> std::result::Result<FileLock, File> {
        // SAFETY: 열린 파일 기술자에 flock만 걸어요.
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc == 0 {
            Ok(FileLock { file })
        } else {
            Err(file)
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // SAFETY: 이 파일에 건 잠금을 풀어요.
        unsafe {
            libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
        }
    }
}

fn locks_dir() -> PathBuf {
    base::home_dir().join(".qakit").join("locks")
}

/// 슬림 시뮬레이터가 없으면 기본 시뮬레이터와 같은 기기 종류 · 런타임으로 만들고 SimSlim을 적용해요 → `(udid, state)`.
/// 임시 이름으로 만들고 `simslim on`이 성공해야 진짜 이름으로 바꿔요. 중간에 끊겨도 슬림이 아닌 기기를 슬림으로
/// 쓰지 않게요. 기본 시뮬레이터는 부팅하거나 바꾸지 않아요. 두 실행이 동시에 와도 파일 잠금으로 하나만 만들어요.
pub fn ensure_slim_simulator(ws: &mut Workspace) -> Result<Option<(String, String)>> {
    if base::which("simslim").is_none() {
        use_stock_simulator(
            ws,
            (
                "슬림 시뮬레이터에는 SimSlim(simslim 명령)이 필요합니다.",
                &format!("{SIMSLIM_INSTALL}  (또는 --no-slim으로 실행)"),
            ),
        )?;
        return Ok(simulator_udid(&ws.simulator, None)?);
    }
    let Some(stock) = simulator_info(&ws.stock_simulator, None)? else {
        return Err(not_found(&ws.stock_simulator));
    };
    let version = ios_runtime_version(&stock.runtime);
    if version < SLIM_MIN_IOS {
        use_stock_simulator(
            ws,
            (
                &format!(
                    "슬림 시뮬레이터는 iOS 18.5 이상에서만 씁니다 (지금 iOS {}.{}).",
                    version.0, version.1
                ),
                "그보다 낮으면 재부팅할 때 슬림 설정이 풀립니다. 새 iOS 런타임을 설치하거나 --no-slim으로 실행하세요.",
            ),
        )?;
        return Ok(simulator_udid(&ws.simulator, None)?);
    }
    let dir = locks_dir();
    std::fs::create_dir_all(&dir).map_err(|e| Fail::new(e.to_string()))?;
    let file =
        FileLock::open(&dir.join("slim-create.lock")).map_err(|e| Fail::new(e.to_string()))?;
    let _lock = FileLock::lock(file);
    if let Some(found) = simulator_udid(&ws.simulator, None)? {
        return Ok(Some(found)); // 기다리는 동안 다른 실행이 만들었어요
    }
    let base_name = ws.simulator[..ws.simulator.len() - SLIM_SUFFIX.len()].to_string();
    let temp = base_name + SLIM_TEMP_SUFFIX;
    for _ in 0..20 {
        // 지난번에 만들다 끊긴 것
        let Some((left, _)) = simulator_udid(&temp, None)? else {
            break;
        };
        let _ = base::run(
            &["xcrun", "simctl", "delete", &left],
            RunOptions::unchecked(),
        );
    }
    let short_runtime = stock.runtime.rsplit('.').next().unwrap_or("");
    base::info(&format!(
        "슬림 시뮬레이터 만드는 중 (처음 한 번, 1~2분): {} ← {} · {short_runtime}",
        ws.simulator, stock.name
    ));
    let device_type = stock.device_type.clone().unwrap_or_else(|| "None".into());
    let created = base::run(
        &[
            "xcrun",
            "simctl",
            "create",
            &temp,
            &device_type,
            &stock.runtime,
        ],
        RunOptions::checked(),
    )?;
    let new = py::strip(
        py::splitlines(py::strip(&created.stdout))
            .last()
            .copied()
            .unwrap_or(""),
    )
    .to_string();
    let r = base::run(&["simslim", "on", &new], RunOptions::unchecked())?;
    if r.code != 0 {
        let _ = base::run(
            &["xcrun", "simctl", "delete", &new],
            RunOptions::unchecked(),
        );
        let tail: String = {
            let chars: Vec<char> = r.stdout.chars().collect();
            chars[chars.len().saturating_sub(2000)..].iter().collect()
        };
        return Err(Fail::new(format!(
            "SimSlim 적용 실패 ({}) → 만든 시뮬레이터를 지웠습니다.\n{tail}",
            r.code
        ))
        .hint("simslim on을 직접 돌려 원인을 보거나 --no-slim으로 실행하세요."));
    }
    base::run(
        &["xcrun", "simctl", "rename", &new, &ws.simulator],
        RunOptions::checked(),
    )?;
    if let Ok(entries) = std::fs::read_dir(ws.state_dir()) {
        // 새 기기에는 앱이 없어요.
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("installed") && name.ends_with("-slim.json") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    base::ok(&format!("슬림 시뮬레이터 준비: {}", ws.simulator));
    // simslim on이 켜 둔 채로 끝내므로 상태를 다시 읽어요.
    Ok(simulator_udid(&ws.simulator, None)?)
}

static BOOTED: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// 시뮬레이터 udid(꺼져 있으면 부팅) (`ensure_booted`). 한 번 실행 안에서는 다시 써요.
/// 안드로이드 작업공간이면 에뮬레이터 serial(꺼져 있으면 띄움)이에요.
pub fn ensure_booted(ws: &mut Workspace) -> Result<String> {
    let key = if ws.platform == "android" {
        format!("android:{}", ws.emulator)
    } else {
        ws.simulator.clone()
    };
    if let Some(hit) = BOOTED.lock().unwrap().get_or_insert_default().get(&key) {
        return Ok(hit.clone());
    }
    let value = if ws.platform == "android" {
        crate::android::android_serial(Some(&ws.emulator), true, false, None)?.unwrap_or_default()
    } else {
        boot_simulator(ws)?
    };
    // 슬림을 못 써 기본 시뮬레이터로 돌아갔으면 그 이름으로 기억해요(파이썬도 그때의 이름이 키예요).
    let key = if ws.platform == "android" {
        key
    } else {
        ws.simulator.clone()
    };
    BOOTED
        .lock()
        .unwrap()
        .get_or_insert_default()
        .insert(key, value.clone());
    Ok(value)
}

fn boot_simulator(ws: &mut Workspace) -> Result<String> {
    let mut found = simulator_udid(&ws.simulator, None)?;
    if found.is_none() && ws.slim {
        found = ensure_slim_simulator(ws)?;
    }
    let Some((udid, state)) = found else {
        return Err(not_found(&ws.simulator));
    };
    if state != "Booted" {
        base::info(&format!("시뮬레이터 부팅 중: {}", ws.simulator));
        let _ = base::run(&["xcrun", "simctl", "boot", &udid], RunOptions::unchecked());
        base::run(
            &["xcrun", "simctl", "bootstatus", &udid, "-b"],
            RunOptions::checked(),
        )?;
    }
    Ok(udid)
}

/// 시뮬레이터(실기기) 하나에 qakit 실행은 한 번에 하나만 (`sim_lock`). 버리면 풀려요.
pub struct SimLock {
    pub udid: String,
    _lock: FileLock,
}

/// 다른 실행이 있으면 누가 돌리는지 알려 주고 끝날 때까지 기다려요.
pub fn sim_lock(ws: &mut Workspace, what: &str) -> Result<SimLock> {
    let udid = match &ws.device {
        Some(d) => d.udid.clone(),
        None => ensure_booted(ws)?,
    };
    let dir = locks_dir();
    std::fs::create_dir_all(&dir).map_err(|e| Fail::new(e.to_string()))?;
    let path = dir.join(format!("{udid}.lock"));
    let file = FileLock::open(&path).map_err(|e| Fail::new(e.to_string()))?;
    let lock = match FileLock::try_lock(file) {
        Ok(lock) => lock,
        Err(mut file) => {
            let mut holder = String::new();
            let _ = file.seek(SeekFrom::Start(0));
            let _ = file.read_to_string(&mut holder);
            let holder = py::strip(&holder);
            let holder = if holder.is_empty() {
                "다른 qakit 실행"
            } else {
                holder
            };
            base::warn(&format!(
                "이 {}에서 다른 실행이 진행 중입니다 → 끝날 때까지 기다립니다\n   ({holder})",
                if ws.device.is_some() {
                    "기기"
                } else {
                    "시뮬레이터"
                }
            ));
            let lock = FileLock::lock(file);
            base::ok("앞선 실행이 끝났습니다. 시작합니다.");
            lock
        }
    };
    // 덧붙이기로 연 파일이라 길이를 0으로 줄인 뒤 써요.
    let _ = lock.file.set_len(0);
    let mut f = &lock.file;
    let _ = write!(
        f,
        "pid {} · {what} · {} · {} 시작",
        std::process::id(),
        ws.root.display(),
        base::now_hms()
    );
    let _ = f.flush();
    Ok(SimLock { udid, _lock: lock })
}

/// 이 기기를 다른 qakit 실행(run · do · build-app)이 쓰는 중인지 기다리지 않고 봐요 (`device_busy`). 쓰는 중이면 그 설명이에요.
pub fn device_busy(udid: &str) -> Option<String> {
    let path = locks_dir().join(format!("{udid}.lock"));
    if !path.exists() {
        return None;
    }
    let file = FileLock::open(&path).ok()?;
    match FileLock::try_lock(file) {
        Ok(_lock) => None,
        Err(mut file) => {
            let mut text = String::new();
            let _ = file.seek(SeekFrom::Start(0));
            let _ = file.read_to_string(&mut text);
            let text = py::strip(&text);
            Some(if text.is_empty() {
                "다른 qakit 실행".into()
            } else {
                text.into()
            })
        }
    }
}

/// 시뮬레이터에 앱이 깔려 있는지 (`app_installed`).
pub fn app_installed(
    udid: &str,
    bundle_id: &str,
    timeout: Option<Duration>,
) -> std::result::Result<bool, RunError> {
    let r = base::run(
        &["xcrun", "simctl", "get_app_container", udid, bundle_id],
        RunOptions {
            timeout,
            ..RunOptions::unchecked()
        },
    )?;
    Ok(r.code == 0)
}

// ─────────────────────────────── 실기기 (--device) ───────────────────────────────
// 같은 네트워크(또는 케이블)로 연결된 iPhone/iPad에서 시나리오를 돌려요. 앱 · 실행기를 개발자 팀으로 서명하고,
// AutoID dylib을 앱 안(Frameworks/)에 넣어 다시 서명한 뒤 devicectl로 설치해요.

/// devicectl이 아는 iOS 기기 하나 (`list_devices`의 항목).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub name: String,
    pub id: Option<String>,
    pub udid: String,
    pub model: String,
    pub os: String,
    pub state: String,
    pub transport: Option<String>,
    pub developer_mode: bool,
    pub available: bool,
}

impl Device {
    /// 파이썬 dict와 같은 키 순서의 값.
    pub fn to_json(&self) -> Json {
        Json::from_pairs([
            ("name", Json::str(&self.name)),
            ("id", Json::opt_str(self.id.clone())),
            ("udid", Json::str(&self.udid)),
            ("model", Json::str(&self.model)),
            ("os", Json::str(&self.os)),
            ("state", Json::str(&self.state)),
            ("transport", Json::opt_str(self.transport.clone())),
            ("developerMode", Json::Bool(self.developer_mode)),
            ("available", Json::Bool(self.available)),
        ])
    }

    pub fn status_text(&self) -> &'static str {
        if !self.available {
            return "연결 안 됨";
        }
        if self.state == "connected" {
            return if self.transport.as_deref() == Some("wired") {
                "케이블 연결됨"
            } else {
                "무선 연결됨"
            };
        }
        "같은 네트워크 (실행할 때 연결)"
    }
}

fn truthy_str(v: Option<&JsonValue>) -> Option<String> {
    let v = v?;
    let j = Json::from_serde(v);
    j.truthy().then(|| j.py_str())
}

/// devicectl이 아는 iOS 기기 목록(페어링된 것) (`list_devices`).
pub fn list_devices() -> Vec<Device> {
    let Ok(out) = base::mkstemp(".json") else {
        return Vec::new();
    };
    let out_text = out.display().to_string();
    let _ = base::run(
        &[
            "xcrun",
            "devicectl",
            "list",
            "devices",
            "--json-output",
            &out_text,
        ],
        RunOptions::unchecked(),
    );
    let data: JsonValue = std::fs::read_to_string(&out)
        .ok()
        .map(|t| if t.is_empty() { "{}".to_string() } else { t })
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(JsonValue::Object(Default::default()));
    let _ = std::fs::remove_file(&out);
    let empty = JsonValue::Object(Default::default());
    let devices = data
        .get("result")
        .filter(|r| Json::from_serde(r).truthy())
        .and_then(|r| r.get("devices"))
        .and_then(JsonValue::as_array)
        .cloned()
        .unwrap_or_default();
    let mut found = Vec::new();
    for d in &devices {
        let hw = d.get("hardwareProperties").unwrap_or(&empty);
        let dp = d.get("deviceProperties").unwrap_or(&empty);
        let cp = d.get("connectionProperties").unwrap_or(&empty);
        let platform = hw.get("platform").and_then(JsonValue::as_str);
        let udid = truthy_str(hw.get("udid"));
        if !matches!(platform, Some("iOS") | Some("iPadOS")) || udid.is_none() {
            continue;
        }
        let state = truthy_str(cp.get("tunnelState")).unwrap_or_else(|| "unavailable".into());
        found.push(Device {
            name: truthy_str(dp.get("name"))
                .or_else(|| truthy_str(hw.get("marketingName")))
                .or_else(|| truthy_str(d.get("identifier")))
                .unwrap_or_else(|| "None".into()),
            id: d.get("identifier").filter(|v| !v.is_null()).map(str_of),
            udid: udid.unwrap(),
            model: truthy_str(hw.get("marketingName")).unwrap_or_default(),
            os: truthy_str(dp.get("osVersionNumber")).unwrap_or_default(),
            transport: cp.get("transportType").filter(|v| !v.is_null()).map(str_of),
            developer_mode: dp.get("developerModeStatus").and_then(JsonValue::as_str)
                == Some("enabled"),
            available: state != "unavailable",
            state,
        });
    }
    found
}

fn last_device_file(ws: &Workspace) -> PathBuf {
    ws.state_dir().join("device.json")
}

/// 터미널에 보이는 폭(한글 등 넓은 글자는 2칸) (`text_width`). 유니코드 13 동아시아 폭 W · F예요.
pub fn text_width(text: &str) -> usize {
    text.chars().map(|c| if is_wide(c) { 2 } else { 1 }).sum()
}

fn is_wide(c: char) -> bool {
    const RANGES: &[(u32, u32)] = &[
        (0x1100, 0x115F),
        (0x231A, 0x231B),
        (0x2329, 0x232A),
        (0x23E9, 0x23EC),
        (0x23F0, 0x23F0),
        (0x23F3, 0x23F3),
        (0x25FD, 0x25FE),
        (0x2614, 0x2615),
        (0x2648, 0x2653),
        (0x267F, 0x267F),
        (0x2693, 0x2693),
        (0x26A1, 0x26A1),
        (0x26AA, 0x26AB),
        (0x26BD, 0x26BE),
        (0x26C4, 0x26C5),
        (0x26CE, 0x26CE),
        (0x26D4, 0x26D4),
        (0x26EA, 0x26EA),
        (0x26F2, 0x26F3),
        (0x26F5, 0x26F5),
        (0x26FA, 0x26FA),
        (0x26FD, 0x26FD),
        (0x2705, 0x2705),
        (0x270A, 0x270B),
        (0x2728, 0x2728),
        (0x274C, 0x274C),
        (0x274E, 0x274E),
        (0x2753, 0x2755),
        (0x2757, 0x2757),
        (0x2795, 0x2797),
        (0x27B0, 0x27B0),
        (0x27BF, 0x27BF),
        (0x2B1B, 0x2B1C),
        (0x2B50, 0x2B50),
        (0x2B55, 0x2B55),
        (0x2E80, 0x303E),
        (0x3041, 0x33FF),
        (0x3400, 0x4DBF),
        (0x4E00, 0x9FFF),
        (0xA000, 0xA4CF),
        (0xA960, 0xA97F),
        (0xAC00, 0xD7A3),
        (0xF900, 0xFAFF),
        (0xFE10, 0xFE19),
        (0xFE30, 0xFE6F),
        (0xFF00, 0xFF60),
        (0xFFE0, 0xFFE6),
        (0x16FE0, 0x16FE4),
        (0x17000, 0x18CD5),
        (0x1B000, 0x1B2FB),
        (0x1F004, 0x1F004),
        (0x1F0CF, 0x1F0CF),
        (0x1F18E, 0x1F18E),
        (0x1F191, 0x1F19A),
        (0x1F200, 0x1F202),
        (0x1F210, 0x1F23B),
        (0x1F240, 0x1F248),
        (0x1F250, 0x1F251),
        (0x1F260, 0x1F265),
        (0x1F300, 0x1F320),
        (0x1F32D, 0x1F335),
        (0x1F337, 0x1F37C),
        (0x1F37E, 0x1F393),
        (0x1F3A0, 0x1F3CA),
        (0x1F3CF, 0x1F3D3),
        (0x1F3E0, 0x1F3F0),
        (0x1F3F4, 0x1F3F4),
        (0x1F3F8, 0x1F43E),
        (0x1F440, 0x1F440),
        (0x1F442, 0x1F4FC),
        (0x1F4FF, 0x1F53D),
        (0x1F54B, 0x1F54E),
        (0x1F550, 0x1F567),
        (0x1F57A, 0x1F57A),
        (0x1F595, 0x1F596),
        (0x1F5A4, 0x1F5A4),
        (0x1F5FB, 0x1F64F),
        (0x1F680, 0x1F6C5),
        (0x1F6CC, 0x1F6CC),
        (0x1F6D0, 0x1F6D2),
        (0x1F6D5, 0x1F6D7),
        (0x1F6EB, 0x1F6EC),
        (0x1F6F4, 0x1F6FC),
        (0x1F7E0, 0x1F7EB),
        (0x1F90C, 0x1F93A),
        (0x1F93C, 0x1F945),
        (0x1F947, 0x1F978),
        (0x1F97A, 0x1F9CB),
        (0x1F9CD, 0x1F9FF),
        (0x1FA70, 0x1FA74),
        (0x1FA78, 0x1FA7A),
        (0x1FA80, 0x1FA86),
        (0x1FA90, 0x1FAA8),
        (0x1FAB0, 0x1FAB6),
        (0x1FAC0, 0x1FAC2),
        (0x1FAD0, 0x1FAD6),
        (0x20000, 0x2FFFD),
        (0x30000, 0x3FFFD),
    ];
    let c = c as u32;
    RANGES.iter().any(|&(a, b)| (a..=b).contains(&c))
}

fn pad(text: &str, width: usize) -> String {
    format!(
        "{text}{}",
        " ".repeat(width.saturating_sub(text_width(text)).max(1))
    )
}

fn is_tty(fd: i32) -> bool {
    // SAFETY: 기술자 번호만 넘겨요.
    unsafe { libc::isatty(fd) == 1 }
}

/// 방향키로 고르는 목록 (`pick_from_list`). `rows` = `[(글자, 고를 수 있음)]`. 고른 번호 또는 `None`(취소)이에요.
pub fn pick_from_list(title: &str, rows: &[(String, bool)], start: usize) -> Option<usize> {
    let fd = 0;
    // SAFETY: termios 구조체를 0으로 채운 뒤 tcgetattr가 채워요.
    let mut old: libc::termios = unsafe { std::mem::zeroed() };
    unsafe {
        libc::tcgetattr(fd, &mut old);
    }
    let mut idx = if rows[start].1 {
        start
    } else {
        rows.iter().position(|r| r.1).unwrap_or(0)
    };
    let mut out = std::io::stdout();
    let draw = |out: &mut std::io::Stdout, idx: usize, first: bool| {
        let mut buf = String::new();
        if !first {
            buf.push_str(&format!("\x1b[{}F", rows.len() + 2));
        }
        buf.push_str(&format!(
            "\x1b[J{title}  (↑↓ 이동 · Enter 선택 · Esc 취소)\r\n\r\n"
        ));
        for (i, (text, enabled)) in rows.iter().enumerate() {
            if i == idx {
                buf.push_str(&format!("  \x1b[1;36m❯ {text}\x1b[0m\r\n"));
            } else if !enabled {
                buf.push_str(&format!("    \x1b[2m{text}\x1b[0m\r\n"));
            } else {
                buf.push_str(&format!("    {text}\r\n"));
            }
        }
        let _ = out.write_all(buf.as_bytes());
        let _ = out.flush();
    };
    let step = |idx: &mut usize, by: isize| {
        for _ in 0..rows.len() {
            *idx = ((*idx as isize + by).rem_euclid(rows.len() as isize)) as usize;
            if rows[*idx].1 {
                return;
            }
        }
    };
    let read_byte = || -> Option<u8> {
        let mut b = [0u8; 1];
        // SAFETY: 1바이트 버퍼에 읽어요.
        let n = unsafe { libc::read(fd, b.as_mut_ptr() as *mut libc::c_void, 1) };
        (n == 1).then_some(b[0])
    };
    let ready = || -> bool {
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: pollfd 하나를 50ms 기다려요.
        unsafe { libc::poll(&mut pfd, 1, 50) > 0 }
    };
    let mut raw = old;
    // SAFETY: tty.setraw와 같은 설정을 넣어요.
    unsafe {
        libc::cfmakeraw(&mut raw);
        libc::tcsetattr(fd, libc::TCSAFLUSH, &raw);
    }
    let _ = out.write_all(b"\x1b[?25l");
    draw(&mut out, idx, true);
    let result = loop {
        let Some(ch) = read_byte() else {
            break None;
        };
        match ch {
            b'\r' | b'\n' => break Some(idx),
            b'q' | 0x03 => break None,
            0x1b => {
                let seq = if ready() {
                    let a = read_byte();
                    let b = read_byte();
                    [a, b]
                } else {
                    [None, None]
                };
                match seq {
                    [Some(b'['), Some(b'A')] => step(&mut idx, -1),
                    [Some(b'['), Some(b'B')] => step(&mut idx, 1),
                    [None, _] => break None,
                    _ => {}
                }
            }
            b'k' => step(&mut idx, -1),
            b'j' => step(&mut idx, 1),
            d if d.is_ascii_digit() => {
                let n = (d - b'0') as usize;
                if (1..=rows.len()).contains(&n) && rows[n - 1].1 {
                    idx = n - 1;
                }
            }
            _ => {}
        }
        draw(&mut out, idx, false);
    };
    // SAFETY: 처음 설정으로 되돌려요.
    unsafe {
        libc::tcsetattr(fd, libc::TCSADRAIN, &old);
    }
    let _ = out.write_all(b"\x1b[?25h");
    let _ = out.flush();
    result
}

/// `--device` 값 → 기기, 또는 `None`(시뮬레이터) (`choose_device`).
/// `select`: 방향키 목록 / `last`: 지난번 기기 / 그 밖: 이름 · UDID.
pub fn choose_device(ws: &Workspace, arg: &str) -> Result<Option<Device>> {
    let mut devices = list_devices();
    let last: JsonValue = std::fs::read_to_string(last_device_file(ws))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(JsonValue::is_object)
        .unwrap_or(JsonValue::Object(Default::default()));
    let last_udid = last
        .get("udid")
        .and_then(JsonValue::as_str)
        .map(String::from);
    let arg = py::strip(arg);
    let device = if matches!(arg, "select" | "list" | "?") {
        if !(is_tty(0) && is_tty(1)) {
            let listing: Vec<String> = devices
                .iter()
                .map(|d| {
                    format!(
                        "{}  ({}, iOS {}, {})",
                        d.name,
                        d.model,
                        d.os,
                        d.status_text()
                    )
                })
                .collect();
            let listing = if listing.is_empty() {
                "(페어링된 기기 없음)".to_string()
            } else {
                listing.join("\n   ")
            };
            return Err(
                Fail::new("--device select는 터미널에서만 고를 수 있습니다.").hint(format!(
                    "--device \"<이름>\"으로 지정하세요. 기기 목록:\n   {listing}"
                )),
            );
        }
        devices.sort_by(|a, b| {
            let key = |d: &Device| {
                (
                    !d.available,
                    Some(&d.udid) != last_udid.as_ref(),
                    d.name.clone(),
                )
            };
            key(a).cmp(&key(b))
        });
        enum Choice {
            Device(Device),
            Sim,
        }
        let mut order: Vec<Choice> = devices
            .iter()
            .filter(|d| d.available)
            .cloned()
            .map(Choice::Device)
            .collect();
        order.push(Choice::Sim);
        order.extend(
            devices
                .iter()
                .filter(|d| !d.available)
                .cloned()
                .map(Choice::Device),
        );
        let name_of = |c: &Choice| match c {
            Choice::Device(d) => d.name.clone(),
            Choice::Sim => "시뮬레이터".into(),
        };
        let model_of = |c: &Choice| match c {
            Choice::Device(d) => d.model.clone(),
            Choice::Sim => ws.simulator.clone(),
        };
        let name_w = order
            .iter()
            .map(|c| text_width(&name_of(c)))
            .max()
            .unwrap_or(0)
            + 2;
        let model_w = order
            .iter()
            .map(|c| text_width(&model_of(c)))
            .max()
            .unwrap_or(0)
            + 2;
        let rows: Vec<(String, bool)> = order
            .iter()
            .map(|c| {
                let head = pad(&name_of(c), name_w) + &pad(&model_of(c), model_w);
                match c {
                    Choice::Sim => (head + "(qakit.yml의 simulator)", true),
                    Choice::Device(d) => {
                        let tag = if Some(&d.udid) == last_udid.as_ref() {
                            "   ← 지난번"
                        } else {
                            ""
                        };
                        (
                            head + &pad(&format!("iOS {}", d.os), 13) + d.status_text() + tag,
                            d.available,
                        )
                    }
                }
            })
            .collect();
        let Some(choice) = pick_from_list("실행할 기기를 고르세요", &rows, 0) else {
            return Err(Fail::new("취소했습니다."));
        };
        match order.swap_remove(choice) {
            Choice::Sim => return Ok(None),
            Choice::Device(d) => d,
        }
    } else if arg == "last" {
        match devices
            .into_iter()
            .find(|d| Some(&d.udid) == last_udid.as_ref())
        {
            Some(d) => d,
            None => {
                return Err(
                    Fail::new("지난번에 고른 기기가 없거나 지금 목록에 없습니다.")
                        .hint("--device select로 고르세요"),
                )
            }
        }
    } else {
        let key = arg.to_lowercase();
        let mut matches: Vec<&Device> = devices
            .iter()
            .filter(|d| {
                key == d.udid.to_lowercase()
                    || key == d.id.clone().unwrap_or_default().to_lowercase()
                    || key == d.name.to_lowercase()
            })
            .collect();
        if matches.is_empty() {
            matches = devices
                .iter()
                .filter(|d| d.name.to_lowercase().contains(&key))
                .collect();
        }
        if matches.len() != 1 {
            let listing: Vec<&str> = devices.iter().map(|d| d.name.as_str()).collect();
            let listing = if listing.is_empty() {
                "(페어링된 기기 없음)".to_string()
            } else {
                listing.join("\n   ")
            };
            return Err(Fail::new(format!(
                "기기 '{arg}'를 {}",
                if matches.is_empty() {
                    "찾지 못했습니다."
                } else {
                    "하나로 정하지 못했습니다."
                }
            ))
            .hint(format!(
                "이름을 정확히 쓰거나 --device select로 고르세요. 기기 목록:\n   {listing}"
            )));
        }
        matches[0].clone()
    };
    if !device.available {
        return Err(Fail::new(format!("{}이(가) 연결돼 있지 않습니다.", device.name)).hint(
            "기기 잠금을 풀고 Mac과 같은 Wi-Fi에 있는지 확인하세요 (처음엔 케이블로 한 번 연결해 Xcode에서 페어링)",
        ));
    }
    if !device.developer_mode {
        return Err(
            Fail::new(format!("{}의 개발자 모드가 꺼져 있습니다.", device.name))
                .hint("기기에서 설정 › 개인정보 보호 및 보안 › 개발자 모드를 켜세요"),
        );
    }
    let _ = std::fs::create_dir(ws.state_dir());
    let saved = Json::from_pairs([
        ("udid", Json::str(&device.udid)),
        ("name", Json::str(&device.name)),
    ]);
    std::fs::write(last_device_file(ws), saved.dumps(None))
        .map_err(|e| Fail::new(e.to_string()))?;
    base::info(&format!(
        "📱 실기기: {} ({}, iOS {}, {})",
        device.name,
        device.model,
        device.os,
        device.status_text()
    ));
    Ok(Some(device))
}

/// 서명할 개발자 팀 (`device_team`): `qakit.yml` `device.team` → 앱 빌드 설정의 `DEVELOPMENT_TEAM`(기억해 둬요).
pub fn device_team(ws: &Workspace) -> Result<String> {
    if let Some(team) = ws
        .cfg
        .get("device")
        .and_then(|d| d.as_map())
        .and_then(|d| d.get("team"))
        .filter(|t| t.truthy())
    {
        return Ok(team.py_str());
    }
    let cache = ws.state_dir().join("device-team.json");
    let project = ws
        .project
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "None".into());
    let key = format!(
        "{project}|{}|{}",
        ws.scheme.py_str(),
        ws.configuration.py_str()
    );
    if let Some(data) = std::fs::read_to_string(&cache)
        .ok()
        .and_then(|t| serde_json::from_str::<JsonValue>(&t).ok())
    {
        if data.get("key").and_then(JsonValue::as_str) == Some(key.as_str()) {
            if let Some(team) = data
                .get("team")
                .and_then(JsonValue::as_str)
                .filter(|t| !t.is_empty())
            {
                return Ok(team.to_string());
            }
        }
    }
    let flag = ws
        .project
        .as_ref()
        .map(|p| base::project_flag(p))
        .unwrap_or_else(|| ["-project".into(), "None".into()]);
    let scheme = ws.scheme.py_str();
    let configuration = ws.configuration.py_str();
    let r = base::run(
        &[
            "xcodebuild",
            "-showBuildSettings",
            &flag[0],
            &flag[1],
            "-scheme",
            &scheme,
            "-configuration",
            &configuration,
            "-destination",
            "generic/platform=iOS",
        ],
        RunOptions::unchecked(),
    )?;
    let team = py::splitlines(&r.stdout)
        .into_iter()
        .find(|l| py::strip(l).starts_with("DEVELOPMENT_TEAM ="))
        .and_then(|l| l.split_once('='))
        .map(|(_, v)| py::strip(v).to_string())
        .unwrap_or_default();
    if team.is_empty() {
        return Err(Fail::new("실기기 서명에 쓸 개발자 팀을 찾지 못했습니다.")
            .hint("qakit.yml에 device: { team: <팀 ID> }를 적으세요"));
    }
    let _ = std::fs::create_dir(ws.state_dir());
    let saved = Json::from_pairs([("key", Json::str(&key)), ("team", Json::str(&team))]);
    let _ = std::fs::write(&cache, saved.dumps(None));
    Ok(team)
}

/// 앱에 서명한 인증서(맨 앞 인증서)의 SHA-1(대문자) (`signing_certificate_sha1`). 못 읽으면 `None`이에요.
/// `security find-identity`가 보여 주는 해시와 같은 값이라 `codesign --sign`에 그대로 쓸 수 있어요.
pub fn signing_certificate_sha1(app_path: &Path) -> Option<String> {
    let tmp = base::mkdtemp().ok()?;
    let arg = format!("--extract-certificates={}/cert", tmp.display());
    let app = app_path.display().to_string();
    let _ = base::capture(
        &["codesign", "-d", &arg, &app],
        None,
        None,
        None,
        None,
        true,
    );
    let leaf = tmp.join("cert0");
    let result = std::fs::read(&leaf).ok().map(|bytes| {
        let mut h = crate::hash::Sha1::new();
        h.update(&bytes);
        h.hexdigest().to_uppercase()
    });
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

/// AutoID dylib을 앱의 `Frameworks/`에 넣고 앱과 같은 인증서 · 권한으로 다시 서명해요 (`embed_autoid`).
pub fn embed_autoid(app_path: &Path, dylib: &Path) -> Result<()> {
    let app = app_path.display().to_string();
    let r = base::run(&["codesign", "-dvvv", &app], RunOptions::unchecked())?;
    let Some(identity) = py::splitlines(&r.stdout)
        .into_iter()
        .find(|l| l.starts_with("Authority="))
        .map(|l| l.split_once('=').unwrap().1.to_string())
    else {
        let name = app_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        return Err(
            Fail::new(format!("{name}의 서명 인증서를 읽지 못했습니다."))
                .hint("Xcode에서 이 앱을 기기로 한 번 실행해 서명을 확인하세요"),
        );
    };
    // 키체인에 같은 이름의 인증서가 둘 이상이면 이름으로는 "ambiguous"로 실패해요.
    // 앱에 실제로 서명한 인증서의 SHA-1로 지정하면 어느 것인지 정확히 고를 수 있어요.
    let identity = signing_certificate_sha1(app_path).unwrap_or(identity);
    let ent = base::mkstemp(".plist").map_err(|e| Fail::new(e.to_string()))?;
    let result = (|| -> Result<()> {
        // stdout만 받아요(stderr의 "Executable=…" 줄이 섞이면 plist가 깨져요).
        let out = std::process::Command::new("codesign")
            .args(["-d", "--entitlements", "-", "--xml", &app])
            .stderr(std::process::Stdio::null())
            .output()
            .map(|o| o.stdout)
            .unwrap_or_default();
        std::fs::write(&ent, &out).map_err(|e| Fail::new(e.to_string()))?;
        let fw = app_path.join("Frameworks");
        let _ = std::fs::create_dir(&fw);
        let target = fw.join("QAAutoID.dylib");
        std::fs::copy(dylib, &target).map_err(|e| Fail::new(e.to_string()))?;
        copy_times(dylib, &target);
        let target_text = target.display().to_string();
        base::run(
            &["codesign", "--force", "--sign", &identity, &target_text],
            RunOptions::checked(),
        )?;
        let ent_text = ent.display().to_string();
        let mut sign = vec![
            "codesign",
            "--force",
            "--sign",
            &identity,
            "--generate-entitlement-der",
        ];
        if std::fs::metadata(&ent)
            .map(|m| m.len() > 0)
            .unwrap_or(false)
        {
            sign.extend(["--entitlements", &ent_text]);
        }
        sign.push(&app);
        base::run(&sign, RunOptions::checked())?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&ent);
    result
}

/// `shutil.copy2`가 맞추는 접근 · 수정 시각.
fn copy_times(from: &Path, to: &Path) {
    if let Ok(meta) = std::fs::metadata(from) {
        if let (Ok(accessed), Ok(modified)) = (meta.accessed(), meta.modified()) {
            if let Ok(f) = File::options().write(true).open(to) {
                let _ = f.set_times(
                    std::fs::FileTimes::new()
                        .set_accessed(accessed)
                        .set_modified(modified),
                );
            }
        }
    }
}

fn device_id(ws: &Workspace) -> String {
    ws.device
        .as_ref()
        .and_then(|d| d.id.clone())
        .unwrap_or_else(|| "None".into())
}

/// 실기기에 앱 설치 (`device_install`).
pub fn device_install(ws: &Workspace, app_path: &Path) -> Result<()> {
    let id = device_id(ws);
    let app = app_path.display().to_string();
    base::run(
        &[
            "xcrun",
            "devicectl",
            "device",
            "install",
            "app",
            "--device",
            &id,
            &app,
        ],
        RunOptions::checked(),
    )?;
    Ok(())
}

/// 실기기에 대상 앱이 깔려 있는지 (`device_app_installed`).
pub fn device_app_installed(ws: &Workspace) -> Result<bool> {
    let id = device_id(ws);
    let bundle = ws.bundle_id.py_str();
    let r = base::run(
        &[
            "xcrun",
            "devicectl",
            "device",
            "info",
            "apps",
            "--device",
            &id,
            "--bundle-id",
            &bundle,
        ],
        RunOptions::unchecked(),
    )?;
    Ok(r.code == 0 && r.stdout.contains(&bundle))
}

/// 기기에서 실행 중인 대상 앱의 PID (`device_app_pid`). 앱 설치 경로로 찾아 이름이 같은 다른 앱과 구분해요.
pub fn device_app_pid(ws: &Workspace) -> Option<i64> {
    let id = device_id(ws);
    let devicectl_json = |cmd: &[&str]| -> JsonValue {
        let Ok(out) = base::mkstemp(".json") else {
            return JsonValue::Null;
        };
        let out_text = out.display().to_string();
        let mut args = vec!["xcrun", "devicectl", "device", "info"];
        args.extend_from_slice(cmd);
        args.extend(["--device", &id, "--json-output", &out_text]);
        let _ = base::run(&args, RunOptions::unchecked());
        let data = std::fs::read_to_string(&out)
            .ok()
            .map(|t| if t.is_empty() { "{}".to_string() } else { t })
            .and_then(|t| serde_json::from_str::<JsonValue>(&t).ok())
            .and_then(|v| v.get("result").cloned())
            .filter(|r| Json::from_serde(r).truthy())
            .unwrap_or(JsonValue::Null);
        let _ = std::fs::remove_file(&out);
        data
    };
    let bundle = ws.bundle_id.py_str();
    let apps = devicectl_json(&["apps", "--bundle-id", &bundle]);
    let url = apps
        .get("apps")
        .and_then(JsonValue::as_array)
        .and_then(|a| a.first())
        .and_then(|a| a.get("url"))
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_string();
    let prefix = url
        .replace("file://", "")
        .trim_end_matches('/')
        .replace("/private/var/", "/var/");
    if prefix.is_empty() {
        return None;
    }
    let processes = devicectl_json(&["processes"]);
    for p in processes
        .get("runningProcesses")
        .and_then(JsonValue::as_array)
        .into_iter()
        .flatten()
    {
        let exe = p
            .get("executable")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .replace("file://", "")
            .replace("/private/var/", "/var/");
        if exe.starts_with(&format!("{prefix}/")) {
            return p.get("processIdentifier").and_then(JsonValue::as_i64);
        }
    }
    None
}

/// 실기기 첨부 이름 → 결과 폴더 기준 경로 (`device_file_path`). qakit 첨부가 아니면 `None`이에요.
/// 새 형식: `qakit-file-<경로 16진수>`. 예전 형식: `qakit-file:<경로>`, 그리고 xcresulttool이 ':' · '/'를 지운
/// `qakit-filedumps<이름>`.
pub fn device_file_path(name: &str) -> Option<String> {
    let tail = regex::Regex::new(r"_\d+_[0-9A-F-]{36}(\.\w+)?$").unwrap();
    let mut name = tail.replace_all(name, "").into_owned(); // xcresult가 붙인 꼬리 제거
    if let Some(stripped) = name.strip_suffix(".txt") {
        name = stripped.to_string();
    }
    let hex = regex::Regex::new(r"^qakit-file-([0-9a-f]+)$").unwrap();
    let rel = if let Some(m) = hex.captures(&name) {
        let digits = &m[1];
        if digits.len() % 2 != 0 {
            return None;
        }
        let bytes: Option<Vec<u8>> = (0..digits.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).ok())
            .collect();
        String::from_utf8(bytes?).ok()?
    } else if let Some(rest) = name.strip_prefix("qakit-file:") {
        rest.to_string()
    } else if let Some(rest) = name.strip_prefix("qakit-filedumps") {
        format!("dumps/{rest}")
    } else if name == "qakit-fileui-dump" {
        "ui-dump.txt".into()
    } else {
        return None;
    };
    Some(if rel.ends_with(".txt") {
        rel
    } else {
        rel + ".txt"
    })
}

/// 실기기 실행기가 첨부로 남긴 파일(`qakit-file-<경로 16진수>`)을 결과 폴더로 꺼내요 (`extract_device_files`).
pub fn extract_device_files(ws: &Workspace, xcresult: &Path, run_dir: &Path) {
    let Ok(dest) = base::mkdtemp() else {
        return;
    };
    let xc = xcresult.display().to_string();
    let dest_text = dest.display().to_string();
    let r = base::run(
        &[
            "xcrun",
            "xcresulttool",
            "export",
            "attachments",
            "--path",
            &xc,
            "--output-path",
            &dest_text,
        ],
        RunOptions::unchecked(),
    );
    let manifest = dest.join("manifest.json");
    if r.is_ok_and(|r| r.code == 0) && manifest.exists() {
        let mask = base::masker(&ws.secrets());
        let entries: JsonValue = std::fs::read_to_string(&manifest)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(JsonValue::Null);
        for entry in entries.as_array().into_iter().flatten() {
            for a in entry
                .get("attachments")
                .and_then(JsonValue::as_array)
                .into_iter()
                .flatten()
            {
                let human = a
                    .get("suggestedHumanReadableName")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                let Some(rel) = device_file_path(human) else {
                    continue;
                };
                let rel_path = Path::new(&rel);
                if rel_path.is_absolute() || rel_path.components().any(|c| c.as_os_str() == "..") {
                    continue;
                }
                let exported = a
                    .get("exportedFileName")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                let text = py::read_text_lossy(&dest.join(exported)).unwrap_or_default();
                for target in [ws.results_dir.join(&rel), run_dir.join(&rel)] {
                    if let Some(parent) = target.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(&target, mask(&text));
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dest);
}
