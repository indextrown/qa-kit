//! 안드로이드 SDK · 에뮬레이터 · 화면 파악 · 로그 (`lib/qakit/15_android.py`, R6).
//!
//! Android Studio 없이 명령줄 도구(JDK 17 + cmdline-tools)만 써요. 화면 읽기는 adb + uiautomator dump이고, 결과는
//! iOS dump-ui와 같은 줄 형식이에요. 상주 실행기(AndroidRunner) · 앱 빌드는 4단계에서 옮겨요.

use crate::base::children::FreshSignals;
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use regex::Regex;

use crate::base::{self, Fail, Result, RunError, RunOptions, Workspace};
use crate::py::{self, Json};

pub const ANDROID_API: &str = "35";

/// 기본 AVD 이름. `qakit.yml`에 `emulator:`가 없을 때 써요.
pub const ANDROID_AVD: &str = "qakit";
pub const ANDROID_DUMP_REMOTE: &str = "/data/local/tmp/qakit-dump.xml";
pub const ANDROID_REC_REMOTE: &str = "/sdcard/qakit-rec.mp4";
/// `qakit doctor`가 바깥 도구 하나를 기다리는 기본 초.
pub const DOCTOR_TIMEOUT: i64 = 20;

/// 이 맥의 CPU에 맞는 ABI. 파이썬처럼 실행 중인 CPU(`uname -m`)로 정해서 Rosetta에서는 x86_64예요.
pub fn android_abi() -> &'static str {
    if machine() == "arm64" {
        "arm64-v8a"
    } else {
        "x86_64"
    }
}

/// `android setup`의 기본 시스템 이미지.
pub fn android_image() -> &'static str {
    static IMAGE: OnceLock<String> = OnceLock::new();
    IMAGE.get_or_init(|| {
        format!(
            "system-images;android-{ANDROID_API};google_apis;{}",
            android_abi()
        )
    })
}

fn machine() -> String {
    // SAFETY: uname은 넘긴 구조체만 채워요.
    unsafe {
        let mut name: libc::utsname = std::mem::zeroed();
        if libc::uname(&mut name) != 0 {
            return String::new();
        }
        std::ffi::CStr::from_ptr(name.machine.as_ptr())
            .to_string_lossy()
            .into_owned()
    }
}

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

fn secs(timeout: Option<i64>) -> Option<Duration> {
    timeout.map(|t| Duration::from_secs(t.max(0) as u64))
}

fn regex(slot: &'static OnceLock<Regex>, pattern: &str, flags: &str) -> &'static Regex {
    slot.get_or_init(|| py::re_static(pattern, flags))
}

macro_rules! re {
    ($pat:expr) => {{
        static R: OnceLock<Regex> = OnceLock::new();
        regex(&R, $pat, "")
    }};
    ($pat:expr, $flags:expr) => {{
        static R: OnceLock<Regex> = OnceLock::new();
        regex(&R, $pat, $flags)
    }};
}

/// 끝에서 `n`글자 (`text[-n:]`).
fn tail_chars(text: &str, n: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars[chars.len().saturating_sub(n)..].iter().collect()
}

fn head_chars(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// 파이썬 `items[-n:]`(n이 0이면 전부, 음수면 앞에서 |n|개를 뺀 나머지).
fn py_tail<T: Clone>(items: &[T], n: i64) -> Vec<T> {
    let len = items.len() as i64;
    let start = if n == 0 {
        0
    } else if n > 0 {
        (len - n).max(0)
    } else {
        (-n).min(len)
    };
    items[start as usize..].to_vec()
}

// ─────────────────────────────── SDK · 도구 ───────────────────────────────

fn sdk_candidates() -> [PathBuf; 3] {
    [
        base::home_dir().join("Library").join("Android").join("sdk"),
        PathBuf::from("/opt/homebrew/share/android-commandlinetools"),
        PathBuf::from("/usr/local/share/android-commandlinetools"),
    ]
}

/// Android SDK 위치 (`android_sdk_root`). 환경 변수 → Android Studio 기본 위치 → brew 위치 순이에요.
pub fn android_sdk_root() -> Option<PathBuf> {
    for key in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Some(v) = env_nonempty(key) {
            if Path::new(&v).is_dir() {
                return Some(PathBuf::from(v));
            }
        }
    }
    sdk_candidates().into_iter().find(|p| p.is_dir())
}

/// JDK 17 이상 위치 (`android_java_home`). JAVA_HOME → `/usr/libexec/java_home` → brew openjdk 순이에요.
pub fn android_java_home(
    timeout: Option<Duration>,
) -> std::result::Result<Option<PathBuf>, RunError> {
    if let Some(v) = env_nonempty("JAVA_HOME") {
        if Path::new(&v).join("bin").join("java").exists() {
            return Ok(Some(PathBuf::from(v)));
        }
    }
    let r = base::run(
        &["/usr/libexec/java_home", "-v", "17+"],
        RunOptions {
            timeout,
            ..RunOptions::unchecked()
        },
    )?;
    if r.code == 0 && !py::strip(&r.stdout).is_empty() {
        return Ok(Some(PathBuf::from(py::strip(&r.stdout))));
    }
    for name in ["openjdk@17", "openjdk@21", "openjdk"] {
        for prefix in ["/opt/homebrew/opt", "/usr/local/opt"] {
            let p = Path::new(prefix).join(name);
            if p.join("bin").join("java").exists() {
                return Ok(Some(p));
            }
        }
    }
    Ok(None)
}

fn java_home_lenient(timeout: Option<Duration>) -> std::result::Result<Option<PathBuf>, RunError> {
    match android_java_home(timeout) {
        Err(RunError::Spawn(_)) => Ok(None), // java_home이 없는 시스템
        other => other,
    }
}

/// sdkmanager · avdmanager · gradle이 쓸 환경 변수 (`android_env`).
pub fn android_env(
    timeout: Option<Duration>,
) -> std::result::Result<Vec<(String, String)>, RunError> {
    let mut env: Vec<(String, String)> = std::env::vars().collect();
    let set = |env: &mut Vec<(String, String)>, key: &str, value: String| match env
        .iter_mut()
        .find(|(k, _)| k == key)
    {
        Some(slot) => slot.1 = value,
        None => env.push((key.to_string(), value)),
    };
    let jh = java_home_lenient(timeout)?;
    let sdk = android_sdk_root();
    if let Some(jh) = jh {
        set(&mut env, "JAVA_HOME", jh.display().to_string());
        let path = env
            .iter()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        set(&mut env, "PATH", format!("{}/bin:{path}", jh.display()));
    }
    if let Some(sdk) = sdk {
        set(&mut env, "ANDROID_HOME", sdk.display().to_string());
        set(&mut env, "ANDROID_SDK_ROOT", sdk.display().to_string());
    }
    Ok(env)
}

/// SDK 안 도구 경로 (`android_tool`): adb, emulator, sdkmanager, avdmanager. 없으면 PATH에서 찾아요.
pub fn android_tool(name: &str) -> Option<String> {
    if let Some(sdk) = android_sdk_root() {
        let cands = [
            sdk.join("platform-tools").join(name),
            sdk.join("emulator").join(name),
            sdk.join("cmdline-tools")
                .join("latest")
                .join("bin")
                .join(name),
            sdk.join("cmdline-tools").join("bin").join(name),
        ];
        if let Some(c) = cands.iter().find(|c| c.exists()) {
            return Some(c.display().to_string());
        }
    }
    base::which(name).map(|p| p.display().to_string())
}

pub fn require_tool(name: &str) -> Result<String> {
    android_tool(name).ok_or_else(|| {
        Fail::new(format!(
            "{name}을(를) 찾지 못했습니다 (Android SDK 미설치)."
        ))
        .hint("qakit android setup")
    })
}

// ─────────────────────────────── 기기 (에뮬레이터 · USB) ───────────────────────────────

/// 연결된 기기 하나: (serial, state, 설명). state는 device · offline · unauthorized예요.
pub type AdbDevice = (String, String, String);

/// `adb devices -l` (`adb_devices`). 시간 안에 답이 없으면 [`RunError::Timeout`]이에요.
pub fn adb_devices(timeout: Option<Duration>) -> std::result::Result<Vec<AdbDevice>, RunError> {
    let Some(adb) = android_tool("adb") else {
        return Ok(Vec::new());
    };
    let r = base::run(
        &[&adb, "devices", "-l"],
        RunOptions {
            timeout,
            ..RunOptions::unchecked()
        },
    )?;
    let mut rows = Vec::new();
    for line in py::splitlines(&r.stdout) {
        let parts = py::split_whitespace(line);
        // 'List of devices attached' · '* daemon started' 같은 줄은 건너뛰어요.
        if parts.len() >= 2 && !line.starts_with('*') && !line.starts_with("List of") {
            let desc: Vec<&str> = parts[2..]
                .iter()
                .filter(|p| p.starts_with("model:") || p.starts_with("device:"))
                .map(|p| p.split_once(':').unwrap().1)
                .collect();
            rows.push((parts[0].to_string(), parts[1].to_string(), desc.join(" ")));
        }
    }
    Ok(rows)
}

/// `emulator -list-avds` (`android_avds`).
pub fn android_avds(timeout: Option<Duration>) -> std::result::Result<Vec<String>, RunError> {
    let Some(emu) = android_tool("emulator") else {
        return Ok(Vec::new());
    };
    let env = android_env(timeout)?;
    let r = base::run(
        &[&emu, "-list-avds"],
        RunOptions {
            env: Some(&env),
            timeout,
            ..RunOptions::unchecked()
        },
    )?;
    Ok(py::splitlines(&r.stdout)
        .into_iter()
        .filter(|l| !py::strip(l).is_empty() && !l.starts_with("INFO"))
        .map(|l| py::strip(l).to_string())
        .collect())
}

/// 실행 중인 에뮬레이터의 AVD 이름 (`emulator_avd_name`). 실기기면 `None`이에요.
pub fn emulator_avd_name(
    serial: &str,
    timeout: Option<Duration>,
) -> std::result::Result<Option<String>, RunError> {
    if !serial.starts_with("emulator-") {
        return Ok(None);
    }
    let adb = android_tool("adb").unwrap_or_else(|| "None".into());
    let r = base::run(
        &[&adb, "-s", serial, "emu", "avd", "name"],
        RunOptions {
            timeout,
            ..RunOptions::unchecked()
        },
    )?;
    let name = py::splitlines(&r.stdout)
        .into_iter()
        .map(py::strip)
        .find(|l| !l.is_empty() && *l != "OK")
        .map(String::from);
    if name.is_some() {
        return Ok(name);
    }
    // 콘솔은 HOME의 `.emulator_console_auth_token`으로 인증해서, 에뮬레이터를 띄운 사용자와 HOME이 다르면
    // 빈 값이 와요. 그러면 켜진 에뮬레이터를 못 찾고 같은 AVD를 하나 더 띄우려 해요 → 기기 속성으로 다시 물어요.
    for prop in ["ro.boot.qemu.avd_name", "ro.kernel.qemu.avd_name"] {
        let r = base::run(
            &[&adb, "-s", serial, "shell", "getprop", prop],
            RunOptions {
                timeout,
                ..RunOptions::unchecked()
            },
        )?;
        let v = py::strip(&r.stdout);
        if r.code == 0 && !v.is_empty() {
            return Ok(Some(v.to_string()));
        }
    }
    Ok(None)
}

/// 쓸 기기 serial (`android_serial`). ANDROID_SERIAL → 실행 중인 avd 에뮬레이터 → 연결된 기기 하나 → (boot면) avd를 띄워요.
pub fn android_serial(
    avd: Option<&str>,
    boot: bool,
    headless: bool,
    timeout: Option<Duration>,
) -> std::result::Result<Option<String>, RunError> {
    let ready: Vec<String> = adb_devices(timeout)?
        .into_iter()
        .filter(|(_, st, _)| st == "device")
        .map(|(s, _, _)| s)
        .collect();
    if let Some(want) = env_nonempty("ANDROID_SERIAL") {
        if !ready.contains(&want) {
            return Err(Fail::new(format!(
                "ANDROID_SERIAL={want} 기기가 연결돼 있지 않습니다."
            ))
            .hint("adb devices로 확인")
            .into());
        }
        return Ok(Some(want));
    }
    let avd = avd.filter(|a| !a.is_empty());
    if let Some(avd) = avd {
        for s in &ready {
            if emulator_avd_name(s, timeout)?.as_deref() == Some(avd) {
                return Ok(Some(s.clone()));
            }
        }
    } else if ready.len() == 1 {
        return Ok(Some(ready[0].clone()));
    } else if ready.len() > 1 {
        return Err(Fail::new(format!(
            "안드로이드 기기가 여러 대 연결돼 있습니다: {}",
            ready.join(", ")
        ))
        .hint("ANDROID_SERIAL=<serial> 로 하나를 고르세요")
        .into());
    }
    if !boot {
        return Ok(None);
    }
    Ok(Some(android_boot(
        avd.unwrap_or(ANDROID_AVD),
        headless,
        240,
    )?))
}

/// 에뮬레이터를 띄우고 부팅 완료까지 기다려요 (`android_boot`). serial을 돌려줘요.
pub fn android_boot(avd: &str, headless: bool, timeout_secs: u64) -> Result<String> {
    let emu = require_tool("emulator")?;
    let adb = require_tool("adb")?;
    if !android_avds(None)?.iter().any(|a| a == avd) {
        let all = android_avds(None)?.join(", ");
        return Err(Fail::new(format!(
            "AVD '{avd}'가 없습니다. 있는 AVD: {}",
            if all.is_empty() { "(없음)" } else { &all }
        ))
        .hint("qakit android setup"));
    }
    let before: Vec<String> = adb_devices(None)?.into_iter().map(|(s, _, _)| s).collect();
    let log = base::home_dir()
        .join(".qakit")
        .join(format!("emulator-{avd}.log"));
    let _ = std::fs::create_dir(log.parent().unwrap());
    let mut cmd = vec![
        emu.as_str(),
        "-avd",
        avd,
        "-no-snapshot-save",
        "-no-boot-anim",
    ];
    if headless {
        cmd.extend(["-no-window", "-no-audio"]);
    }
    base::info(&format!(
        "에뮬레이터 '{avd}' 실행 중{}…",
        if headless { " (화면 없이)" } else { "" }
    ));
    let file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&log)
        .map_err(|e| Fail::new(e.to_string()))?;
    let env = android_env(None)?;
    {
        use std::os::unix::process::CommandExt;
        let err = file.try_clone().map_err(|e| Fail::new(e.to_string()))?;
        // qakit이 끝나도 에뮬레이터는 남겨요(새 세션).
        std::process::Command::new(cmd[0])
            .args(&cmd[1..])
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdout(file)
            .stderr(err)
            .stdin(std::process::Stdio::null())
            .process_group(0)
            .fresh_signals()
            .spawn()
            .map_err(|e| Fail::new(e.to_string()))?;
    }
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    let mut serial: Option<String> = None;
    while Instant::now() < deadline {
        if serial.is_none() {
            for s in adb_devices(None)?.into_iter().map(|(s, _, _)| s) {
                if before.contains(&s) || !s.starts_with("emulator-") {
                    continue;
                }
                if emulator_avd_name(&s, None)?.as_deref() == Some(avd) {
                    serial = Some(s);
                    break;
                }
            }
        }
        if let Some(s) = &serial {
            let r = base::run(
                &[&adb, "-s", s, "shell", "getprop", "sys.boot_completed"],
                RunOptions::unchecked(),
            )?;
            if py::strip(&r.stdout) == "1" {
                base::ok(&format!("에뮬레이터 준비됨: {avd} ({s})"));
                return Ok(s.clone());
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    Err(Fail::new(format!(
        "에뮬레이터 '{avd}'가 {timeout_secs}초 안에 부팅하지 않았습니다."
    ))
    .hint(format!("로그: {}", log.display())))
}

/// `adb -s <serial> ...` (`adb`). stdout · stderr를 따로 받아요.
pub fn adb(
    serial: &str,
    args: &[&str],
    check: bool,
    timeout: Option<Duration>,
) -> Result<base::Captured> {
    let tool = require_tool("adb")?;
    let mut cmd = vec![tool.as_str(), "-s", serial];
    cmd.extend_from_slice(args);
    let r = match base::capture(&cmd, None, None, None, timeout, false) {
        Ok(r) => r,
        Err(RunError::Timeout) => {
            return Err(Fail::new(format!("adb 응답 없음: {}", args.join(" "))))
        }
        Err(e) => return Err(e.into()),
    };
    if check && r.code != 0 {
        let detail = if r.stderr.is_empty() {
            &r.stdout
        } else {
            &r.stderr
        };
        return Err(Fail::new(format!("adb 실패: {}", args.join(" ")))
            .hint(tail_chars(py::strip(detail), 400)));
    }
    Ok(r)
}

fn adb_out(serial: &str, args: &[&str]) -> Result<String> {
    Ok(adb(serial, args, false, None)?.stdout)
}

// ─────────────────────────────── 설치 (qakit android setup) ───────────────────────────────

/// `qakit android setup` 인자.
pub struct SetupArgs {
    pub avd: Option<String>,
    pub image: Option<String>,
    pub device_profile: String,
}

/// JDK 17, cmdline-tools, platform-tools, emulator, 시스템 이미지, AVD를 설치해요 (`cmd_android_setup`).
pub fn cmd_android_setup(args: &SetupArgs) -> Result<()> {
    let brew = base::which("brew").map(|p| p.display().to_string());
    if android_java_home(None)?.is_none() {
        let Some(brew) = &brew else {
            return Err(Fail::new("JDK 17이 없습니다.").hint(
                "Homebrew 설치 후 다시 실행하거나 JDK 17을 설치하고 JAVA_HOME을 지정하세요",
            ));
        };
        base::info("JDK 17 설치: brew install openjdk@17");
        base::run(
            &[brew, "install", "openjdk@17"],
            RunOptions {
                check: true,
                ..Default::default()
            },
        )?;
    }
    base::ok(&format!("JDK: {}", path_or_none(android_java_home(None)?)));

    if android_tool("sdkmanager").is_none() {
        let Some(brew) = &brew else {
            return Err(Fail::new("Android cmdline-tools가 없습니다.")
                .hint("https://developer.android.com/studio#command-line-tools-only"));
        };
        base::info("Android 명령줄 도구 설치: brew install --cask android-commandlinetools");
        base::run(
            &[brew, "install", "--cask", "android-commandlinetools"],
            RunOptions {
                check: true,
                ..Default::default()
            },
        )?;
    }
    let Some(sdk) = android_sdk_root() else {
        return Err(
            Fail::new("Android SDK 폴더를 찾지 못했습니다.").hint("ANDROID_HOME을 지정하세요")
        );
    };
    base::ok(&format!("SDK: {}", sdk.display()));

    let env = android_env(None)?;
    let sdkm = require_tool("sdkmanager")?;
    let image = args
        .image
        .clone()
        .filter(|i| !i.is_empty())
        .unwrap_or_else(|| android_image().to_string());
    base::info("라이선스 동의 (sdkmanager --licenses)");
    let _ = base::capture(
        &[&sdkm, "--licenses"],
        Some(&"y\n".repeat(20)),
        Some(&env),
        None,
        None,
        true,
    );
    let pkgs = ["platform-tools", "emulator", image.as_str()];
    base::info(&format!(
        "SDK 패키지 설치 (처음이면 시스템 이미지 때문에 몇 분 걸립니다): {}",
        pkgs.join(", ")
    ));
    let mut install = vec![sdkm.as_str(), "--install"];
    install.extend(pkgs);
    let r = base::capture(&install, None, Some(&env), None, None, false)?;
    if r.code != 0 {
        let detail = if r.stderr.is_empty() {
            &r.stdout
        } else {
            &r.stderr
        };
        return Err(Fail::new("sdkmanager 실패").hint(tail_chars(detail, 600)));
    }
    base::ok("platform-tools · emulator · 시스템 이미지 설치됨");

    let avd = args
        .avd
        .clone()
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| ANDROID_AVD.to_string());
    if android_avds(None)?.contains(&avd) {
        base::ok(&format!("AVD 있음: {avd}"));
        if android_avd_tuned(&avd) == Some(false) {
            android_avd_enable_gpu(&avd)?;
            base::ok(&format!(
                "AVD 설정을 맞췄습니다 ({avd}: GPU 가속·하드웨어 키보드) — 실행 중인 에뮬레이터는 다시 켜야 반영됩니다 \
                 (adb emu kill → qakit android boot)"
            ));
        }
    } else {
        let avdm = require_tool("avdmanager")?;
        let r = base::capture(
            &[
                &avdm,
                "create",
                "avd",
                "-n",
                &avd,
                "-k",
                &image,
                "-d",
                &args.device_profile,
            ],
            Some("no\n"),
            Some(&env),
            None,
            None,
            false,
        )?;
        if r.code != 0 {
            let detail = if r.stderr.is_empty() {
                &r.stdout
            } else {
                &r.stderr
            };
            return Err(Fail::new(format!("AVD 생성 실패: {avd}")).hint(tail_chars(detail, 600)));
        }
        android_avd_enable_gpu(&avd)?; // 기본값(auto)은 화면 캡처가 느려 라이브 화면이 1fps 안팎이 될 수 있어요
        base::ok(&format!(
            "AVD 만듦: {avd} ({}, {image}, GPU 가속)",
            args.device_profile
        ));
    }
    println!();
    base::ok("안드로이드 준비 완료. 다음: qakit android boot  →  qakit android screen");
    if env_nonempty("ANDROID_HOME").is_none() {
        base::info(&format!(
            "(선택) 셸 설정에 추가하면 adb를 바로 쓸 수 있습니다: export ANDROID_HOME={}; \
             export PATH=\"$ANDROID_HOME/platform-tools:$PATH\"",
            sdk.display()
        ));
    }
    Ok(())
}

fn path_or_none(p: Option<PathBuf>) -> String {
    p.map(|p| p.display().to_string())
        .unwrap_or_else(|| "None".into())
}

/// AVD 설정 파일 (`android_avd_config`).
pub fn android_avd_config(avd: &str) -> PathBuf {
    let home = env_nonempty("ANDROID_AVD_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| base::home_dir().join(".android").join("avd"));
    home.join(format!("{avd}.avd")).join("config.ini")
}

/// qakit에 맞춘 AVD 설정. GPU 가속이 꺼져 있으면 화면 캡처 한 장 2.5초라 라이브 화면이 1fps예요.
/// 하드웨어 키보드가 있으면 소프트 키보드를 숨길 수 있어요.
pub const AVD_TUNING: [(&str, &str); 3] = [
    ("hw.gpu.enabled", "yes"),
    ("hw.gpu.mode", "host"),
    ("hw.keyboard", "yes"),
];

/// qakit용 AVD 설정이 다 맞는지 (`android_avd_tuned`). 설정 파일이 없으면 `None`이에요.
pub fn android_avd_tuned(avd: &str) -> Option<bool> {
    let text = py::read_text(&android_avd_config(avd)).ok()?;
    let mut cfg: HashMap<&str, &str> = HashMap::new();
    for line in py::splitlines(&text) {
        if let Some((k, v)) = line.split_once('=') {
            cfg.insert(k, v);
        }
    }
    Some(AVD_TUNING.iter().all(|(k, v)| cfg.get(k) == Some(v)))
}

/// AVD 설정을 qakit에 맞춰요 (`android_avd_enable_gpu`). 에뮬레이터를 다시 켜야 반영돼요.
pub fn android_avd_enable_gpu(avd: &str) -> Result<()> {
    let f = android_avd_config(avd);
    let text = py::read_text(&f).map_err(|e| Fail::new(format!("{}: {e}", f.display())))?;
    let mut lines: Vec<String> = py::splitlines(&text)
        .into_iter()
        .filter(|l| {
            !AVD_TUNING
                .iter()
                .any(|(k, _)| l.split('=').next() == Some(*k))
        })
        .map(String::from)
        .collect();
    lines.extend(AVD_TUNING.iter().map(|(k, v)| format!("{k}={v}")));
    std::fs::write(&f, lines.join("\n") + "\n").map_err(|e| Fail::new(e.to_string()))
}

/// 점검 한 줄: (정상 여부, 정상 문구, 문제 문구, 안내).
pub type DoctorRow = (bool, String, String, String);

/// 점검 결과: (줄들, AVD 목록, 기기 목록). 시간을 넘긴 목록은 `None`이에요.
pub type DoctorReport = (Vec<DoctorRow>, Option<Vec<String>>, Option<Vec<AdbDevice>>);

/// `qakit android doctor`와 작업공간 doctor가 함께 쓰는 점검 (`android_doctor_lines`).
/// 바깥 명령(java_home · emulator -list-avds · adb devices)은 동시에 돌리고 각각 `timeout`초까지만 기다려요.
/// 넘기면 그 줄은 "확인 못 함"이고 목록은 `None`이에요.
pub fn android_doctor_lines(timeout: Option<i64>) -> Result<DoctorReport> {
    let wait = secs(timeout);
    let slow = |what: &str, cmd: &str, hint: &str| -> DoctorRow {
        let t = timeout
            .map(|t| t.to_string())
            .unwrap_or_else(|| "None".into());
        (
            false,
            String::new(),
            format!("{what} 확인 못 함 — {t}초 안에 답이 없음 ({cmd})"),
            format!(
                "{hint} — 계속 느리면 --timeout {}",
                timeout.unwrap_or(0) * 3
            ),
        )
    };
    let (java, avds, devs) = std::thread::scope(|scope| {
        let java = scope.spawn(|| base::limited(|| java_home_lenient(wait)));
        let avds = scope.spawn(|| {
            base::limited(|| match android_avds(wait) {
                Err(RunError::Spawn(_)) => Ok(Vec::new()),
                other => other,
            })
        });
        let devs = scope.spawn(|| {
            base::limited(|| match adb_devices(wait) {
                Err(RunError::Spawn(_)) => Ok(Vec::new()),
                other => other,
            })
        });
        (
            java.join().unwrap(),
            avds.join().unwrap(),
            devs.join().unwrap(),
        )
    });
    let (jh, java_slow) = java?;
    let (avds, avds_slow) = avds?;
    let (devs, devs_slow) = devs?;
    let jh = jh.flatten();
    let sdk = android_sdk_root();
    let mut rows: Vec<DoctorRow> = Vec::new();
    let setup = "qakit android setup".to_string();
    rows.push(if java_slow {
        slow("JDK", "/usr/libexec/java_home", "잠시 뒤 다시 점검")
    } else {
        (
            jh.is_some(),
            format!("JDK: {}", path_or_none(jh.clone())),
            "JDK 17 없음".into(),
            setup.clone(),
        )
    });
    rows.push((
        sdk.is_some(),
        format!("Android SDK: {}", path_or_none(sdk.clone())),
        "Android SDK 없음".into(),
        setup.clone(),
    ));
    rows.push((
        android_tool("adb").is_some(),
        "adb 설치됨".into(),
        "adb 없음 (platform-tools)".into(),
        setup.clone(),
    ));
    rows.push((
        android_tool("emulator").is_some(),
        "emulator 설치됨".into(),
        "emulator 없음".into(),
        setup.clone(),
    ));
    if avds_slow {
        rows.push(slow("AVD", "emulator -list-avds", "잠시 뒤 다시 점검"));
    } else {
        let list = avds.clone().unwrap_or_default();
        rows.push((
            !list.is_empty(),
            format!("AVD: {}", list.join(", ")),
            "AVD 없음".into(),
            setup.clone(),
        ));
        let off: Vec<&String> = list
            .iter()
            .filter(|a| android_avd_tuned(a) == Some(false))
            .collect();
        rows.push((
            off.is_empty(),
            "AVD 설정 (GPU 가속·하드웨어 키보드)".into(),
            format!(
                "AVD 설정이 qakit용이 아님: {} (GPU 가속이 꺼지면 라이브 화면 1fps 안팎, 하드웨어 키보드가 없으면 \
                 소프트 키보드가 버튼을 가림)",
                off.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
            ),
            "qakit android setup --avd <이름> 으로 맞춘 뒤 에뮬레이터 다시 켜기".into(),
        ));
    }
    if devs_slow {
        rows.push(slow(
            "연결된 기기",
            "adb devices",
            "adb 서버가 멈췄으면 adb kill-server 뒤 다시 점검",
        ));
    } else {
        let list = devs.clone().unwrap_or_default();
        let ready: Vec<String> = list
            .iter()
            .filter(|(_, st, _)| st == "device")
            .map(|(s, _, d)| {
                if d.is_empty() {
                    s.clone()
                } else {
                    format!("{s} {d}")
                }
            })
            .collect();
        let bad: Vec<String> = list
            .iter()
            .filter(|(_, st, _)| st != "device")
            .map(|(s, st, _)| format!("{s}({st})"))
            .collect();
        let ready = if ready.is_empty() {
            "(없음 — qakit android boot)".to_string()
        } else {
            ready.join(", ")
        };
        rows.push((
            bad.is_empty(),
            format!("연결된 기기: {ready}"),
            format!("응답 없는 기기: {}", bad.join(", ")),
            "unauthorized면 기기에서 USB 디버깅 허용".into(),
        ));
    }
    Ok((rows, avds, devs))
}

/// `qakit android doctor` (`cmd_android_doctor`).
pub fn cmd_android_doctor(timeout: Option<i64>) -> Result<()> {
    let mut problems = 0;
    let (rows, _, _) = android_doctor_lines(timeout)?;
    for (good, okmsg, badmsg, hint) in rows {
        if good {
            base::ok(&okmsg);
        } else {
            problems += 1;
            base::info(&format!("❌ {badmsg}\n   → {hint}"));
        }
    }
    println!();
    if problems > 0 {
        return Err(Fail::new(format!("문제 {problems}개")));
    }
    base::ok("모두 정상");
    Ok(())
}

/// `qakit android boot` 인자.
pub struct BootArgs {
    pub avd: Option<String>,
    pub headless: bool,
    pub orientation: Option<String>,
}

/// `qakit android boot` (`cmd_android_boot`).
pub fn cmd_android_boot(args: &BootArgs) -> Result<()> {
    let avd_arg = args.avd.as_deref().filter(|a| !a.is_empty());
    let avd = avd_arg.unwrap_or(ANDROID_AVD);
    let mut serial = android_serial(Some(avd), false, false, None)?;
    let running = match &serial {
        Some(s) => match avd_arg {
            None => true,
            Some(want) => emulator_avd_name(s, None)?.as_deref() == Some(want),
        },
        None => false,
    };
    if running {
        base::ok(&format!("이미 실행 중: {}", serial.as_deref().unwrap()));
    } else {
        serial = Some(android_boot(avd, args.headless, 240)?);
    }
    let serial = serial.unwrap();
    if let Some(orientation) = args.orientation.as_deref().filter(|o| !o.is_empty()) {
        android_set_orientation(&serial, Some(orientation))?;
        let (w, h) = android_display_size(&serial)?;
        base::ok(&format!("화면 방향: {orientation} ({w}x{h})"));
    }
    Ok(())
}

// ─────────────────────────────── 지금 화면 파악 ───────────────────────────────

/// 지금 앞에 있는 화면 (`android_foreground`). activity는 짧은 클래스 이름이에요.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Foreground {
    pub package: Option<String>,
    pub activity: Option<String>,
    pub activity_full: Option<String>,
}

impl Foreground {
    fn pairs(&self) -> [(&'static str, Json); 3] {
        [
            ("package", Json::opt_str(self.package.clone())),
            ("activity", Json::opt_str(self.activity.clone())),
            ("activityFull", Json::opt_str(self.activity_full.clone())),
        ]
    }
}

pub fn android_foreground(serial: &str) -> Result<Foreground> {
    let out = adb_out(serial, &["shell", "dumpsys", "activity", "activities"])?;
    let resumed = re!(
        r"(?:topResumedActivity|mResumedActivity|ResumedActivity)[:=].*?\{[^}]*?\s([\w.]+)/([\w.$]+)"
    );
    let mut found = resumed
        .captures(&out)
        .map(|m| (m[1].to_string(), m[2].to_string()));
    if found.is_none() {
        let out = adb_out(serial, &["shell", "dumpsys", "window"])?;
        found = re!(r"mCurrentFocus=.*?\s([\w.]+)/([\w.$]+)\}")
            .captures(&out)
            .map(|m| (m[1].to_string(), m[2].to_string()));
    }
    let Some((pkg, act)) = found else {
        return Ok(Foreground::default());
    };
    let full = if act.starts_with('.') {
        format!("{pkg}{act}")
    } else {
        act
    };
    Ok(Foreground {
        package: Some(pkg),
        activity: Some(full.rsplit('.').next().unwrap().to_string()),
        activity_full: Some(full),
    })
}

/// package의 맨 위 Activity에 붙은 Fragment (바깥부터 안쪽) (`android_fragments`).
pub fn android_fragments(serial: &str, package: Option<&str>) -> Result<Vec<String>> {
    let text = adb_out(serial, &["shell", "dumpsys", "activity", "top"])?;
    let Some(package) = package.filter(|p| !p.is_empty()) else {
        return Ok(Vec::new());
    };
    let prefix = format!("{package}/");
    let blocks: Vec<&str> = re!(r"\n\s*ACTIVITY ").split(&text).collect();
    let Some(mine) = blocks.iter().rev().find(|b| b.starts_with(&prefix)) else {
        return Ok(Vec::new());
    };
    let noise = re!(concat!(
        r"^(SupportRequestManagerFragment|RequestManagerFragment|ReportFragment|",
        r"LifecycleFragment|HolderFragment|ViewModelStoreFragment)$"
    ));
    let mut names: Vec<String> = Vec::new();
    for m in re!(r"^(\s*)#\d+: (\w+)\{[0-9a-f]+\}?[^\n]*", "m").captures_iter(mine) {
        let name = m[2].to_string();
        if py::re_match(noise, &name).is_some() || names.contains(&name) {
            continue;
        }
        names.push(name);
    }
    Ok(names)
}

/// (클래스 이름 끝, 덤프 타입). 위에서부터 먼저 맞는 것이에요.
const ANDROID_TYPE: [(&str, &str); 24] = [
    ("EditText", "TextField"),
    ("AutoCompleteTextView", "TextField"),
    ("Switch", "Switch"),
    ("SwitchCompat", "Switch"),
    ("SwitchMaterial", "Switch"),
    ("ToggleButton", "Switch"),
    ("CheckBox", "Switch"),
    ("RadioButton", "Switch"),
    ("ImageButton", "Button"),
    ("Button", "Button"),
    ("FloatingActionButton", "Button"),
    ("Chip", "Button"),
    ("ImageView", "Image"),
    ("TextView", "StaticText"),
    ("RecyclerView", "CollectionView"),
    ("GridView", "CollectionView"),
    ("ViewPager", "CollectionView"),
    ("ListView", "Table"),
    ("ScrollView", "ScrollView"),
    ("NestedScrollView", "ScrollView"),
    ("WebView", "WebView"),
    ("TabLayout", "TabBar"),
    ("BottomNavigationView", "TabBar"),
    ("NavigationBarView", "TabBar"),
];
const INTERACTIVE_TYPES: [&str; 5] = ["Button", "TextField", "SecureTextField", "Switch", "Cell"];

type XmlNode<'a, 'i> = roxmltree::Node<'a, 'i>;

fn attr<'a>(node: XmlNode<'a, '_>, name: &str) -> &'a str {
    node.attribute(name).unwrap_or("")
}

/// `node.iter("node")`: 자기 자신을 포함한 `node` 요소들(앞순서).
fn iter_nodes<'a, 'i>(node: XmlNode<'a, 'i>) -> impl Iterator<Item = XmlNode<'a, 'i>> {
    node.descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "node")
}

fn node_has_label(node: XmlNode) -> bool {
    !attr(node, "text").is_empty() || !attr(node, "content-desc").is_empty()
}

fn android_type(node: XmlNode) -> &'static str {
    let class = attr(node, "class");
    let cls = class.rsplit('.').next().unwrap();
    let mut t = ANDROID_TYPE
        .iter()
        .find(|(k, _)| cls.ends_with(k))
        .map(|(_, v)| *v)
        .unwrap_or("Other");
    if t == "TextField" && attr(node, "password") == "true" {
        t = "SecureTextField";
    }
    if matches!(t, "Other" | "StaticText" | "Image") && attr(node, "clickable") == "true" {
        // 글자가 둘 이상인 클릭 영역은 목록 행(Cell), 아이콘 하나 · 글자 하나면 버튼 (Compose는 클래스가 View뿐)
        let labeled = iter_nodes(node).filter(|n| node_has_label(*n)).count();
        t = if t == "Other" && labeled >= 2 {
            "Cell"
        } else {
            "Button"
        };
    }
    t
}

/// resource-id → 덤프 ID (`android_short_id`). 앱 id(com.app:id/loginButton)는 loginButton,
/// Compose testTag는 그대로, 프레임워크 id(android:id/button1)는 android.button1이에요.
pub fn android_short_id(rid: &str) -> String {
    match rid.split_once(":id/") {
        Some(("android", name)) => format!("android.{name}"),
        Some((_, name)) => name.to_string(),
        None => rid.to_string(),
    }
}

fn parse_bounds(b: &str) -> (i64, i64, i64, i64) {
    match py::re_match(re!(r"\[(-?\d+),(-?\d+)\]\[(-?\d+),(-?\d+)\]"), b) {
        Some(m) => {
            let n = |i: usize| m[i].parse::<i64>().unwrap_or(0);
            (n(1), n(2), n(3), n(4))
        }
        None => (0, 0, 0, 0),
    }
}

/// 화면 밀도 (`android_density`). Override가 있으면 마지막 값이에요.
pub fn android_density(serial: &str) -> Result<f64> {
    let out = adb_out(serial, &["shell", "wm", "density"])?;
    let last = re!(r"density: (\d+)")
        .captures_iter(&out)
        .last()
        .and_then(|m| m[1].parse::<f64>().ok());
    Ok(last.map(|v| v / 160.0).unwrap_or(1.0))
}

/// uiautomator dump XML (`android_ui_xml`). 화면이 계속 움직이면 실패하므로 몇 번 다시 해요.
pub fn android_ui_xml(serial: &str, retries: u64) -> Result<String> {
    let mut last = String::new();
    for i in 0..retries {
        let r = adb(
            serial,
            &[
                "shell",
                "uiautomator",
                "dump",
                "--compressed",
                ANDROID_DUMP_REMOTE,
            ],
            false,
            Some(Duration::from_secs(30)),
        )?;
        last = py::strip(&(r.stdout + &r.stderr)).to_string();
        if last.contains("dumped to") {
            let x = adb(
                serial,
                &["exec-out", "cat", ANDROID_DUMP_REMOTE],
                false,
                None,
            )?;
            if py::lstrip(&x.stdout).starts_with("<?xml") {
                return Ok(x.stdout);
            }
        }
        std::thread::sleep(Duration::from_secs(1 + i));
    }
    Err(Fail::new("화면 덤프 실패 (uiautomator dump)").hint(format!(
        "{}\n   애니메이션이 계속되는 화면이면 멈춘 뒤 다시, 다른 UiAutomator 세션(Appium 등)이 있으면 종료",
        tail_chars(&last, 300)
    )))
}

fn first_text(node: XmlNode) -> String {
    for n in iter_nodes(node) {
        let t = match attr(n, "text") {
            "" => attr(n, "content-desc"),
            t => t,
        };
        if !t.is_empty() {
            return t.replace('\n', " ");
        }
    }
    String::new()
}

/// 덤프 통계.
#[derive(Clone, Debug, Default)]
pub struct DumpStats {
    pub interactive: usize,
    pub with_id: usize,
    pub missing: Vec<String>,
}

/// uiautomator XML → (덤프 줄들, 통계) (`android_dump_lines`). iOS dump-ui와 같은 꼴이에요(좌표는 dp).
/// `screen`(가로, 세로 픽셀)을 주면 맨 위에 iOS처럼 `Application` 줄을 둬요.
pub fn android_dump_lines(
    xml: &str,
    target: Option<&str>,
    density: f64,
    screen: Option<(i64, i64)>,
) -> Result<(Vec<String>, DumpStats)> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| Fail::new(format!("화면 덤프 XML을 읽지 못했습니다: {e}")))?;
    let mut lines = Vec::new();
    let mut stats = DumpStats::default();
    let mut base_depth = 0;
    let target_text = target.map(String::from).unwrap_or_else(|| "None".into());
    if let Some((w, h)) = screen {
        lines.push(format!(
            "Application \"{target_text}\" @0,0 {}x{}",
            py::round_int(w as f64 / density),
            py::round_int(h as f64 / density)
        ));
        base_depth = 1;
    }
    let coord = |v: i64| py::round_int(v as f64 / density).to_string();

    fn visit(
        node: XmlNode,
        depth: usize,
        window: bool,
        target: Option<&str>,
        coord: &dyn Fn(i64) -> String,
        lines: &mut Vec<String>,
        stats: &mut DumpStats,
    ) {
        let children = || node.children().filter(|c| c.is_element());
        if node.tag_name().name() != "node" {
            for c in children() {
                visit(c, depth, true, target, coord, lines, stats);
            }
            return;
        }
        let pkg = attr(node, "package");
        if let Some(t) = target.filter(|t| !t.is_empty()) {
            if window && !pkg.is_empty() && pkg != t {
                lines.push(format!("# (다른 앱 창: {pkg})")); // 앱 위에 뜬 시스템 권한 대화상자 등
            }
        }
        let typ = android_type(node);
        let rid = android_short_id(attr(node, "resource-id"));
        let text = attr(node, "text");
        let desc = attr(node, "content-desc");
        let mut label = (if text.is_empty() { desc } else { text }).replace('\n', " ");
        if label.is_empty() && typ == "Button" && attr(node, "clickable") == "true" {
            label = first_text(node); // Compose 아이콘 버튼: 이름이 안쪽 아이콘의 설명에 있어요
        }
        let meaningful = !rid.is_empty()
            || !label.is_empty()
            || typ != "Other"
            || attr(node, "scrollable") == "true";
        if meaningful {
            let mut parts = vec![typ.to_string()];
            if !rid.is_empty() {
                parts.push(format!("#{rid}"));
            }
            if !label.is_empty() {
                parts.push(format!("\"{label}\""));
            }
            let hint = attr(node, "hint");
            if matches!(typ, "TextField" | "SecureTextField") && !hint.is_empty() && hint != label {
                parts.push(format!("value=\"{hint}\"")); // iOS 덤프처럼 빈 입력칸의 안내 문구는 value
            }
            if attr(node, "enabled") == "false" {
                parts.push("(disabled)".into());
            }
            if attr(node, "checked") == "true" || attr(node, "selected") == "true" {
                parts.push("(selected)".into());
            }
            let (x1, y1, x2, y2) = parse_bounds(attr(node, "bounds"));
            // 화면 끝에 걸린 칸은 음수가 나와요.
            parts.push(format!(
                "@{},{} {}x{}",
                coord(x1),
                coord(y1),
                coord((x2 - x1).max(0)),
                coord((y2 - y1).max(0))
            ));
            lines.push(format!("{}{}", "  ".repeat(depth), parts.join(" ")));
            if INTERACTIVE_TYPES.contains(&typ) {
                stats.interactive += 1;
                if !rid.is_empty() {
                    stats.with_id += 1;
                } else {
                    let name = if label.is_empty() {
                        first_text(node)
                    } else {
                        label.clone()
                    };
                    stats.missing.push(if name.is_empty() {
                        typ.to_string()
                    } else {
                        format!("{typ} \"{name}\"")
                    });
                }
            }
        }
        // 이름 없는 레이아웃 칸은 접어서 깊이를 늘리지 않아요.
        for c in children() {
            visit(
                c,
                if meaningful { depth + 1 } else { depth },
                false,
                target,
                coord,
                lines,
                stats,
            );
        }
    }

    visit(
        doc.root_element(),
        base_depth,
        false,
        target,
        &coord,
        &mut lines,
        &mut stats,
    );
    Ok((lines, stats))
}

fn ratio(with_id: usize, total: usize) -> i64 {
    if total == 0 {
        100
    } else {
        py::round_int(with_id as f64 * 100.0 / total as f64)
    }
}

/// `android dump`의 메타 정보.
#[derive(Clone, Debug)]
pub struct DumpMeta {
    pub package: Option<String>,
    pub foreground: Foreground,
    pub fragments: Vec<String>,
    pub interactive: usize,
    pub with_id: usize,
    pub density: f64,
}

/// 지금 화면 → iOS dump-ui와 같은 형식의 텍스트와 메타 정보 (`android_dump_text`).
pub fn android_dump_text(serial: &str, package: Option<&str>) -> Result<(String, DumpMeta)> {
    let fg = android_foreground(serial)?;
    let target = package
        .filter(|p| !p.is_empty())
        .map(String::from)
        .or_else(|| fg.package.clone());
    let density = android_density(serial)?;
    let xml = android_ui_xml(serial, 3)?;
    let screen = android_display_size(serial)?;
    let (lines, st) = android_dump_lines(&xml, target.as_deref(), density, Some(screen))?;
    let frags = android_fragments(serial, target.as_deref())?;
    let (total, with_id) = (st.interactive, st.with_id);
    let opt = |v: &Option<String>| v.clone().unwrap_or_else(|| "None".into());
    let mut header = vec![
        "# qakit dump-ui".to_string(),
        format!("# package: {}", opt(&target)),
        format!(
            "# activity: {}{}",
            fg.activity_full
                .clone()
                .filter(|a| !a.is_empty())
                .unwrap_or_else(|| "-".into()),
            if fg.package == target {
                String::new()
            } else {
                format!(" (앞 화면: {})", opt(&fg.package))
            }
        ),
        format!(
            "# fragments: {}",
            if frags.is_empty() {
                "-".to_string()
            } else {
                frags.join(" > ")
            }
        ),
        format!(
            "# interactive: {total}, with ID: {with_id} ({}%)",
            ratio(with_id, total)
        ),
        format!("# coords: dp (density {})", py::format_g(density)),
    ];
    if !st.missing.is_empty() {
        header.push(format!(
            "# missing ID: {}",
            st.missing
                .iter()
                .take(20)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    header.extend(lines);
    let meta = DumpMeta {
        package: target,
        foreground: fg,
        fragments: frags,
        interactive: total,
        with_id,
        density,
    };
    Ok((header.join("\n") + "\n", meta))
}

/// 실행기가 보낸 uiautomator 형식 XML → qakit 덤프 텍스트 (`android_format_dump`).
pub fn android_format_dump(
    xml: &str,
    package: Option<&str>,
    density: Option<f64>,
    activity: Option<&str>,
    fragments: Option<&[String]>,
    screen: Option<(i64, i64)>,
) -> Result<String> {
    let density = density.filter(|d| *d != 0.0);
    let (lines, st) = android_dump_lines(xml, package, density.unwrap_or(1.0), screen)?;
    let mut header = vec![
        "# qakit dump-ui".to_string(),
        format!("# package: {}", package.unwrap_or("None")),
    ];
    if let Some(a) = activity.filter(|a| !a.is_empty()) {
        header.push(format!("# activity: {a}"));
    }
    if let Some(f) = fragments {
        header.push(format!(
            "# fragments: {}",
            if f.is_empty() {
                "-".to_string()
            } else {
                f.join(" > ")
            }
        ));
    }
    header.push(format!(
        "# interactive: {}, with ID: {} ({}%)",
        st.interactive,
        st.with_id,
        ratio(st.with_id, st.interactive)
    ));
    header.push(format!(
        "# coords: dp (density {})",
        density.map(py::format_g).unwrap_or_else(|| "1".into())
    ));
    if !st.missing.is_empty() {
        header.push(format!(
            "# missing ID: {}",
            st.missing
                .iter()
                .take(20)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    header.extend(lines);
    Ok(header.join("\n") + "\n")
}

fn no_device() -> Fail {
    Fail::new("연결된 안드로이드 기기가 없습니다.").hint("qakit android boot")
}

/// `qakit android screen` (`cmd_android_screen`): 지금 화면이 어느 Activity · Fragment인지 (덤프 없이 빠르게).
pub fn cmd_android_screen(avd: Option<&str>, json: bool) -> Result<()> {
    let Some(serial) = android_serial(avd, false, false, None)? else {
        return Err(no_device());
    };
    let fg = android_foreground(&serial)?;
    if fg.package.is_none() {
        return Err(Fail::new(
            "앞에 있는 화면을 알 수 없습니다 (잠금 화면이거나 부팅 중)",
        ));
    }
    let frags = android_fragments(&serial, fg.package.as_deref())?;
    if json {
        let mut out = vec![("serial", Json::str(&serial))];
        out.extend(fg.pairs());
        out.push(("fragments", Json::strs(&frags)));
        println!("{}", Json::from_pairs(out).dumps(None));
        return Ok(());
    }
    base::info(&format!("기기: {serial}"));
    base::info(&format!("앱: {}", fg.package.as_deref().unwrap()));
    base::info(&format!(
        "Activity: {}",
        fg.activity_full.as_deref().unwrap_or("None")
    ));
    base::info(&format!(
        "Fragment: {}",
        if frags.is_empty() {
            "-".to_string()
        } else {
            frags.join(" > ")
        }
    ));
    Ok(())
}

/// `qakit android dump` 인자.
pub struct DumpArgs {
    pub avd: Option<String>,
    pub package: Option<String>,
    pub settle: f64,
    pub out: Option<String>,
    pub print: bool,
    pub json: bool,
}

/// `qakit android dump` (`cmd_android_dump`): 작업공간 없이 지금 화면 덤프 (앞에 있는 앱 기준).
pub fn cmd_android_dump(args: &DumpArgs) -> Result<()> {
    let Some(serial) = android_serial(args.avd.as_deref(), false, false, None)? else {
        return Err(no_device());
    };
    if args.settle != 0.0 {
        base::py_sleep(args.settle)?;
    }
    let (text, meta) = android_dump_text(&serial, args.package.as_deref())?;
    let out = args.out.as_deref().filter(|o| !o.is_empty());
    if let Some(out) = out {
        std::fs::write(out, &text).map_err(|e| Fail::new(format!("{out}: {e}")))?;
        base::ok(&format!("저장: {out}"));
    }
    if args.json {
        let doc = Json::from_pairs([
            ("serial", Json::str(&serial)),
            ("package", Json::opt_str(meta.package.clone())),
            ("activity", Json::opt_str(meta.foreground.activity.clone())),
            (
                "activityFull",
                Json::opt_str(meta.foreground.activity_full.clone()),
            ),
            ("fragments", Json::strs(&meta.fragments)),
            ("interactive", Json::int(meta.interactive as i64)),
            ("withId", Json::int(meta.with_id as i64)),
            ("density", Json::Float(meta.density)),
            ("elements", Json::List(crate::results::dump_elements(&text))),
        ]);
        println!("{}", doc.dumps(None));
    } else if out.is_none() || args.print {
        print!("{text}");
        let _ = std::io::stdout().flush();
    }
    Ok(())
}

/// 앱을 (fresh면 종료 후) 첫 화면으로 띄우고 화면이 뜰 때까지 기다려요 (`android_launch`, `am start -W`).
pub fn android_launch(serial: &str, package: &str, fresh: bool) -> Result<()> {
    let r = adb(
        serial,
        &[
            "shell",
            "cmd",
            "package",
            "resolve-activity",
            "--brief",
            "-a",
            "android.intent.action.MAIN",
            "-c",
            "android.intent.category.LAUNCHER",
            package,
        ],
        false,
        None,
    )?;
    let comp = py::splitlines(py::strip(&r.stdout))
        .last()
        .map(|s| s.to_string())
        .unwrap_or_default();
    if !comp.contains('/') {
        return Err(
            Fail::new(format!("{package}가 기기에 없거나 실행할 화면이 없습니다."))
                .hint("qakit build-app"),
        );
    }
    if fresh {
        adb(serial, &["shell", "am", "force-stop", package], false, None)?;
    }
    // 다른 앱 화면(브라우저 로그인 등)이 이 앱 작업 위에 남아 있으면 force-stop으로 안 닫혀요 → 작업째 비우고 시작
    let r = adb(
        serial,
        &[
            "shell",
            "am",
            "start",
            "-W",
            "--activity-clear-task",
            "-n",
            &comp,
        ],
        false,
        Some(Duration::from_secs(60)),
    )?;
    let both = r.stdout + &r.stderr;
    if both.contains("Error") {
        return Err(
            Fail::new(format!("앱 실행 실패: {comp}")).hint(tail_chars(py::strip(&both), 300))
        );
    }
    Ok(())
}

/// `qakit.yml` permissions 이름(iOS simctl privacy 이름과 같은 말) → 안드로이드 권한.
fn android_permissions(name: &str) -> Option<&'static [&'static str]> {
    Some(match name {
        "location" => &["ACCESS_FINE_LOCATION", "ACCESS_COARSE_LOCATION"],
        "location-always" => &[
            "ACCESS_FINE_LOCATION",
            "ACCESS_COARSE_LOCATION",
            "ACCESS_BACKGROUND_LOCATION",
        ],
        "notifications" => &["POST_NOTIFICATIONS"],
        "nearby" => &["BLUETOOTH_SCAN", "BLUETOOTH_CONNECT", "NEARBY_WIFI_DEVICES"],
        "camera" => &["CAMERA"],
        "microphone" => &["RECORD_AUDIO"],
        "photos" => &["READ_MEDIA_IMAGES", "READ_MEDIA_VIDEO"],
        "contacts" => &["READ_CONTACTS"],
        "calendar" => &["READ_CALENDAR", "WRITE_CALENDAR"],
        _ => return None,
    })
}

/// `qakit.yml` permissions를 미리 허용해요 (`android_grant_permissions`).
pub fn android_grant_permissions(ws: &Workspace, serial: &str) -> Result<()> {
    let mut granted: Vec<String> = Vec::new();
    for name in &ws.permissions {
        let name = name.py_str();
        if name == "background" {
            // 배터리 최적화 예외 → "항상 백그라운드에서 실행할까요?" 대화상자가 뜨지 않아요
            let plus = format!("+{}", ws.package);
            adb(
                serial,
                &["shell", "dumpsys", "deviceidle", "whitelist", &plus],
                false,
                None,
            )?;
            granted.push("배터리 최적화 예외".into());
            continue;
        }
        let perms: Vec<String> = match android_permissions(&name) {
            Some(p) => p.iter().map(|s| s.to_string()).collect(),
            None if name.contains('.') => vec![name.rsplit('.').next().unwrap().to_string()],
            None => {
                base::warn(&format!(
                    "알 수 없는 권한 이름: {name} (location·notifications·camera… 또는 android.permission.X)"
                ));
                continue;
            }
        };
        for perm in perms {
            let full = format!("android.permission.{perm}");
            let r = adb(
                serial,
                &["shell", "pm", "grant", &ws.package, &full],
                false,
                None,
            )?;
            if r.code == 0 {
                granted.push(perm);
            }
        }
    }
    if !granted.is_empty() {
        let mut unique: Vec<String> = Vec::new();
        for g in granted {
            if !unique.contains(&g) {
                unique.push(g);
            }
        }
        base::ok(&format!("권한 미리 허용: {}", unique.join(", ")));
    }
    Ok(())
}

/// 실행기 화면 서버에서 받은 JPEG 프레임을 그대로 표준 출력으로 (`cmd_android_frames`, qakit ui 내부용). 종료 코드예요.
pub fn cmd_android_frames(port: i64) -> i32 {
    use std::io::Read;
    use std::net::{SocketAddr, TcpStream};
    let addr = SocketAddr::from(([127, 0, 0, 1], port.clamp(0, 65535) as u16));
    let mut sock = match TcpStream::connect_timeout(&addr, Duration::from_secs(10)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!(
                "androidframes: 화면 서버에 연결하지 못함: {}",
                os_error_text(&e)
            );
            return 1;
        }
    };
    let _ = sock.set_read_timeout(Some(Duration::from_secs(15)));
    let mut out = std::io::stdout().lock();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        match sock.read(&mut buf) {
            Ok(0) => {
                eprintln!("androidframes: 화면 서버가 연결을 끊음 (실행기 종료?)");
                return 1;
            }
            Ok(n) => {
                if out.write_all(&buf[..n]).and_then(|_| out.flush()).is_err() {
                    return 0;
                }
            }
            Err(_) => return 0, // 시간 초과
        }
    }
}

/// 파이썬 `str(OSError)`: `[Errno 61] Connection refused`.
fn os_error_text(e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::TimedOut {
        return "timed out".into();
    }
    match e.raw_os_error() {
        Some(code) => {
            // SAFETY: strerror는 정적 문자열을 돌려줘요.
            let msg = unsafe { std::ffi::CStr::from_ptr(libc::strerror(code)) }
                .to_string_lossy()
                .into_owned();
            format!("[Errno {code}] {msg}")
        }
        None => e.to_string(),
    }
}

/// serial → (읽은 때, 화면 크기).
type DisplaySizes = HashMap<String, (Instant, (i64, i64))>;

static DISPLAY_SIZE: Mutex<Option<DisplaySizes>> = Mutex::new(None);

fn forget_display_size(serial: &str) {
    if let Some(map) = DISPLAY_SIZE.lock().unwrap().as_mut() {
        map.remove(serial);
    }
}

/// 지금 화면 크기(픽셀, 회전 반영) (`android_display_size`). 2초 동안 기억해요.
pub fn android_display_size(serial: &str) -> Result<(i64, i64)> {
    if let Some((at, size)) = DISPLAY_SIZE
        .lock()
        .unwrap()
        .get_or_insert_default()
        .get(serial)
    {
        if at.elapsed() < Duration::from_secs(2) {
            return Ok(*size);
        }
    }
    let out = adb_out(serial, &["shell", "dumpsys", "window", "displays"])?;
    let parse = |m: regex::Captures| -> Option<(i64, i64)> {
        Some((m[1].parse().ok()?, m[2].parse().ok()?))
    };
    let mut size = re!(r"\bcur=(\d+)x(\d+)").captures(&out).and_then(parse);
    if re!(r"\bcur=(\d+)x(\d+)").captures(&out).is_none() {
        let wm = adb_out(serial, &["shell", "wm", "size"])?;
        size = re!(r"(\d+)x(\d+)").captures(&wm).and_then(parse);
    }
    let size = size.unwrap_or((1080, 2400));
    DISPLAY_SIZE
        .lock()
        .unwrap()
        .get_or_insert_default()
        .insert(serial.to_string(), (Instant::now(), size));
    Ok(size)
}

/// 라이브 세션 직접 터치 (`android_touch`). 좌표는 화면 대비 0~1, kind는 tap · press(길게) · swipe(끌기)예요.
pub fn android_touch(serial: &str, kind: &str, pts: &[f64], secs: f64) -> Result<(bool, String)> {
    let (w, h) = android_display_size(serial)?;
    let px: Vec<String> = pts
        .iter()
        .enumerate()
        .map(|(i, v)| py::round_int(v * (if i % 2 == 0 { w } else { h }) as f64).to_string())
        .collect();
    let ms = ((secs * 1000.0) as i64).max(1).to_string();
    let mut cmd: Vec<&str> = vec!["shell"];
    match kind {
        "tap" => cmd.extend(["input", "tap", &px[0], &px[1]]),
        "press" => cmd.extend(["input", "swipe", &px[0], &px[1], &px[0], &px[1], &ms]),
        _ => {
            cmd.extend(["input", "swipe"]);
            cmd.extend(px.iter().take(4).map(String::as_str));
            cmd.push(&ms);
        }
    }
    let r = adb(
        serial,
        &cmd,
        false,
        Some(Duration::from_secs_f64((secs + 10.0).max(0.0))),
    )?;
    let good = r.code == 0 && py::strip(&r.stderr).is_empty();
    let detail = if good {
        "ok".to_string()
    } else {
        let src = if r.stderr.is_empty() {
            &r.stdout
        } else {
            &r.stderr
        };
        tail_chars(py::strip(src), 200)
    };
    Ok((good, detail))
}

/// 화면 방향 고정 (`android_set_orientation`): landscape(가로) · portrait(세로) · auto(기기 회전 따름).
pub fn android_set_orientation(serial: &str, orientation: Option<&str>) -> Result<()> {
    let orientation = orientation.unwrap_or("").to_lowercase();
    if orientation.is_empty() || orientation == "auto" {
        adb(
            serial,
            &[
                "shell",
                "settings",
                "put",
                "system",
                "accelerometer_rotation",
                "1",
            ],
            false,
            None,
        )?;
        return Ok(());
    }
    if orientation != "landscape" && orientation != "portrait" {
        return Err(Fail::new(format!(
            "화면 방향은 landscape·portrait·auto 중 하나: {orientation}"
        )));
    }
    let out = adb_out(serial, &["shell", "wm", "size"])?;
    let natural_landscape = re!(r"Physical size: (\d+)x(\d+)")
        .captures(&out)
        .is_some_and(|m| m[1].parse::<i64>().unwrap_or(0) > m[2].parse::<i64>().unwrap_or(0));
    let want_landscape = orientation == "landscape";
    let rotation = if natural_landscape == want_landscape {
        "0"
    } else {
        "1"
    };
    adb(
        serial,
        &[
            "shell",
            "settings",
            "put",
            "system",
            "accelerometer_rotation",
            "0",
        ],
        false,
        None,
    )?;
    adb(
        serial,
        &[
            "shell",
            "settings",
            "put",
            "system",
            "user_rotation",
            rotation,
        ],
        false,
        None,
    )?;
    forget_display_size(serial);
    let deadline = Instant::now() + Duration::from_secs(5); // 회전이 끝날 때까지 (화면 크기 가로 · 세로가 바뀜)
    while Instant::now() < deadline {
        let (w, h) = android_display_size(serial)?;
        if (w > h) == want_landscape {
            break;
        }
        forget_display_size(serial);
        std::thread::sleep(Duration::from_millis(300));
    }
    Ok(())
}

/// `qakit android rotate` (`cmd_android_rotate`).
pub fn cmd_android_rotate(avd: Option<&str>, orientation: &str) -> Result<()> {
    let Some(serial) = android_serial(avd, false, false, None)? else {
        return Err(no_device());
    };
    android_set_orientation(&serial, Some(orientation))?;
    let (w, h) = android_display_size(&serial)?;
    base::ok(&format!("화면 방향: {orientation} ({w}x{h})"));
    Ok(())
}

/// 에뮬레이터의 화면 키보드 앱. 꺼 두면 입력칸에 포커스가 가도 키보드가 뜨지 않아요.
const SOFT_KEYBOARDS: [&str; 2] = [
    "com.google.android.inputmethod.latin",
    "com.android.inputmethod.latin",
];

/// 에뮬레이터 화면 키보드 켜기 · 끄기 (`android_soft_keyboard`, `qakit.yml keyboard: show | hide`). 실기기는 건드리지 않아요.
pub fn android_soft_keyboard(serial: &str, show: bool) -> Result<()> {
    if !serial.starts_with("emulator-") {
        return Ok(());
    }
    let installed = adb_out(serial, &["shell", "pm", "list", "packages"])?;
    let disabled = adb_out(serial, &["shell", "pm", "list", "packages", "-d"])?;
    let installed_words = py::split_whitespace(&installed);
    for pkg in SOFT_KEYBOARDS {
        let entry = format!("package:{pkg}");
        if !installed_words.contains(&entry.as_str()) {
            continue;
        }
        let is_off = disabled.contains(&entry);
        if show && is_off {
            adb(serial, &["shell", "pm", "enable", pkg], false, None)?;
            base::info(&format!("화면 키보드 켬 ({pkg})"));
        } else if !show && !is_off {
            adb(
                serial,
                &["shell", "pm", "disable-user", "--user", "0", pkg],
                false,
                None,
            )?;
            base::info("화면 키보드 끔 — 시험 중 버튼을 가리지 않게 (qakit.yml keyboard: show 로 켬, Mac 키보드 입력은 됨)");
        }
    }
    Ok(())
}

/// 라이브 화면 크기 (`live_frame_size`): 안드로이드는 긴 변, iOS(simscreen)는 가로 폭(px). `QAKIT_LIVE_SIZE`로 바꿔요.
pub fn live_frame_size(platform: &str) -> i64 {
    if let Some(v) = std::env::var("QAKIT_LIVE_SIZE")
        .ok()
        .and_then(|v| py::strip(&v).parse::<i64>().ok())
    {
        if (320..=3000).contains(&v) {
            return v;
        }
    }
    if platform == "android" {
        1280
    } else {
        900
    }
}

// ─────────────────────────────── 로그 · 크래시 · 네트워크 ───────────────────────────────
// 앱 로그는 uid로 걸러요(pid는 재실행 · 크래시 뒤 바뀜). 크래시는 crash 버퍼, ANR은 system 버퍼(ActivityManager).
// 네트워크는 앱이 OkHttp HttpLoggingInterceptor로 남긴 줄을 읽어요. 보통 debug 빌드에만 있어요.

const LOG_LEVELS: &str = "VDIWEFA";
const HTTP_TAGS: [&str; 3] = ["okhttp.OkHttpClient", "OkHttp", "OkHttpClient"];

fn logcat_re() -> &'static Regex {
    re!(r"^(\d\d-\d\d \d\d:\d\d:\d\d\.\d+)\s+(\d+)\s+(\d+)\s+([VDIWEFA])\s+(.*?)\s*: ?(.*)$")
}

fn logcat_match(line: &str) -> Option<regex::Captures<'_>> {
    py::re_match(logcat_re(), line)
}

/// 결과 폴더에 남기기 전에 인증 값을 가려요 (`log_redact`). secrets.txt 값은 masker가 따로 가려요.
pub fn log_redact(line: &str) -> String {
    let rules: [(&Regex, &str); 3] = [
        (
            re!(
                r"(?i)\b(authorization|proxy-authorization|cookie|set-cookie|x-api-key|[\w-]*token)\s*:\s*\S.*"
            ),
            "${1}: •••",
        ),
        (
            re!(r#"(?i)("[\w-]*(?:token|password|passwd|secret|cookie)[\w-]*"\s*:\s*)"[^"]*""#),
            "${1}\"•••\"",
        ),
        (
            re!(r"(?i)\b((?:access|refresh|id)_?token=)[^&\s]+"),
            "${1}•••",
        ),
    ];
    let mut line = line.to_string();
    for (rx, rep) in rules {
        line = rx.replace_all(&line, rep).into_owned();
    }
    line
}

/// 앱 uid (`android_app_uid`).
pub fn android_app_uid(serial: &str, pkg: &str) -> Result<Option<String>> {
    let out = adb(
        serial,
        &["shell", "pm", "list", "packages", "-U", pkg],
        false,
        Some(Duration::from_secs(20)),
    )?
    .stdout;
    for line in py::splitlines(&out) {
        if let Some(m) = py::re_match(re!(r"package:(\S+) uid:(\d+)"), py::strip(line)) {
            if &m[1] == pkg {
                return Ok(Some(m[2].to_string()));
            }
        }
    }
    Ok(None)
}

/// 기기 시각 (`android_device_time`, logcat -T에 넣을 epoch 초.밀리초).
pub fn android_device_time(serial: &str) -> Result<Option<String>> {
    let out = adb(
        serial,
        &["shell", "date", "+%s.%3N"],
        false,
        Some(Duration::from_secs(10)),
    )?
    .stdout;
    let t = py::strip(&out);
    Ok(re!(r"^(?:\d+\.\d{3})\z").is_match(t).then(|| t.to_string()))
}

/// `90s` · `10m` · `2h` → 기기 기준 그 시각 (`parse_since`). 숫자만 쓰면 분이에요.
pub fn parse_since(text: &str, serial: &str) -> Result<Option<String>> {
    let Some(m) = re!(r"^(?:(\d+(?:\.\d+)?)([smh]?))\z").captures(py::strip(text)) else {
        return Err(Fail::new(format!(
            "--since 형식: 30s, 10m, 2h (받은 값: {text})"
        )));
    };
    let unit = match &m[2] {
        "s" => 1.0,
        "h" => 3600.0,
        _ => 60.0,
    };
    let sec = m[1].parse::<f64>().unwrap_or(0.0) * unit;
    Ok(android_device_time(serial)?
        .map(|now| format!("{:.3}", now.parse::<f64>().unwrap_or(0.0) - sec)))
}

/// 로그 세 버퍼 (`android_logcat`): (앱 로그 줄, crash 버퍼 줄, system 버퍼 줄).
pub fn android_logcat(
    serial: &str,
    pkg: &str,
    since: Option<&str>,
    tail: Option<i64>,
) -> Result<(Vec<String>, Vec<String>, Vec<String>)> {
    let mut base_args: Vec<&str> = vec!["shell", "logcat", "-d", "-v", "threadtime"];
    if let Some(s) = since.filter(|s| !s.is_empty()) {
        base_args.extend(["-T", s]);
    }
    let lines = |text: String| -> Vec<String> {
        py::splitlines(&text)
            .into_iter()
            .map(String::from)
            .collect()
    };
    let uid = android_app_uid(serial, pkg)?;
    let mut app = match uid {
        Some(uid) => {
            let flag = format!("--uid={uid}");
            let mut args = base_args.clone();
            args.push(&flag);
            lines(adb(serial, &args, false, Some(Duration::from_secs(60)))?.stdout)
        }
        None => Vec::new(),
    };
    app.retain(|l| !l.starts_with("--------- beginning of"));
    if let Some(t) = tail.filter(|t| *t != 0) {
        app = py_tail(&app, t);
    }
    let mut crash_args = base_args.clone();
    crash_args.extend(["-b", "crash"]);
    let crash = lines(adb(serial, &crash_args, false, Some(Duration::from_secs(30)))?.stdout);
    let mut system_args = base_args.clone();
    system_args.extend(["-b", "system"]);
    let system = lines(adb(serial, &system_args, false, Some(Duration::from_secs(30)))?.stdout);
    Ok((app, crash, system))
}

/// 크래시 · ANR 글이 이 앱 것인지 (`_owns`). com.app이 com.app.debug에 걸리지 않게요.
fn owns(text: &str, pkg: &str) -> bool {
    let p = regex::escape(pkg);
    py::re_static(
        &format!(r"(?:Process: {p},|>>> {p} <<<|Cmdline: {p}(?:\s|$)|ANR in {p}(?:\s|$|\())"),
        "",
    )
    .is_match(text)
}

/// 네트워크 요약.
#[derive(Clone, Debug, Default)]
pub struct HttpReport {
    pub requests: usize,
    pub failed: Vec<String>,
}

impl HttpReport {
    pub fn logged(&self) -> bool {
        self.requests > 0
    }

    fn to_json(&self) -> Json {
        Json::from_pairs([
            ("requests", Json::int(self.requests as i64)),
            ("failed", Json::strs(&self.failed)),
            ("logged", Json::Bool(self.logged())),
        ])
    }
}

/// 로그 보고서 (`android_log_report`의 결과).
#[derive(Clone, Debug, Default)]
pub struct LogReport {
    pub crashes: Vec<Vec<String>>,
    pub anrs: Vec<Vec<String>>,
    pub lines: usize,
    /// (횟수, 첫 줄), 많은 순
    pub errors: Vec<(usize, String)>,
    pub http: HttpReport,
}

/// 로그 줄 → 보고서 (`android_log_report`).
pub fn android_log_report(
    app: &[String],
    crash: &[String],
    system: &[String],
    pkg: &str,
) -> LogReport {
    // 크래시: FATAL EXCEPTION(자바) · *** *** ***(네이티브)에서 시작해 같은 pid 줄을 모아요
    let mut crashes: Vec<Vec<String>> = Vec::new();
    let mut cur_pid: Option<String> = None;
    let mut open = false;
    for line in crash {
        let m = logcat_match(line);
        let (msg, pid) = match &m {
            Some(m) => (m[6].to_string(), Some(m[2].to_string())),
            None => (line.clone(), None),
        };
        if msg.contains("FATAL EXCEPTION") || msg.starts_with("*** *** ***") {
            crashes.push(vec![line.clone()]);
            cur_pid = pid;
            open = true;
        } else if open && pid == cur_pid {
            crashes.last_mut().unwrap().push(line.clone());
        }
    }
    crashes.retain(|c| owns(&c.join("\n"), pkg));
    // ANR: ActivityManager의 "ANR in <앱>"과 바로 뒤 같은 스레드의 설명 줄
    let mut anrs = Vec::new();
    for (i, line) in system.iter().enumerate() {
        if owns(line, pkg) && line.contains("ANR in") {
            let m = logcat_match(line);
            let mut block = vec![line.clone()];
            for nxt in system.iter().skip(i + 1).take(11) {
                let n = logcat_match(nxt);
                match (&m, &n) {
                    (Some(m), Some(n)) if n[3] == m[3] => block.push(nxt.clone()),
                    _ => break,
                }
            }
            anrs.push(block);
        }
    }
    // 오류: E/F 줄, 숫자를 지운 문장이 같으면 한 번만 (횟수)
    let mut errors: Vec<((String, String), (usize, String))> = Vec::new();
    for line in app {
        let Some(m) = logcat_match(line) else {
            continue;
        };
        if matches!(&m[4], "E" | "F") && !HTTP_TAGS.contains(&&m[5]) {
            let key = (
                m[5].to_string(),
                head_chars(&re!(r"\d+").replace_all(&m[6], "#"), 160),
            );
            match errors.iter_mut().find(|(k, _)| *k == key) {
                Some((_, (n, _))) => *n += 1,
                None => errors.push((key, (1, line.clone()))),
            }
        }
    }
    let mut errors: Vec<(usize, String)> = errors.into_iter().map(|(_, v)| v).collect();
    errors.sort_by_key(|e| std::cmp::Reverse(e.0));
    // 네트워크 (OkHttp 로그)
    let mut http = HttpReport::default();
    let mut last_req: HashMap<String, String> = HashMap::new();
    for line in app {
        let Some(m) = logcat_match(line) else {
            continue;
        };
        if !HTTP_TAGS.contains(&&m[5]) {
            continue;
        }
        let (msg, tid) = (&m[6], m[3].to_string());
        if let Some(q) = py::re_match(
            re!(r"^--> (GET|POST|PUT|DELETE|PATCH|HEAD|OPTIONS) (\S+)"),
            msg,
        ) {
            http.requests += 1;
            last_req.insert(tid, format!("{} {}", &q[1], &q[2]));
        } else if let Some(r) =
            py::re_match(re!(r"^<-- (\d{3})\b.*?(https?://\S+).*?\((\d+)ms"), msg)
        {
            if r[1].parse::<i64>().unwrap_or(0) >= 400 {
                http.failed
                    .push(format!("{}  {}  {} ({}ms)", &m[1], &r[1], &r[2], &r[3]));
            }
        } else if let Some(f) = py::re_match(re!(r"^<-- HTTP FAILED: (.*)"), msg) {
            http.failed.push(format!(
                "{}  실패  {} — {}",
                &m[1],
                last_req.get(&tid).map(String::as_str).unwrap_or("?"),
                head_chars(&f[1], 160)
            ));
        }
    }
    LogReport {
        crashes,
        anrs,
        lines: app.len(),
        errors,
        http,
    }
}

/// 난독화(R8) 빌드의 mapping.txt (`android_mapping_file`, 크래시 스택 복원용).
pub fn android_mapping_file(ws: &Workspace) -> Option<PathBuf> {
    let mut base = ws.app_dir()?;
    for part in ws.module.trim_matches(':').split(':') {
        base.push(part);
    }
    let base = base.join("build").join("outputs").join("mapping");
    let mut cands = vec![base.join(&ws.variant).join("mapping.txt")];
    let mut nested: Vec<PathBuf> = std::fs::read_dir(&base)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join(&ws.variant).join("mapping.txt"))
        .filter(|p| p.exists())
        .collect();
    nested.sort();
    cands.extend(nested);
    cands.into_iter().find(|c| c.is_file())
}

/// R8 retrace로 난독화된 스택을 원래 이름으로 (`android_retrace`). 실패하면 원래 줄이에요.
pub fn android_retrace(mapping: Option<&Path>, lines: &[String]) -> Vec<String> {
    let (Some(tool), Some(mapping)) = (android_tool("retrace"), mapping) else {
        return lines.to_vec();
    };
    let Ok(env) = android_env(None) else {
        return lines.to_vec();
    };
    let input = lines.join("\n") + "\n";
    let mapping_text = mapping.display().to_string();
    let Ok(r) = base::capture(
        &[&tool, &mapping_text],
        Some(&input),
        Some(&env),
        None,
        Some(Duration::from_secs(120)),
        false,
    ) else {
        return lines.to_vec();
    };
    let out: Vec<String> = py::splitlines(r.stdout.trim_end_matches('\n'))
        .into_iter()
        .filter(|l| !l.starts_with("Waiting for stack-trace input"))
        .map(String::from)
        .collect();
    if r.code == 0 && !out.is_empty() {
        out
    } else {
        lines.to_vec()
    }
}

fn log_msg(line: &str) -> String {
    logcat_match(line)
        .map(|m| m[6].to_string())
        .unwrap_or_else(|| line.to_string())
}

/// 보고서 → 요약에 넣을 줄 (`android_report_lines`). 없으면 빈 목록이에요.
pub fn android_report_lines(
    rep: &LogReport,
    indent: &str,
    max_errors: usize,
    mapping: Option<&Path>,
) -> Vec<String> {
    let mut out = Vec::new();
    for c in py_tail(&rep.crashes, 2) {
        let body = if mapping.is_some() {
            android_retrace(mapping, &c)
        } else {
            c.clone()
        };
        let msgs: Vec<String> = body.iter().map(|l| log_msg(l)).collect();
        out.push(format!(
            "{indent}💥 앱 크래시 ({}번){}",
            rep.crashes.len(),
            if mapping.is_some() && body != c {
                " — mapping으로 복원"
            } else {
                ""
            }
        ));
        out.extend(msgs.iter().take(25).map(|m| format!("{indent}   {m}")));
        if msgs.len() > 25 {
            out.push(format!("{indent}   …({}줄 더)", msgs.len() - 25));
        }
    }
    for a in py_tail(&rep.anrs, 1) {
        out.push(format!("{indent}⏳ ANR (응답 없음, {}번)", rep.anrs.len()));
        out.extend(
            a.iter()
                .take(8)
                .map(|l| format!("{indent}   {}", log_msg(l))),
        );
    }
    if !rep.http.failed.is_empty() {
        out.push(format!(
            "{indent}🌐 실패한 요청 {}개 / 전체 {}개",
            rep.http.failed.len(),
            rep.http.requests
        ));
        out.extend(
            py_tail(&rep.http.failed, 8)
                .iter()
                .map(|x| format!("{indent}   {}", log_redact(x))),
        );
    }
    if !rep.errors.is_empty() && max_errors > 0 {
        out.push(format!(
            "{indent}앱 오류 로그 (E) {}줄 — 많은 순",
            rep.errors.iter().map(|(n, _)| n).sum::<usize>()
        ));
        for (n, line) in rep.errors.iter().take(max_errors) {
            let text = match logcat_match(line) {
                Some(m) => format!("{}: {}", &m[5], &m[6]),
                None => line.clone(),
            };
            let count = format!("×{n}");
            out.push(format!(
                "{indent}   {count:<5} {}",
                head_chars(&log_redact(&text), 200)
            ));
        }
    }
    out
}

/// `qakit android logs` 인자.
pub struct LogsArgs {
    pub workspace: Option<String>,
    pub avd: Option<String>,
    pub package: Option<String>,
    pub since: Option<String>,
    pub lines: i64,
    pub follow: bool,
    pub level: Option<String>,
    /// `--grep`을 옮긴 정규식(대소문자 무시). 뒤돌아보기 · 뒤 참조는 `fancy-regex`가 받아요(Q14).
    pub grep: Option<crate::py::PyRegex>,
    pub crash: bool,
    pub net: bool,
    pub json: bool,
}

/// 로그를 볼 대상 (`_logs_target`): (serial, 패키지, 작업공간).
fn logs_target(args: &LogsArgs) -> Result<(String, String, Option<Workspace>)> {
    let explicit = args.workspace.as_deref().filter(|w| !w.is_empty());
    let cwd = std::env::current_dir().unwrap_or_default();
    let mut ws = None;
    if explicit.is_some() || cwd.ancestors().any(|d| d.join("qakit.yml").exists()) {
        ws = Some(base::find_workspace(explicit)?);
    }
    if ws.as_ref().is_some_and(|w| w.platform != "android") {
        ws = None;
    }
    let avd = args
        .avd
        .clone()
        .filter(|a| !a.is_empty())
        .or_else(|| ws.as_ref().map(|w| w.emulator.clone()));
    let Some(serial) = android_serial(avd.as_deref(), false, false, None)? else {
        return Err(no_device());
    };
    let mut pkg = args.package.clone().filter(|p| !p.is_empty()).or_else(|| {
        ws.as_ref()
            .map(|w| w.package.clone())
            .filter(|p| !p.is_empty())
    });
    if pkg.is_none() {
        pkg = android_foreground(&serial)?.package;
    }
    let Some(pkg) = pkg.filter(|p| !p.is_empty()) else {
        return Err(Fail::new("어느 앱의 로그인지 모릅니다.")
            .hint("--package <앱 패키지> 또는 작업공간 폴더에서 실행"));
    };
    Ok((serial, pkg, ws))
}

/// 텍스트 모드(`universal newlines`)로 읽은 한 줄들.
fn universal_lines(raw: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(raw);
    let text = text.strip_suffix('\n').unwrap_or(&text);
    let text = text.strip_suffix('\r').unwrap_or(text);
    text.split('\r').map(String::from).collect()
}

/// `qakit android logs` (`cmd_android_logs`): 기본은 최근 줄, --crash 크래시 · ANR만, --net 네트워크만, -f 실시간.
pub fn cmd_android_logs(args: &LogsArgs) -> Result<()> {
    let (serial, pkg, ws) = logs_target(args)?;
    let secrets = ws.as_ref().map(|w| w.secrets()).unwrap_or_default();
    let masker = base::masker(&secrets);
    let mask = |s: &str| {
        if ws.is_some() {
            masker(s)
        } else {
            s.to_string()
        }
    };
    let min_level = args
        .level
        .as_deref()
        .and_then(|l| LOG_LEVELS.find(l))
        .unwrap_or(0);
    let keep = |line: &str| -> bool {
        let m = logcat_match(line);
        if let Some(m) = &m {
            if LOG_LEVELS.find(&m[4]).unwrap_or(0) < min_level {
                return false;
            }
        }
        if args.net && !m.as_ref().is_some_and(|m| HTTP_TAGS.contains(&&m[5])) {
            return false;
        }
        args.grep.as_ref().is_none_or(|g| g.is_match(line))
    };

    if args.follow {
        let Some(uid) = android_app_uid(&serial, &pkg)? else {
            return Err(Fail::new(format!("{pkg}가 설치돼 있지 않습니다.")));
        };
        base::info(&format!("{pkg} 로그 (uid {uid}, 끝내려면 Ctrl-C)"));
        let tool = require_tool("adb")?;
        let flag = format!("--uid={uid}");
        let mut child = std::process::Command::new(&tool)
            .args([
                "-s",
                &serial,
                "logcat",
                "-v",
                "threadtime",
                "-T",
                "1",
                &flag,
            ])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| Fail::new(e.to_string()))?;
        let _guard = base::children::track(child.id());
        let mut reader = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut raw = Vec::new();
        loop {
            raw.clear();
            match reader.read_until(b'\n', &mut raw) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    for line in universal_lines(&raw) {
                        if keep(&line) {
                            println!("{}", mask(&log_redact(&line)));
                            let _ = std::io::stdout().flush();
                        }
                    }
                }
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        return Ok(());
    }
    let since = match args.since.as_deref().filter(|s| !s.is_empty()) {
        Some(s) => parse_since(s, &serial)?,
        None => None,
    };
    let (app, crash, system) = android_logcat(&serial, &pkg, since.as_deref(), None)?;
    let rep = android_log_report(&app, &crash, &system, &pkg);
    let mapping = ws
        .as_ref()
        .filter(|w| w.variant != "debug")
        .and_then(android_mapping_file);
    if args.json {
        let doc = Json::from_pairs([
            ("serial", Json::str(&serial)),
            ("package", Json::str(&pkg)),
            ("lines", Json::int(rep.lines as i64)),
            (
                "crashes",
                Json::List(
                    rep.crashes
                        .iter()
                        .map(|c| Json::strs(&android_retrace(mapping.as_deref(), c)))
                        .collect(),
                ),
            ),
            (
                "anrs",
                Json::List(rep.anrs.iter().map(|a| Json::strs(a)).collect()),
            ),
            (
                "errors",
                Json::List(
                    rep.errors
                        .iter()
                        .map(|(n, l)| {
                            Json::from_pairs([
                                ("count", Json::int(*n as i64)),
                                ("line", Json::str(log_redact(l))),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("http", rep.http.to_json()),
        ]);
        println!("{}", doc.dumps(Some(1)));
        return Ok(());
    }
    if args.crash {
        let only = LogReport {
            errors: Vec::new(),
            http: HttpReport {
                failed: Vec::new(),
                ..rep.http.clone()
            },
            ..rep.clone()
        };
        let lines = android_report_lines(&only, "", 8, mapping.as_deref());
        if lines.is_empty() {
            let since_text = args
                .since
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| format!(" (최근 {s})"))
                .unwrap_or_default();
            println!("크래시·ANR 없음{since_text}");
        } else {
            println!("{}", mask(&lines.join("\n")));
        }
        return Ok(());
    }
    if app.is_empty() {
        let installed = android_app_uid(&serial, &pkg)?.is_some();
        base::warn(&format!(
            "{pkg} 로그가 없습니다{}{}",
            if installed {
                ""
            } else {
                " (설치돼 있지 않음)"
            },
            if ws.as_ref().is_some_and(|w| w.variant == "debug") {
                " — 작업공간 기본은 debug 빌드입니다. release 앱이면 --build release"
            } else {
                ""
            }
        ));
    }
    let mut shown: Vec<String> = app.iter().filter(|l| keep(l)).cloned().collect();
    if since.is_none() {
        shown = py_tail(&shown, args.lines);
    }
    for l in &shown {
        println!("{}", mask(&log_redact(l)));
    }
    if args.net && !rep.http.logged() {
        base::warn("OkHttp 로그가 없습니다 — 보통 debug 빌드만 HttpLoggingInterceptor를 켭니다 (--build release면 안 보임)");
    }
    let summary = android_report_lines(&rep, "", if args.net { 0 } else { 5 }, mapping.as_deref());
    if !summary.is_empty() && args.grep.is_none() {
        println!("\n── 요약");
        println!("{}", mask(&summary.join("\n")));
    }
    let _ = std::io::stdout().flush();
    Ok(())
}

// ─────────────────────────────── 라이브 화면 H.264 ───────────────────────────────

/// Annex-B 바이트 → (끝난 NAL 목록, 남은 바이트) (`h264_nals`). 시작 코드는 00 00 01 / 00 00 00 01이에요.
pub fn h264_nals(buf: &[u8]) -> (Vec<Vec<u8>>, Vec<u8>) {
    let find = |from: usize| -> Option<usize> {
        (from..buf.len().saturating_sub(2))
            .find(|&j| buf[j] == 0 && buf[j + 1] == 0 && buf[j + 2] == 1)
    };
    let mut starts = Vec::new();
    let mut i = find(0);
    while let Some(at) = i {
        starts.push(at + 3);
        i = find(at + 3);
    }
    if starts.len() < 2 {
        let rest = if starts.is_empty() {
            buf[buf.len().saturating_sub(3)..].to_vec()
        } else {
            buf.to_vec()
        };
        return (Vec::new(), rest);
    }
    let mut nals = Vec::new();
    for pair in starts.windows(2) {
        let mut nal = &buf[pair[0]..pair[1] - 3];
        while let [rest @ .., 0] = nal {
            nal = rest; // 다음 시작 코드 앞의 00(4바이트 시작 코드)은 버려요
        }
        if !nal.is_empty() {
            nals.push(nal.to_vec());
        }
    }
    let last = *starts.last().unwrap();
    let from = if last >= 4 && buf[last - 4] == 0 {
        last - 4
    } else {
        last - 3
    };
    (nals, buf[from..].to_vec())
}

// ─────────────────────────────── 작업공간 doctor · dump-ui (4단계) ───────────────────────────────

/// 작업공간(platform: android)의 `qakit dump-ui` (`android_dump_ui_ws`). `--attach`가 아니면 앱을 새로 띄워요.
pub fn android_dump_ui_ws(ws: &mut Workspace, args: &crate::setup::DumpUiArgs) -> Result<String> {
    let serial = android_serial(Some(&ws.emulator), true, false, None)?.unwrap_or_default();
    if !args.attach {
        if ws.package.is_empty() {
            return Err(Fail::new("qakit.yml에 app.packageName이 없습니다."));
        }
        android_launch(&serial, &ws.package, true)?;
    }
    let mask = base::masker(&ws.secrets());
    let package = (!ws.package.is_empty()).then_some(ws.package.as_str());
    let Some(wait_id) = args.wait_id.as_deref().filter(|w| !w.is_empty()) else {
        base::py_sleep(args.settle.as_f64().unwrap_or(0.0))?;
        let (text, _) = android_dump_text(&serial, package)?;
        return Ok(mask(&text));
    };
    let re = py::re(&format!(r"#{}(\s|$)", regex::escape(wait_id)), "m")
        .map_err(|e| Fail::new(e.to_string()))?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let (text, _) = android_dump_text(&serial, package)?;
        if re.is_match(&text) {
            return Ok(mask(&text));
        }
        if Instant::now() > deadline {
            return Err(Fail::new(format!(
                "{wait_id}가 20초 안에 나타나지 않았습니다."
            )));
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// 작업공간(platform: android)의 `qakit doctor` (`android_doctor_ws`).
pub fn android_doctor_ws(ws: &Workspace, c: &mut crate::setup::Checker) -> Result<()> {
    let timeout = Some(c.timeout);
    let (rows, avds, devs) = android_doctor_lines(timeout)?;
    for (good, okmsg, badmsg, hint) in rows {
        c.check(
            good,
            &okmsg,
            &badmsg,
            (!hint.is_empty()).then_some(hint.as_str()),
        );
    }
    let gradle_root = ws.app_dir();
    let root_text = gradle_root
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "None".into());
    let is_gradle = gradle_root.as_ref().is_some_and(|r| {
        r.is_dir()
            && ["settings.gradle", "settings.gradle.kts"]
                .iter()
                .any(|n| r.join(n).exists())
    });
    c.check(
        is_gradle,
        &format!("Gradle 프로젝트: {root_text}"),
        &format!("Gradle 프로젝트 아님: {root_text}"),
        Some("qakit.yml의 app.project에 settings.gradle(.kts)가 있는 폴더를 적으세요"),
    );
    c.check(
        !ws.package.is_empty(),
        &format!("packageName: {}", ws.package),
        "app.packageName 비어 있음",
        None,
    );
    if let Some(avds) = &avds {
        c.check(
            avds.contains(&ws.emulator),
            &format!("에뮬레이터(AVD): {}", ws.emulator),
            &format!("AVD '{}' 없음", ws.emulator),
            Some(&format!("qakit android setup --avd {}", ws.emulator)),
        );
    }
    let t = c.timeout;
    let wait = secs(timeout);
    let mut serial = None;
    if avds.as_ref().is_some_and(|a| a.contains(&ws.emulator)) && devs.is_some() {
        match android_serial(Some(&ws.emulator), false, false, wait) {
            Ok(s) => serial = s,
            Err(RunError::Timeout) => c.check(
                false,
                "",
                &format!(
                    "실행 중인 에뮬레이터 확인 못 함 — {t}초 안에 답이 없음 (adb emu avd name)"
                ),
                Some(&format!(
                    "잠시 뒤 다시 qakit doctor — 계속 느리면 --timeout {}",
                    t * 3
                )),
            ),
            Err(e) => return Err(e.into()),
        }
    }
    if let (Some(serial), false) = (serial.filter(|s| !s.is_empty()), ws.package.is_empty()) {
        let tool = android_tool("adb").unwrap_or_else(|| "adb".into());
        match base::capture(
            &[&tool, "-s", &serial, "shell", "pm", "path", &ws.package],
            None,
            None,
            None,
            wait,
            false,
        ) {
            Ok(r) => c.check(
                r.stdout.starts_with("package:"),
                "대상 앱 설치됨",
                "대상 앱이 기기에 없음",
                Some("qakit build-app"),
            ),
            Err(RunError::Timeout) => c.check(
                false,
                "",
                &format!("대상 앱 설치 확인 못 함 — {t}초 안에 답이 없음 (adb shell pm path)"),
                Some(&format!(
                    "잠시 뒤 다시 qakit doctor — 계속 느리면 --timeout {}",
                    t * 3
                )),
            ),
            Err(e) => return Err(e.into()),
        }
    }
    println!();
    if c.problems > 0 {
        return Err(Fail::new(format!("문제 {}개", c.problems))
            .hint("위 → 안내대로 고친 뒤 다시 qakit doctor"));
    }
    base::ok("모두 정상");
    Ok(())
}

// ─────────────────────────────── 상주 실행기 (AndroidRunner, UiAutomator2) ───────────────────────────────
// iOS 상주 실행기와 같은 HTTP 명령(/ping /step /dump /run /launch /reset /stop). 기기 안 127.0.0.1:7912에 열고
// adb forward로 붙어요. 그래서 serve_request · run_via_serve는 그대로 써요.

pub const ANDROID_RUNNER_DEVICE_PORT: u16 = 7912;
pub const ANDROID_FRAME_DEVICE_PORT: u16 = 7913;
pub const ANDROID_RUNNER_TEST: &str =
    "com.qakit.runner.test/androidx.test.runner.AndroidJUnitRunner";

pub fn android_runner_dir() -> PathBuf {
    base::kit_dir().join("AndroidRunner")
}

pub fn android_runner_build() -> PathBuf {
    base::build_dir().join("android-runner")
}

/// 실행기 소스 해시 (`android_runner_hash`): 빌드 · 설치 · 상주 실행기 재시작 판단에 써요.
pub fn android_runner_hash() -> String {
    let dir = android_runner_dir();
    let mut files = base::rglob(&dir);
    base::sort_paths(&mut files);
    let mut h = crate::hash::Sha1::new();
    for f in files {
        let rel = f.strip_prefix(&dir).unwrap_or(&f);
        if !f.is_file()
            || rel
                .components()
                .any(|c| c.as_os_str() == "build" || c.as_os_str() == ".gradle")
        {
            continue;
        }
        h.update(rel.display().to_string().as_bytes());
        h.update(&std::fs::read(&f).unwrap_or_default());
    }
    h.hexdigest()
}

/// 실행기 APK 두 개를 소스가 바뀌었을 때만 빌드해요 (`ensure_android_runner_built`).
pub fn ensure_android_runner_built() -> Result<(PathBuf, PathBuf)> {
    let build = android_runner_build();
    let (app_apk, test_apk) = (build.join("runner.apk"), build.join("runner-test.apk"));
    let stamp = build.join("hash");
    let h = android_runner_hash();
    if app_apk.exists()
        && test_apk.exists()
        && std::fs::read_to_string(&stamp).ok().as_deref() == Some(h.as_str())
    {
        return Ok((app_apk, test_apk));
    }
    if android_java_home(None)?.is_none() || android_sdk_root().is_none() {
        return Err(
            Fail::new("안드로이드 실행기를 빌드할 JDK·SDK가 없습니다.").hint("qakit android setup")
        );
    }
    base::info("안드로이드 실행기 빌드 중 (처음에는 Gradle을 받느라 몇 분 걸립니다)…");
    let gradle_dir = base::writable_src(&["AndroidRunner"])?.join("AndroidRunner");
    let env = android_env(None)?;
    let r = base::capture(
        &[
            "./gradlew",
            "-q",
            "--console=plain",
            ":runner:assembleDebug",
            ":runner:assembleDebugAndroidTest",
        ],
        None,
        Some(&env),
        Some(&gradle_dir),
        None,
        false,
    )?;
    if r.code != 0 {
        return Err(Fail::new("안드로이드 실행기 빌드 실패")
            .hint(tail_chars(&format!("{}{}", r.stdout, r.stderr), 1500)));
    }
    let out = gradle_dir
        .join("runner")
        .join("build")
        .join("outputs")
        .join("apk");
    base::mkdirs(&build)?;
    let copy = |a: PathBuf, b: &Path| {
        std::fs::copy(a, b)
            .map(|_| ())
            .map_err(|e| Fail::new(e.to_string()))
    };
    copy(out.join("debug").join("runner-debug.apk"), &app_apk)?;
    copy(
        out.join("androidTest")
            .join("debug")
            .join("runner-debug-androidTest.apk"),
        &test_apk,
    )?;
    base::write_file(&stamp, &h)?;
    base::ok("안드로이드 실행기 빌드됨");
    Ok((app_apk, test_apk))
}

/// 실행기를 기기에 설치해요 (`ensure_android_runner_installed`).
pub fn ensure_android_runner_installed(serial: &str) -> Result<()> {
    let (app_apk, test_apk) = ensure_android_runner_built()?;
    let h = android_runner_hash();
    let stamp = crate::run::serve_dir().join(format!("{serial}.android-runner"));
    let installed = adb(
        serial,
        &["shell", "pm", "list", "instrumentation"],
        false,
        None,
    )?
    .stdout;
    if std::fs::read_to_string(&stamp).ok().as_deref() == Some(h.as_str())
        && installed.contains("com.qakit.runner.test")
    {
        return Ok(());
    }
    base::info("기기에 실행기 설치 중…");
    for apk in [&app_apk, &test_apk] {
        let r = adb(
            serial,
            &["install", "-r", "-t", &apk.display().to_string()],
            false,
            Some(Duration::from_secs(180)),
        )?;
        if !r.stdout.contains("Success") {
            return Err(Fail::new(format!(
                "실행기 설치 실패: {}",
                apk.file_name().unwrap().to_string_lossy()
            ))
            .hint(tail_chars(
                py::strip(&format!("{}{}", r.stdout, r.stderr)),
                400,
            )));
        }
    }
    base::mkdirs(&crate::run::serve_dir())?;
    base::write_file(&stamp, &h)
}

/// 기기에 앱이 깔려 있는지 (`android_app_installed`).
pub fn android_app_installed(serial: &str, package: &str) -> Result<bool> {
    Ok(adb(serial, &["shell", "pm", "path", package], false, None)?
        .stdout
        .starts_with("package:"))
}

/// 기기에 남은 실행기를 끝내요 (`android_runner_kill`). 기기 안 실행기가 살아 있으면 새 am instrument가 부딪쳐요.
pub fn android_runner_kill(serial: &str) {
    let _ = adb(
        serial,
        &["shell", "am", "force-stop", "com.qakit.runner"],
        false,
        None,
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match adb(serial, &["shell", "pidof", "com.qakit.runner"], false, None) {
            Ok(r) if !py::strip(&r.stdout).is_empty() => {
                std::thread::sleep(Duration::from_millis(200))
            }
            _ => break,
        }
    }
}

/// 안드로이드 상주 실행기를 띄우고 `/ping`이 될 때까지 기다려요 (`android_serve_start`). iOS와 같은 상태 파일을 써요.
pub fn android_serve_start(ws: &Workspace, serial: &str, idle: i64, launch: bool) -> Result<Json> {
    use crate::run::{self, ServeError};
    let dir = run::serve_dir();
    base::mkdirs(&dir)?;
    if ws.package.is_empty() {
        return Err(Fail::new("qakit.yml에 app.packageName이 없습니다."));
    }
    if !android_app_installed(serial, &ws.package)? {
        return Err(Fail::new(format!(
            "기기({serial})에 {}가 설치되어 있지 않습니다.",
            ws.package
        ))
        .hint("qakit build-app"));
    }
    ensure_android_runner_installed(serial)?;
    android_runner_kill(serial);
    if !ws.orientation.is_empty() {
        android_set_orientation(serial, Some(&ws.orientation))?;
    }
    android_soft_keyboard(serial, ws.keyboard == "show")?;
    let token = run::new_token();
    let forward = |device_port: u16| -> Result<i64> {
        let r = adb(
            serial,
            &["forward", "tcp:0", &format!("tcp:{device_port}")],
            true,
            None,
        )?;
        py::strip(&r.stdout)
            .parse()
            .map_err(|_| Fail::new(format!("adb forward 결과를 읽지 못했습니다: {}", r.stdout)))
    };
    let port = forward(ANDROID_RUNNER_DEVICE_PORT)?;
    let frame_port = forward(ANDROID_FRAME_DEVICE_PORT)?;
    let log = dir.join(format!("{serial}.log"));
    let tool = require_tool("adb")?;
    let (idle_s, rp, fp, fs) = (
        idle.to_string(),
        ANDROID_RUNNER_DEVICE_PORT.to_string(),
        ANDROID_FRAME_DEVICE_PORT.to_string(),
        live_frame_size("android").to_string(),
    );
    let cmd = [
        tool.as_str(),
        "-s",
        serial,
        "shell",
        "am",
        "instrument",
        "-w",
        "-e",
        "port",
        &rp,
        "-e",
        "token",
        &token,
        "-e",
        "package",
        &ws.package,
        "-e",
        "idle",
        &idle_s,
        "-e",
        "launch",
        if launch { "1" } else { "0" },
        "-e",
        "framePort",
        &fp,
        "-e",
        "frameSize",
        &fs,
        "-e",
        "class",
        "com.qakit.runner.ServeTest",
        ANDROID_RUNNER_TEST,
    ];
    base::info("상주 실행기 시작 중 (안드로이드)…");
    let started_at = Instant::now();
    let mut child = run::spawn_session(&cmd, None, &log)?;
    let probe = Json::from_pairs([("port", Json::int(port)), ("token", Json::str(&token))]);
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if Instant::now() >= deadline {
            run::killpg(child.id());
            return Err(Fail::new("상주 실행기가 120초 안에 준비되지 않았습니다.")
                .hint(format!("로그: {}", log.display())));
        }
        match run::serve_request(&probe, "/ping", None, 5.0) {
            Ok(res) if res.get_truthy("ok") => break,
            Ok(_) | Err(ServeError::Timeout) | Err(ServeError::Connection(_)) => {}
        }
        if let Ok(Some(_)) = child.try_wait() {
            let kept = dir.join(format!("{serial}.failed.log"));
            let _ = std::fs::copy(&log, &kept);
            let text = py::read_text_lossy(&log).unwrap_or_default();
            let lines = py::splitlines(py::strip(&text));
            let tail = lines[lines.len().saturating_sub(12)..].join("\n   ");
            return Err(Fail::new(
                "상주 실행기가 시작되지 않았습니다. 다시 실행하면 새로 띄웁니다.",
            )
            .hint(format!("{tail}\n   전체 로그: {}", kept.display())));
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    let secrets = Json::Dict(
        ws.secrets()
            .into_iter()
            .map(|(k, v)| (k, Json::Str(v)))
            .collect(),
    );
    let _ = run::serve_request(
        &probe,
        "/config",
        Some(&Json::from_pairs([("secrets", secrets)])),
        10.0,
    );
    let st = Json::from_pairs([
        ("udid", Json::str(serial)),
        ("platform", Json::str("android")),
        ("pid", Json::int(child.id() as i64)),
        ("port", Json::int(port)),
        ("framePort", Json::int(frame_port)),
        ("token", Json::str(&token)),
        ("workspace", Json::str(ws.root.display().to_string())),
        ("bundleId", Json::str(&ws.package)),
        ("runnerHash", Json::str(android_runner_hash())),
        ("attachOnly", Json::Bool(!launch)),
        ("started", Json::str(base::iso_now())),
        ("log", Json::str(log.display().to_string())),
    ]);
    base::write_file(&run::serve_state_file(serial), st.dumps(Some(2)))?;
    std::mem::forget(child);
    base::ok(&format!(
        "상주 실행기 준비됨 (포트 {port}, {:.0}초)",
        started_at.elapsed().as_secs_f64()
    ));
    Ok(st)
}

/// 실행기 응답의 XML(화면 구조, dump: 단계 파일)을 덤프 텍스트로 바꿔요 (`android_convert_response`). iOS 응답은 그대로예요.
pub fn android_convert_response(mut res: Json) -> Json {
    if !res.is_dict() || res.get("density").is_none() {
        return res;
    }
    let screen = match (res.get("screenW"), res.get("screenH")) {
        (Some(w), Some(h)) if w.truthy() && h.truthy() => Some((
            w.as_f64().unwrap_or(0.0) as i64,
            h.as_f64().unwrap_or(0.0) as i64,
        )),
        _ => None,
    };
    let package = res.get_str("package").map(String::from);
    let density = res.get("density").and_then(Json::as_f64);
    if let Some(xml) = res.get("xml").filter(|x| x.truthy()).map(Json::py_str) {
        res.remove("xml");
        if let Ok(dump) = android_format_dump(&xml, package.as_deref(), density, None, None, screen)
        {
            res.set("dump", Json::Str(dump));
        }
    }
    if let Some(Json::Dict(files)) = res.get("files").cloned() {
        let mut out = Vec::new();
        for (k, v) in files {
            let v = match v.as_str().and_then(|s| s.strip_prefix("@xml ")) {
                Some(xml) => {
                    android_format_dump(xml, package.as_deref(), density, None, None, screen)
                        .map(Json::Str)
                        .unwrap_or(v)
                }
                None => v,
            };
            out.push((k, v));
        }
        res.set("files", Json::Dict(out));
    }
    res
}

/// 저장된 화면 덤프에서 본 ID (`android_seen_ids`, coverage용).
pub fn android_seen_ids(ws: &Workspace) -> std::collections::BTreeSet<String> {
    let mut ids = std::collections::BTreeSet::new();
    let mut files = vec![ws.results_dir.join("ui-dump.txt")];
    files.extend(base::glob_sorted(&ws.results_dir.join("dumps"), ".txt"));
    for f in files {
        if let Ok(text) = py::read_text(&f) {
            for e in crate::ui_data::parse_dump(&text).elements {
                if let Some(id) = e.id.filter(|i| !i.is_empty()) {
                    ids.insert(id);
                }
            }
        }
    }
    ids
}

// ─────────────────────────────── 앱 빌드 · 설치 (qakit build-app) ───────────────────────────────

/// `:app:assembleDebug` 꼴 (`android_gradle_task`).
pub fn android_gradle_task(ws: &Workspace) -> String {
    let module = ws.module.trim_matches(':');
    let mut chars = ws.variant.chars();
    let first: String = chars
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    format!(":{module}:assemble{first}{}", chars.as_str())
}

/// 빌드 결과에서 variant의 APK와 applicationId (`android_find_apk`).
pub fn android_find_apk(ws: &Workspace) -> (Option<PathBuf>, Option<String>) {
    let Some(mut out) = ws.app_dir() else {
        return (None, None);
    };
    for part in ws.module.trim_matches(':').split(':') {
        out.push(part);
    }
    let out = out.join("build").join("outputs").join("apk");
    let mut best: Option<(PathBuf, Option<String>, f64)> = None;
    for meta in base::rglob(&out) {
        if meta.file_name().is_none_or(|n| n != "output-metadata.json") {
            continue;
        }
        let Some(data) = std::fs::read_to_string(&meta)
            .ok()
            .and_then(|t| Json::loads(&t))
        else {
            continue;
        };
        if data.get_str("variantName") != Some(ws.variant.as_str()) {
            continue;
        }
        for el in data
            .get("elements")
            .and_then(Json::as_list)
            .into_iter()
            .flatten()
        {
            let apk = meta
                .parent()
                .unwrap()
                .join(el.get_str("outputFile").unwrap_or_default());
            let Ok(m) = std::fs::metadata(&apk) else {
                continue;
            };
            let mt = crate::results::st_mtime(&m);
            if best.as_ref().is_none_or(|b| mt > b.2) {
                best = Some((apk, data.get_str("applicationId").map(String::from), mt));
            }
        }
    }
    match best {
        Some((a, id, _)) => (Some(a), id),
        None => (None, None),
    }
}

/// Gradle로 앱을 빌드하고 에뮬레이터에 설치한 뒤 권한을 미리 허용해요 (`android_build_app`).
pub fn android_build_app(ws: &mut Workspace) -> Result<()> {
    let _ = std::fs::create_dir(&ws.results_dir);
    let gradle_root = ws.app_dir();
    let gradlew = gradle_root.as_ref().map(|r| r.join("gradlew"));
    if gradlew.as_ref().is_none_or(|g| !g.exists()) {
        return Err(Fail::new(format!(
            "Gradle 프로젝트가 아닙니다 (gradlew 없음): {}",
            gradle_root
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "None".into())
        ))
        .hint("qakit.yml app.project에 settings.gradle(.kts)가 있는 폴더"));
    }
    let gradle_root = gradle_root.unwrap();
    if android_java_home(None)?.is_none() {
        return Err(Fail::new("JDK가 없습니다.").hint("qakit android setup"));
    }
    let serial = crate::device::ensure_booted(ws)?;
    let task = android_gradle_task(ws);
    base::info(&format!(
        "앱 빌드 중: {task} — 처음엔 라이브러리를 받느라 몇 분 걸립니다"
    ));
    let log_path = ws.results_dir.join("build-app.log");
    let mut state = crate::results::app_state(ws);
    let mut status_args = vec!["status".to_string(), "--porcelain".into(), "--".into()];
    status_args.extend(crate::results::app_pathspec(ws));
    let before = crate::results::git(&gradle_root, &status_args);
    let started = Instant::now();
    let env = android_env(None)?;
    let log = std::fs::File::create(&log_path).map_err(|e| Fail::new(e.to_string()))?;
    let code = {
        let mut command = std::process::Command::new("./gradlew");
        command
            .args(["--console=plain", &task])
            .current_dir(&gradle_root)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdout(log.try_clone().map_err(|e| Fail::new(e.to_string()))?)
            .stderr(log);
        let mut child = command.spawn().map_err(|e| Fail::new(e.to_string()))?;
        let _track = base::children::track(child.id());
        let status = child.wait().map_err(|e| Fail::new(e.to_string()))?;
        status.code().unwrap_or(1)
    };
    let text = py::read_text_lossy(&log_path).unwrap_or_default();
    let after = crate::results::git(&gradle_root, &status_args);
    if before.is_some() && after != before {
        base::warn(&format!(
            "빌드 중 앱 레포 파일이 바뀌었습니다: {}",
            crate::setup::changed_files(&before, &after).join(", ")
        ));
    }
    if code != 0 {
        let lines = py::splitlines(&text);
        let errors: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|l| l.starts_with("e: ") || l.contains("error:"))
            .collect();
        let why: Vec<&str> = match lines.iter().position(|l| l.contains("What went wrong")) {
            Some(i) => lines[i + 1..(i + 4).min(lines.len())].to_vec(),
            None => Vec::new(),
        };
        let picked = crate::build::unique(errors.iter().take(12).chain(why.iter()));
        let hint = if picked.is_empty() {
            format!("로그: {}", log_path.display())
        } else {
            picked.join("\n   ")
        };
        return Err(Fail::new("앱 빌드 실패").hint(hint));
    }
    base::ok(&format!(
        "빌드 완료 ({:.0}초)",
        started.elapsed().as_secs_f64()
    ));
    let (apk, app_id) = android_find_apk(ws);
    let Some(apk) = apk else {
        return Err(Fail::new(format!(
            "빌드 결과에서 {} APK를 찾지 못했습니다.",
            ws.variant
        ))
        .hint("qakit.yml app.module·app.variant 확인"));
    };
    if let Some(app_id) = app_id.filter(|a| !a.is_empty()) {
        if !ws.package.is_empty() && app_id != ws.package {
            return Err(Fail::new(format!(
                "빌드한 앱({app_id})이 qakit.yml packageName({})과 다릅니다.",
                ws.package
            ))
            .hint("debug 빌드는 applicationIdSuffix(.debug 등)가 붙을 수 있습니다 — app.packageName을 맞추세요"));
        }
    }
    crate::run::serve_stop(&serial, None, true, false);
    let name = apk.file_name().unwrap().to_string_lossy().into_owned();
    let size = std::fs::metadata(&apk).map(|m| m.len()).unwrap_or(0) >> 20;
    base::info(&format!("설치 중: {name} ({size}MB) → {serial}"));
    let r = adb(
        &serial,
        &["install", "-r", "-t", &apk.display().to_string()],
        false,
        Some(Duration::from_secs(900)),
    )?;
    if !r.stdout.contains("Success") {
        let msg = py::strip(&format!("{}{}", r.stdout, r.stderr)).to_string();
        let hint = msg.contains("INSTALL_FAILED_UPDATE_INCOMPATIBLE").then(|| {
            format!(
                "다른 키로 서명된 같은 앱이 있습니다 → adb -s {serial} uninstall {} 뒤 다시 (앱 데이터가 지워짐)",
                ws.package
            )
        });
        return Err(Fail::new("설치 실패").hint(format!(
            "{}{}",
            tail_chars(&msg, 400),
            hint.map(|h| format!("\n   → {h}")).unwrap_or_default()
        )));
    }
    base::ok(&format!("설치: {name} → {serial}"));
    android_grant_permissions(ws, &serial)?;
    state.set("installedOn", Json::str(&serial));
    state.set("apk", Json::str(apk.display().to_string()));
    crate::results::save_state(ws, &ws.state_name, &state)
}

/// run 하나의 로그(보고서와 매핑 파일).
pub struct RunLogs {
    pub rep: LogReport,
    pub mapping: Option<PathBuf>,
}

/// run 하나의 로그를 결과 폴더에 (`logcat.txt`, `crash.txt`) 남기고 보고서를 돌려줘요 (`android_collect_run_logs`).
pub fn android_collect_run_logs(
    ws: &Workspace,
    serial: &str,
    since: Option<&str>,
    rd: &Path,
    mask: &dyn Fn(&str) -> String,
) -> Option<RunLogs> {
    let since = since.filter(|s| !s.is_empty())?;
    // 파이썬은 `fail`이 문구를 쓴 뒤 SystemExit를 잡아 None을 돌려줘요. 같은 문구를 쓰고 넘어가요.
    let (app, crash, system) = match android_logcat(serial, &ws.package, Some(since), None) {
        Ok(logs) => logs,
        Err(fail) => {
            fail.report();
            return None;
        }
    };
    let rep = android_log_report(&app, &crash, &system, &ws.package);
    let mapping = if ws.variant != "debug" {
        android_mapping_file(ws)
    } else {
        None
    };
    let text: Vec<String> = app.iter().map(|l| log_redact(l)).collect();
    let _ = std::fs::write(
        rd.join("logcat.txt"),
        format!("{}\n", mask(&text.join("\n"))),
    );
    if !rep.crashes.is_empty() || !rep.anrs.is_empty() {
        let mut blocks: Vec<Vec<String>> = rep
            .crashes
            .iter()
            .map(|c| android_retrace(mapping.as_deref(), c))
            .collect();
        blocks.extend(rep.anrs.iter().cloned());
        let joined: Vec<String> = blocks.iter().map(|b| b.join("\n")).collect();
        let _ = std::fs::write(
            rd.join("crash.txt"),
            format!("{}\n", mask(&joined.join("\n\n"))),
        );
    }
    Some(RunLogs { rep, mapping })
}

/// AI 직접 터치용 (`AndroidTouch`): `send("tap|press|swipe …")`. 좌표는 0~1이에요.
pub struct AndroidTouch {
    pub serial: String,
}

impl AndroidTouch {
    pub fn send(&self, cmd: &str) -> Result<(bool, String)> {
        let p: Vec<&str> = py::split_whitespace(cmd);
        let nums = |r: std::ops::Range<usize>| -> Option<Vec<f64>> {
            r.map(|i| p.get(i).and_then(|v| py::parse_float(v)))
                .collect()
        };
        match p.first().copied() {
            Some("tap") => {
                if let Some(v) = nums(1..3) {
                    return android_touch(&self.serial, "tap", &v, 0.06);
                }
            }
            Some("press") => {
                if let Some(v) = nums(1..4) {
                    return android_touch(&self.serial, "press", &v[..2], v[2]);
                }
            }
            Some("swipe") => {
                if let Some(v) = nums(1..6) {
                    return android_touch(&self.serial, "swipe", &v[..4], v[4]);
                }
            }
            _ => {}
        }
        Ok((false, format!("모르는 터치 명령: {cmd}")))
    }
}

/// 작은 JPEG 한 장 (`android_shot_jpeg`): screencap PNG를 sips로 줄여 JPEG로. 실패하면 `None`이에요.
pub fn android_shot_jpeg(serial: &str, width: u32) -> Option<Vec<u8>> {
    let tool = require_tool("adb").ok()?;
    let out = std::process::Command::new(&tool)
        .args(["-s", serial, "exec-out", "screencap", "-p"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() || !out.stdout.starts_with(b"\x89PNG") {
        return None;
    }
    let src = base::mkstemp(".png").ok()?;
    let dst = src.with_extension("jpg");
    let result = (|| {
        std::fs::write(&src, &out.stdout).ok()?;
        let good = std::process::Command::new("sips")
            .args([
                "-s",
                "format",
                "jpeg",
                "-s",
                "formatOptions",
                "70",
                "--resampleWidth",
            ])
            .arg(width.to_string())
            .arg(&src)
            .arg("--out")
            .arg(&dst)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .ok()?
            .success();
        if good {
            std::fs::read(&dst).ok()
        } else {
            None
        }
    })();
    let _ = std::fs::remove_file(&src);
    let _ = std::fs::remove_file(&dst);
    result
}
