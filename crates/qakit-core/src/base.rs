//! 작업공간 · 설정 · 출력 · 실행 유틸 (`lib/qakit/00_base.py`).
//!
//! 파이썬은 `fail()`이 프로세스를 끝내지만, 여기서는 앱이 같은 프로세스에서 부르므로 [`Fail`]을 돌려주고
//! 명령(`qakit-cli`)이 [`Fail::report`]로 찍은 뒤 끝내요.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::android::ANDROID_AVD;
use crate::py;
use crate::yaml::{self, Map, Value};

// ─────────────────────────────── 도구 폴더 ───────────────────────────────

/// qakit 도구 폴더. 실행 파일 위치에서 위로 올라가며 `VERSION`이 있는 첫 폴더예요(D-16).
/// 저장소의 `target/<타깃>/release/qakit`, 커밋한 `bin/qakit`, 앱 번들 안 `kit/bin/qakit`이 같은 규칙으로 찾아요.
/// 앱 실행 파일(`QA Kit.app/Contents/MacOS/qakit-app`)은 옆 `Contents/Resources/kit`을 봐요.
pub fn kit_dir() -> &'static Path {
    static KIT: OnceLock<PathBuf> = OnceLock::new();
    KIT.get_or_init(|| {
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.canonicalize().ok())
            .unwrap_or_default();
        exe.ancestors()
            .skip(1)
            .find_map(|dir| {
                let bundled = dir.join("Resources").join("kit");
                if dir.join("VERSION").is_file() {
                    Some(dir.to_path_buf())
                } else if bundled.join("VERSION").is_file() {
                    Some(bundled)
                } else {
                    None
                }
            })
            .unwrap_or_else(|| exe.parent().map(Path::to_path_buf).unwrap_or_default())
    })
}

/// qakit이 빌드 결과를 쓰는 곳 (`_work_dir`). `QAKIT_HOME`, 쓸 수 있는 도구 폴더, `~/Library/Application Support/qakit` 순이에요.
/// 앱 번들 안 도구 폴더는 쓸 수 있어도 쓰지 않아요(서명이 깨져요).
pub fn work_dir_for(kit: &Path) -> PathBuf {
    if let Some(env) = std::env::var_os("QAKIT_HOME").filter(|v| !v.is_empty()) {
        return resolve(
            &expand_user(&env.to_string_lossy()),
            &std::env::current_dir().unwrap_or_default(),
        );
    }
    let in_app = kit.display().to_string().contains(".app/Contents/");
    if !in_app && is_writable(kit) {
        return kit.to_path_buf();
    }
    home_dir()
        .join("Library")
        .join("Application Support")
        .join("qakit")
}

pub fn work_dir() -> &'static Path {
    static WORK: OnceLock<PathBuf> = OnceLock::new();
    WORK.get_or_init(|| work_dir_for(kit_dir()))
}

fn is_writable(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: 널로 끝나는 경로를 넘기고 결과 코드만 읽어요.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

// ─────────────────────────────── 출력 ───────────────────────────────

static INFO_TO_STDERR: AtomicBool = AtomicBool::new(false);

/// 안내 문구를 stderr로 보내요 (`qakit mcp`의 `sys.stdout = sys.stderr`). stdout은 JSON-RPC 줄만 나가야 해요.
pub fn set_info_to_stderr(on: bool) {
    INFO_TO_STDERR.store(on, Ordering::Relaxed);
}

pub fn info(msg: &str) {
    if INFO_TO_STDERR.load(Ordering::Relaxed) {
        eprintln!("{msg}");
        return;
    }
    println!("{msg}");
    let _ = std::io::stdout().flush();
}

pub fn ok(msg: &str) {
    info(&format!("✅ {msg}"));
}

pub fn warn(msg: &str) {
    info(&format!("⚠️  {msg}"));
}

/// 실패의 기본 종료 코드. `qakit run`은 2로 바꿔요(앱 판정 실패가 아닌 실패는 환경 · 설정 문제).
static FAIL_CODE: AtomicI32 = AtomicI32::new(1);

pub fn set_fail_code(code: i32) {
    FAIL_CODE.store(code, Ordering::Relaxed);
}

/// 파이썬 `fail(msg, hint, code)`가 끝내며 내던 것. 찍고 끝내는 일은 부른 쪽이 해요.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fail {
    pub msg: String,
    pub hint: Option<String>,
    pub code: Option<i32>,
}

impl Fail {
    pub fn new(msg: impl Into<String>) -> Self {
        Fail {
            msg: msg.into(),
            hint: None,
            code: None,
        }
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn code(mut self, code: i32) -> Self {
        self.code = Some(code);
        self
    }

    pub fn exit_code(&self) -> i32 {
        self.code
            .unwrap_or_else(|| FAIL_CODE.load(Ordering::Relaxed))
    }

    /// 문구 없이 끝내기 (파이썬 `sys.exit(code)`).
    pub fn exit(code: i32) -> Self {
        Fail::new("").code(code)
    }

    /// stderr 문구. 앞서 찍은 stdout 줄보다 먼저 나오지 않게 stdout을 먼저 비워요.
    pub fn report(&self) {
        let _ = std::io::stdout().flush();
        if self.msg.is_empty() && self.hint.is_none() {
            return;
        }
        eprintln!("❌ {}", self.msg);
        if let Some(hint) = self.hint.as_deref().filter(|h| !h.is_empty()) {
            eprintln!("   → {hint}");
        }
    }
}

pub type Result<T> = std::result::Result<T, Fail>;

// ─────────────────────────────── 경로 ───────────────────────────────

/// `os.path.expanduser`: 맨 앞 `~`와 `~/`만 HOME으로 바꿔요.
pub fn expand_user(path: &str) -> PathBuf {
    if path == "~" {
        return home_dir();
    }
    if let Some(rest) = path.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    PathBuf::from(path)
}

/// 파이썬 3.9 `Path.resolve()`(strict=False): 있는 부분의 심볼릭 링크는 풀고, 없는 부분은 글자 그대로 이어요.
/// 상대 경로는 `cwd` 기준이에요.
pub fn resolve(path: &Path, cwd: &Path) -> PathBuf {
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    let mut out = PathBuf::from("/");
    resolve_into(&mut out, &full, 0);
    out
}

fn resolve_into(out: &mut PathBuf, path: &Path, depth: usize) {
    for component in path.components() {
        match component {
            Component::RootDir => *out = PathBuf::from("/"),
            Component::CurDir | Component::Prefix(_) => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(name) => {
                let candidate = out.join(name);
                match std::fs::read_link(&candidate) {
                    Ok(target) if depth < 40 => {
                        if target.is_absolute() {
                            *out = PathBuf::from("/");
                        }
                        resolve_into(out, &target, depth + 1);
                    }
                    _ => *out = candidate,
                }
            }
        }
    }
}

/// 파이썬 `expand(path, base)`: 값이 거짓이면 없음, 아니면 `~`를 풀고 base 기준 절대 경로로 바꿔요.
pub fn expand(value: &Value, base: &Path) -> Option<PathBuf> {
    if !value.truthy() {
        return None;
    }
    Some(resolve(&expand_user(&value.py_str()), base))
}

// ─────────────────────────────── 작업공간 ───────────────────────────────

/// `--build debug|release`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildMode {
    Debug,
    Release,
}

impl BuildMode {
    pub fn as_str(self) -> &'static str {
        match self {
            BuildMode::Debug => "debug",
            BuildMode::Release => "release",
        }
    }
}

/// `qakit.yml`을 읽은 작업공간 (`class Workspace`). 파이썬이 값을 그대로 두는 필드는 [`Value`]로 둬요.
#[derive(Clone, Debug)]
pub struct Workspace {
    pub root: PathBuf,
    pub config_path: PathBuf,
    pub cfg: Map,
    pub name: Value,
    pub project: Option<PathBuf>,
    pub scheme: Value,
    pub configuration: Value,
    pub build_args: Vec<String>,
    pub bundle_id: Value,
    pub simulator: String,
    pub platform: String,
    pub module: String,
    pub variant: String,
    pub package: String,
    pub emulator: String,
    pub orientation: String,
    pub keyboard: String,
    pub language: Option<Value>,
    pub locale: Option<Value>,
    pub permissions: Vec<Value>,
    pub secrets_path: Option<PathBuf>,
    pub autoid: Value,
    pub precheck: Option<Value>,
    pub swiftui: String,
    pub sync_mode: Value,
    pub worktree_base: String,
    pub worktree_update: String,
    pub id_sources: Vec<Option<PathBuf>>,
    pub id_allow: Vec<String>,
    pub app_override: bool,
    pub slim: bool,
    pub slim_explicit: bool,
    pub stock_simulator: String,
    pub build: BuildMode,
    pub state_name: String,
    /// `--device`로 고른 실기기. 없으면 시뮬레이터예요.
    pub device: Option<crate::device::Device>,
    pub runner_dir: PathBuf,
    pub build_dir: PathBuf,
    pub results_dir: PathBuf,
}

/// 파이썬 `d.get(key, default)`.
fn get_or(map: &Map, key: &str, default: Value) -> Value {
    map.get(key).cloned().unwrap_or(default)
}

/// 파이썬 `d.get(key) or {}`를 맵으로. 맵이 아니면 빈 맵이에요.
fn map_or_empty(map: &Map, key: &str) -> Map {
    map.get(key)
        .filter(|v| v.truthy())
        .and_then(Value::as_map)
        .cloned()
        .unwrap_or_default()
}

/// 파이썬 `x if isinstance(x, list) else [x] if x else []`.
fn as_list(value: Option<&Value>) -> Vec<Value> {
    match value {
        Some(Value::List(items)) => items.clone(),
        Some(v) if v.truthy() => vec![v.clone()],
        _ => Vec::new(),
    }
}

impl Workspace {
    /// `root/qakit.yml`을 읽어 작업공간을 만들어요. 빌드 종류는 `--build`(없으면 debug)예요.
    pub fn load(root: &Path, build: Option<BuildMode>) -> Result<Workspace> {
        let root = resolve(root, &std::env::current_dir().unwrap_or_default());
        let config_path = root.join("qakit.yml");
        let text = std::fs::read(&config_path)
            .map_err(|e| Fail::new(format!("{}: {e}", config_path.display())))?;
        let cfg = yaml::parse_yaml(&String::from_utf8_lossy(&text)).map_err(Fail::new)?;

        let app = map_or_empty(&cfg, "app");
        let root_name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = cfg
            .get("name")
            .filter(|v| v.truthy())
            .cloned()
            .unwrap_or(Value::Str(root_name));
        let project = expand(&get_or(&app, "project", "".into()), &root);
        let scheme = get_or(&app, "scheme", "".into());
        let mut configuration = get_or(&app, "configuration", "Debug".into());
        let build_args = match app.get("buildArgs").filter(|v| v.truthy()) {
            Some(Value::List(items)) => items.iter().map(Value::py_str).collect(),
            Some(other) => py::split_whitespace(&other.py_str())
                .into_iter()
                .map(String::from)
                .collect(),
            None => Vec::new(),
        };
        let mut bundle_id = get_or(&app, "bundleId", "".into());
        let simulator = get_or(&cfg, "simulator", "iPhone 17".into()).py_str();
        let platform = get_or(&cfg, "platform", "ios".into())
            .py_str()
            .to_lowercase();
        if platform != "ios" && platform != "android" {
            return Err(Fail::new(format!(
                "qakit.yml platform은 ios 또는 android여야 합니다: {platform}"
            )));
        }
        let module = get_or(&app, "module", "app".into()).py_str();
        let mut variant = get_or(&app, "variant", "debug".into()).py_str();
        let mut package = if platform == "android" {
            get_or(&app, "packageName", "".into()).py_str()
        } else {
            String::new()
        };
        let emulator = get_or(&cfg, "emulator", ANDROID_AVD.into()).py_str();
        let orientation = cfg
            .get("orientation")
            .filter(|v| v.truthy())
            .map(Value::py_str)
            .unwrap_or_default();
        let keyboard = cfg
            .get("keyboard")
            .filter(|v| v.truthy())
            .map(Value::py_str)
            .unwrap_or_else(|| "hide".to_string());
        let language = cfg.get("language").cloned();
        let locale = cfg.get("locale").cloned();
        let permissions = match cfg.get("permissions").filter(|v| v.truthy()) {
            Some(Value::List(items)) => items.clone(),
            Some(other) => vec![other.clone()],
            None => Vec::new(),
        };
        let secrets_path = expand(&get_or(&cfg, "secrets", "./secrets.txt".into()), &root);
        let autoid = get_or(&cfg, "autoid", "inject".into());
        let precheck = cfg.get("precheck").cloned();
        let swiftui = get_or(&cfg, "swiftui", "auto".into()).py_str();
        let sync_mode = get_or(&cfg, "sync", "auto".into());
        let worktree = map_or_empty(&cfg, "worktree");
        let worktree_base = get_or(&worktree, "base", "develop".into()).py_str();
        let worktree_update = get_or(&worktree, "update", "auto".into()).py_str();
        let ids = map_or_empty(&cfg, "ids");
        let id_sources = as_list(ids.get("sources"))
            .iter()
            .map(|x| expand(x, &root))
            .collect();
        let id_allow = as_list(ids.get("allow"))
            .iter()
            .map(Value::py_str)
            .collect();

        let build = build.unwrap_or(BuildMode::Debug);
        let mut state_name = "installed".to_string();
        if build == BuildMode::Release && platform == "android" {
            let release = map_or_empty(&app, "release");
            variant = get_or(&release, "variant", "release".into()).py_str();
            if let Some(p) = release.get("packageName").filter(|v| v.truthy()) {
                package = p.py_str();
            }
            state_name = "installed-release".into();
        } else if build == BuildMode::Release {
            let release = map_or_empty(&app, "release");
            configuration =
                Value::Str(get_or(&release, "configuration", "Release".into()).py_str());
            bundle_id = match release.get("bundleId").filter(|v| v.truthy()) {
                Some(id) => id.clone(),
                None => Value::Str(release_bundle_id(
                    &root,
                    project.as_deref(),
                    &scheme,
                    &configuration,
                )?),
            };
            state_name = "installed-release".into();
        }

        Ok(Workspace {
            runner_dir: root.join("Runner"),
            build_dir: root.join(".build"),
            results_dir: root.join("results"),
            config_path,
            cfg,
            name,
            project,
            scheme,
            configuration,
            build_args,
            bundle_id,
            stock_simulator: simulator.clone(),
            simulator,
            platform,
            module,
            variant,
            package,
            emulator,
            orientation,
            keyboard,
            language,
            locale,
            permissions,
            secrets_path,
            autoid,
            precheck,
            swiftui,
            sync_mode,
            worktree_base,
            worktree_update,
            id_sources,
            id_allow,
            app_override: false,
            slim: false,
            slim_explicit: false,
            build,
            state_name,
            device: None,
            root,
        })
    }

    /// 앱 폴더 (`app_dir`). 안드로이드는 Gradle 루트 폴더, iOS는 프로젝트의 상위 폴더예요.
    pub fn app_dir(&self) -> Option<PathBuf> {
        let project = self.project.as_ref()?;
        Some(if self.platform == "android" {
            project.clone()
        } else {
            project.parent().map(Path::to_path_buf).unwrap_or_default()
        })
    }

    pub fn state_dir(&self) -> PathBuf {
        self.root.join(".qakit")
    }

    /// 앱 빌드 폴더 (`app_build_dir`). 앱 경로를 잠깐 바꾸면(`--app`) 그 폴더 이름별로 나눠요.
    pub fn app_build_dir(&self) -> PathBuf {
        let suffix = if self.device.is_some() { "-device" } else { "" };
        if !self.app_override {
            return self.build_dir.join(format!("app{suffix}"));
        }
        let name = self
            .app_dir()
            .and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default();
        self.build_dir.join(format!("app-{}{suffix}", slug(&name)))
    }

    pub fn ids_file(&self) -> PathBuf {
        self.runner_dir
            .join("UITests")
            .join("Generated")
            .join("QAIDs.swift")
    }

    pub fn runner_project(&self) -> PathBuf {
        self.runner_dir.join("QARunner.xcodeproj")
    }

    pub fn autoid_dylib(&self) -> PathBuf {
        build_dir()
            .join(if self.device.is_some() {
                "autoid-device"
            } else {
                "autoid"
            })
            .join("QAAutoID.dylib")
    }

    /// SwiftUI ID를 끼워 넣는 동안 원본을 보관하는 파일. 남아 있으면 복원이 안 된 것이에요.
    pub fn swiftui_manifest(&self) -> PathBuf {
        self.state_dir().join("swiftui-ids.json")
    }

    /// 앱 이름 (`ws.name`을 글자로).
    pub fn name_str(&self) -> String {
        self.name.py_str()
    }

    pub fn bundle_id_str(&self) -> String {
        self.bundle_id.py_str()
    }

    pub fn scheme_str(&self) -> String {
        self.scheme.py_str()
    }

    pub fn configuration_str(&self) -> String {
        self.configuration.py_str()
    }

    /// 비밀값 파일(`KEY=값` 줄)을 읽어요. 주석 줄, `=`가 없는 줄은 건너뛰고 값 뒤 주석은 지워요.
    pub fn secrets(&self) -> Vec<(String, String)> {
        let Some(path) = &self.secrets_path else {
            return Vec::new();
        };
        let Ok(bytes) = std::fs::read(path) else {
            return Vec::new();
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut out: Vec<(String, String)> = Vec::new();
        for raw in py::splitlines(&text) {
            let line = py::strip(raw);
            if line.is_empty() || line.starts_with('#') || !line.contains('=') {
                continue;
            }
            let (key, value) = line.split_once('=').unwrap();
            let key = py::strip(key).to_string();
            let value = py::strip(py::strip_trailing_comment(value)).to_string();
            match out.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = value,
                None => out.push((key, value)),
            }
        }
        out
    }
}

/// release 빌드의 bundle ID (`_release_bundle_id`): `qakit.yml`에 없으면 프로젝트에서 읽고 `.qakit/release.json`에 기억해요.
fn release_bundle_id(
    root: &Path,
    project: Option<&Path>,
    scheme: &Value,
    configuration: &Value,
) -> Result<String> {
    let cache = root.join(".qakit").join("release.json");
    let project_text = project
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "None".to_string());
    let key = format!(
        "{project_text}|{}|{}",
        scheme.py_str(),
        configuration.py_str()
    );
    if let Ok(text) = std::fs::read_to_string(&cache) {
        if let (Some(k), Some(id)) = (
            json_string_field(&text, "key"),
            json_string_field(&text, "bundleId"),
        ) {
            if k == key && !id.is_empty() {
                return Ok(id);
            }
        }
    }
    let bid = project
        .and_then(|p| crate::setup::app_bundle_id(p, &scheme.py_str(), &configuration.py_str()));
    let Some(bid) = bid else {
        return Err(Fail::new(format!(
            "release 빌드({})의 bundle ID를 찾지 못했습니다.",
            configuration.py_str()
        ))
        .hint("qakit.yml에 app.release.bundleId 또는 app.release.configuration을 적으세요"));
    };
    let _ = std::fs::create_dir(root.join(".qakit"));
    let data = crate::py::Json::from_pairs([
        ("key", crate::py::Json::str(&key)),
        ("bundleId", crate::py::Json::str(&bid)),
    ]);
    let _ = std::fs::write(&cache, data.dumps(None));
    Ok(bid)
}

/// `{"key": "...", "bundleId": "..."}` 꼴 JSON에서 문자열 필드 하나를 읽어요(qakit이 쓴 파일만 읽어요).
fn json_string_field(text: &str, field: &str) -> Option<String> {
    let start = text.find(&format!("\"{field}\""))?;
    let rest = &text[start + field.len() + 2..];
    let rest = rest[rest.find(':')? + 1..].trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'u' => {
                    let code: String = chars.by_ref().take(4).collect();
                    out.push(char::from_u32(u32::from_str_radix(&code, 16).ok()?)?);
                }
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

/// 작업공간을 찾아요 (`_find_workspace`). `explicit`(`-w`)은 `cwd` 기준이고, 없으면 `cwd`에서 위로 올라가며 `qakit.yml`을 찾아요.
pub fn locate_workspace(
    explicit: Option<&str>,
    cwd: &Path,
    build: Option<BuildMode>,
) -> Result<Workspace> {
    if let Some(explicit) = explicit {
        let root = resolve(&expand_user(explicit), cwd);
        if !root.join("qakit.yml").exists() {
            return Err(
                Fail::new(format!("{}에 qakit.yml이 없습니다.", root.display()))
                    .hint("qakit init <앱 프로젝트>로 작업공간을 먼저 만드세요."),
            );
        }
        return Workspace::load(&root, build);
    }
    let cur = resolve(cwd, cwd);
    for dir in cur.ancestors() {
        if dir.join("qakit.yml").exists() {
            return Workspace::load(dir, build);
        }
    }
    Err(Fail::new("qakit.yml을 찾지 못했습니다.")
        .hint("작업공간 폴더에서 실행하거나 -w <작업공간>을 지정하세요."))
}

/// 명령 앞뒤 어디에 써도 되는 전역 옵션(`--secrets` · `--app` · `--build` · `--device` · `--slim`/`--no-slim`).
/// 파이썬은 모듈 전역(`SECRETS_OVERRIDE` …)에 두었고, 여기서는 명령이 [`set_overrides`]로 한 번 정해요.
#[derive(Clone, Debug, Default)]
pub struct Overrides {
    pub secrets: Option<String>,
    pub app: Option<String>,
    pub build: Option<BuildMode>,
    pub device: Option<String>,
    /// `None`: iOS 시뮬레이터면 슬림(기본) · `Some(true)`: `--slim`(못 쓰면 멈춤) · `Some(false)`: `--no-slim`
    pub slim: Option<bool>,
}

static OVERRIDES: std::sync::Mutex<Option<Overrides>> = std::sync::Mutex::new(None);

pub fn set_overrides(overrides: Overrides) {
    *OVERRIDES.lock().unwrap() = Some(overrides);
}

pub fn overrides() -> Overrides {
    OVERRIDES.lock().unwrap().clone().unwrap_or_default()
}

/// 작업공간을 찾고 전역 옵션을 적용해요 (`find_workspace`).
pub fn find_workspace(explicit: Option<&str>) -> Result<Workspace> {
    let cwd = std::env::current_dir().unwrap_or_default();
    find_workspace_with(explicit, &cwd, &overrides())
}

pub fn find_workspace_with(explicit: Option<&str>, cwd: &Path, o: &Overrides) -> Result<Workspace> {
    let mut ws = locate_workspace(explicit, cwd, o.build)?;
    if let Some(secrets) = o.secrets.as_deref().filter(|s| !s.is_empty()) {
        ws.secrets_path = Some(resolve(&expand_user(secrets), cwd));
    }
    if let Some(app) = o.app.as_deref().filter(|s| !s.is_empty()) {
        let Some(project) = find_project(&resolve(&expand_user(app), cwd)) else {
            return Err(Fail::new(format!(
                "--app {app}에서 .xcodeproj/.xcworkspace를 찾지 못했습니다."
            )));
        };
        let project = resolve(&project, cwd);
        let current = ws.project.as_ref().map(|p| resolve(p, cwd));
        if Some(&project) != current.as_ref() {
            info(&format!("ℹ️  앱 경로 일시 지정: {}", project.display()));
            ws.project = Some(project);
            ws.app_override = true;
        }
    }
    let device = o.device.as_deref().filter(|s| !s.is_empty());
    if o.slim == Some(true)
        || (o.slim.is_none()
            && ws.platform != "android"
            && device.is_none()
            && which("simslim").is_some())
    {
        crate::device::use_slim_simulator(&mut ws, o)?;
    }
    if let Some(arg) = device {
        ws.device = crate::device::choose_device(&ws, arg)?;
        if let Some(d) = &ws.device {
            ws.state_name.push_str(&format!("-device-{}", d.udid));
        }
    }
    Ok(ws)
}

/// `.xcworkspace` · `.xcodeproj` 경로, 또는 그것이 든 폴더의 첫 프로젝트 (`find_project`).
/// 작업공간(`.xcworkspace`)을 먼저 보고, 같은 종류가 여럿이면 디렉터리 읽기 순서의 첫 것이에요.
pub fn find_project(path: &Path) -> Option<PathBuf> {
    let ext = path.extension().and_then(|e| e.to_str());
    if matches!(ext, Some("xcworkspace") | Some("xcodeproj")) {
        return Some(path.to_path_buf());
    }
    if !path.is_dir() {
        return None;
    }
    let names: Vec<std::ffi::OsString> = std::fs::read_dir(path)
        .ok()?
        .flatten()
        .map(|e| e.file_name())
        .collect();
    for suffix in [".xcworkspace", ".xcodeproj"] {
        if let Some(name) = names.iter().find(|n| n.to_string_lossy().ends_with(suffix)) {
            return Some(path.join(name));
        }
    }
    None
}

/// `xcodebuild`의 `-workspace` · `-project` 인자 (`project_flag`).
pub fn project_flag(project: &Path) -> [String; 2] {
    let text = project.display().to_string();
    let flag = if text.ends_with(".xcworkspace") {
        "-workspace"
    } else {
        "-project"
    };
    [flag.to_string(), text]
}

/// `shutil.which(name)`: PATH 폴더에서 실행할 수 있는 파일(폴더 아님)을 찾아요.
pub fn which(name: &str) -> Option<PathBuf> {
    let executable = |p: &Path| p.exists() && !p.is_dir() && access_x(p);
    if name.contains('/') {
        let p = PathBuf::from(name);
        return executable(&p).then_some(p);
    }
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into());
    if path.is_empty() {
        return None;
    }
    let mut seen = Vec::new();
    for dir in path.split(':') {
        if seen.contains(&dir) {
            continue;
        }
        seen.push(dir);
        let candidate = Path::new(dir).join(name);
        if executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn access_x(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: 널로 끝나는 경로를 넘기고 결과 코드만 읽어요.
    unsafe { libc::access(c.as_ptr(), libc::X_OK) == 0 }
}

/// 지금 시각 `HH:MM:SS`(로컬 시간).
pub fn now_hms() -> String {
    let t = timestamp();
    format!("{}:{}:{}", &t[9..11], &t[11..13], &t[13..15])
}

/// `tempfile.mkstemp(suffix=...)`: TMPDIR에 새 빈 파일을 만들어요.
pub fn mkstemp(suffix: &str) -> std::io::Result<PathBuf> {
    let dir = std::env::var_os("TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    for n in 0..1000u32 {
        let name = format!("tmp{}{}{suffix}", std::process::id(), unique_tag(n));
        let path = dir.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("임시 파일을 만들지 못했습니다"))
}

/// `tempfile.mkdtemp()`.
pub fn mkdtemp() -> std::io::Result<PathBuf> {
    let dir = std::env::var_os("TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    for n in 0..1000u32 {
        let path = dir.join(format!("tmp{}{}", std::process::id(), unique_tag(n)));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("임시 폴더를 만들지 못했습니다"))
}

fn unique_tag(n: u32) -> String {
    use std::sync::atomic::AtomicU32;
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let c = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!("{:x}{:x}{:x}", nanos, c, n)
}

// ─────────────────────────────── 빌드 폴더 · 쓸 수 있는 소스 ───────────────────────────────

/// `BUILD_DIR`: qakit이 만드는 빌드 결과(AutoID · 시나리오 실행기 · 도구).
pub fn build_dir() -> PathBuf {
    work_dir().join(".build")
}

/// `SCENARIO_BUILD`: 시뮬레이터용 시나리오 실행기 빌드 폴더.
pub fn scenario_build() -> PathBuf {
    build_dir().join("scenario-runner")
}

/// `TEMPLATE_DIR`: `qakit init`이 복사하는 작업공간 틀.
pub fn template_dir() -> PathBuf {
    kit_dir().join("templates").join("workspace")
}

pub const RUNNER_SCHEME: &str = "UITests";
pub const DUMP_TEST: &str = "UITests/QAKitDumpTests/test_dump";

const SRC_SKIP: [&str; 8] = [
    ".build",
    "build",
    ".gradle",
    ".swiftpm",
    "__pycache__",
    ".DS_Store",
    ".idea",
    "local.properties",
];

fn mirror_skip(name: &str) -> bool {
    SRC_SKIP.contains(&name) || name.ends_with(".xcodeproj")
}

fn mtime_secs(meta: &std::fs::Metadata) -> i64 {
    use std::os::unix::fs::MetadataExt;
    meta.mtime()
}

/// `src` 폴더를 `dst`로 맞춰요 (`_mirror`). 바뀐 파일만 복사하고 원본에 없는 파일은 지워요. 빌드 결과 폴더는 그대로 둬요.
fn mirror(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    let names: Vec<String> = std::fs::read_dir(src)?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !mirror_skip(n))
        .collect();
    for entry in std::fs::read_dir(dst)?.flatten() {
        let n = entry.file_name().to_string_lossy().into_owned();
        if !names.contains(&n) && !mirror_skip(&n) {
            let p = dst.join(&n);
            if p.is_dir() && !p.is_symlink() {
                std::fs::remove_dir_all(&p)?;
            } else {
                std::fs::remove_file(&p)?;
            }
        }
    }
    for n in &names {
        let (s, d) = (src.join(n), dst.join(n));
        if s.is_dir() {
            if d.exists() && !d.is_dir() {
                std::fs::remove_file(&d)?;
            }
            mirror(&s, &d)?;
        } else {
            let st = std::fs::metadata(&s)?;
            if d.is_dir() {
                std::fs::remove_dir_all(&d)?;
            }
            let same = std::fs::metadata(&d)
                .map(|m| m.len() == st.len() && mtime_secs(&m) == mtime_secs(&st))
                .unwrap_or(false);
            if !same {
                copy2(&s, &d)?;
            }
        }
    }
    Ok(())
}

/// `shutil.copy2`: 내용과 수정 시각 · 권한을 함께 복사해요.
pub fn copy2(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::copy(src, dst)?;
    let meta = std::fs::metadata(src)?;
    let times = std::fs::FileTimes::new()
        .set_accessed(meta.accessed()?)
        .set_modified(meta.modified()?);
    std::fs::File::options()
        .write(true)
        .open(dst)?
        .set_times(times)?;
    Ok(())
}

/// 빌드 도구가 소스 폴더 안에 쓰는 것(xcodegen 프로젝트 · SwiftPM · Gradle)을 위한 쓸 수 있는 소스 위치 (`writable_src`).
/// 도구 폴더에 쓸 수 있으면 그대로, 아니면 `WORK_DIR/src`에 그 부분만 복사해 둬요. 돌려주는 것은 루트 경로예요.
pub fn writable_src(names: &[&str]) -> Result<PathBuf> {
    if work_dir() == kit_dir() {
        return Ok(kit_dir().to_path_buf());
    }
    let root = work_dir().join("src");
    let io = |e: std::io::Error| Fail::new(e.to_string());
    for n in names {
        let s = kit_dir().join(n);
        if s.is_dir() {
            mirror(&s, &root.join(n)).map_err(io)?;
        } else if s.exists() {
            std::fs::create_dir_all(&root).map_err(io)?;
            let d = root.join(n);
            if !d.exists() || std::fs::read(&d).ok() != std::fs::read(&s).ok() {
                copy2(&s, &d).map_err(io)?;
            }
        }
    }
    Ok(root)
}

/// xcodegen · xcodebuild를 돌릴 시나리오 실행기 폴더 (`scenario_runner_src`).
pub fn scenario_runner_src() -> Result<PathBuf> {
    Ok(writable_src(&["Package.swift", "Sources", "ScenarioRunner"])?.join("ScenarioRunner"))
}

/// `slug`: 소문자로 바꾸고 영문 · 숫자가 아닌 글자 묶음을 `-`로, 앞뒤 `-`는 지워요.
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in text.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

/// `os.path.relpath(path, start)`: 두 경로 모두 절대 경로라고 봐요.
pub fn relpath(path: &Path, start: &Path) -> PathBuf {
    let cwd = std::env::current_dir().unwrap_or_default();
    let a = resolve(path, &cwd);
    let b = resolve(start, &cwd);
    let ac: Vec<_> = a.components().collect();
    let bc: Vec<_> = b.components().collect();
    let common = ac.iter().zip(&bc).take_while(|(x, y)| x == y).count();
    let mut out = PathBuf::new();
    for _ in common..bc.len() {
        out.push("..");
    }
    for c in &ac[common..] {
        out.push(c.as_os_str());
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// 지금 로컬 시각 `(년, 월, 일, 시, 분, 초)`.
pub fn local_now() -> (i32, i32, i32, i32, i32, i32) {
    // SAFETY: time(NULL)은 지금 시각만 돌려줘요.
    local_time(unsafe { libc::time(std::ptr::null_mut()) })
}

/// unix 초를 로컬 시각 `(년, 월, 일, 시, 분, 초)`로.
pub fn local_time(unix: i64) -> (i32, i32, i32, i32, i32, i32) {
    // SAFETY: localtime_r은 넘긴 구조체만 채워요.
    unsafe {
        let t: libc::time_t = unix as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        (
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec,
        )
    }
}

/// `datetime.now().isoformat(timespec="seconds")`.
pub fn iso_now() -> String {
    let (y, mo, d, h, mi, s) = local_now();
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}")
}

/// 지금 시각(유닉스 초, 소수점까지) (`time.time()`).
pub fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// `Path.rglob("*")`: 폴더 아래 모든 파일과 폴더(심볼릭 링크 폴더는 내려가지 않음). 순서는 디렉터리 읽기 순서예요.
pub fn rglob(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            out.push(path.clone());
            let is_dir = std::fs::symlink_metadata(&path)
                .map(|m| m.is_dir())
                .unwrap_or(false);
            if is_dir {
                walk(&path, out);
            }
        }
    }
    walk(dir, &mut out);
    out
}

/// 파이썬 `sorted(paths)`: 경로 조각 단위로 비교해요.
pub fn sort_paths(paths: &mut [PathBuf]) {
    paths.sort_by(|a, b| a.components().cmp(b.components()));
}

/// `glob` 한 단계(`*.qa.yml` 같은 이름 꼬리만): 폴더 안 이름이 `suffix`로 끝나는 항목을 이름순으로.
pub fn glob_sorted(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(suffix))
        .map(|e| e.path())
        .collect();
    sort_paths(&mut out);
    out
}

/// 확인하지 않는 실행(`run(cmd, check=False)`). 띄우지 못하면 실패예요.
pub fn sh<S: AsRef<str>>(cmd: &[S]) -> Result<RunOutput> {
    let args: Vec<&str> = cmd.iter().map(AsRef::as_ref).collect();
    Ok(run(&args, RunOptions::unchecked())?)
}

/// 확인하는 실행(`run(cmd)`): 0이 아니면 실패예요.
pub fn sh_ok<S: AsRef<str>>(cmd: &[S]) -> Result<RunOutput> {
    let args: Vec<&str> = cmd.iter().map(AsRef::as_ref).collect();
    Ok(run(&args, RunOptions::checked())?)
}

/// 파일에 글자를 써요. 실패하면 파이썬 OSError 문구와 같은 모양의 실패예요.
pub fn write_file(path: &Path, text: impl AsRef<[u8]>) -> Result<()> {
    std::fs::write(path, text).map_err(|e| Fail::new(format!("{}: {e}", path.display())))
}

pub fn mkdirs(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path).map_err(|e| Fail::new(format!("{}: {e}", path.display())))
}

// ─────────────────────────────── 실행 유틸 ───────────────────────────────

/// 바깥 명령 결과. `stdout`은 stderr를 합친 출력이에요(capture일 때).
#[derive(Clone, Debug)]
pub struct RunOutput {
    pub code: i32,
    pub stdout: String,
}

/// 바깥 명령이 실패한 까닭.
#[derive(Debug)]
pub enum RunError {
    /// `timeout`을 넘겨 그 명령을 끝냈어요 (`subprocess.TimeoutExpired`).
    Timeout,
    /// `check`인데 0이 아닌 종료 코드였어요.
    Failed(Fail),
    /// 명령을 띄우지 못했어요.
    Spawn(std::io::Error),
}

impl From<Fail> for RunError {
    fn from(fail: Fail) -> Self {
        RunError::Failed(fail)
    }
}

impl From<RunError> for Fail {
    fn from(error: RunError) -> Self {
        match error {
            RunError::Timeout => Fail::new("명령이 시간 안에 끝나지 않았습니다"),
            RunError::Failed(fail) => fail,
            RunError::Spawn(e) => Fail::new(format!("명령을 실행하지 못했습니다: {e}")),
        }
    }
}

/// `run()`에 넘기는 선택값.
#[derive(Default)]
pub struct RunOptions<'a> {
    pub check: bool,
    pub capture: bool,
    pub cwd: Option<&'a Path>,
    pub env: Option<&'a [(String, String)]>,
    pub timeout: Option<Duration>,
}

impl RunOptions<'_> {
    /// 파이썬 기본값: `check=True, capture=True`.
    pub fn checked() -> Self {
        RunOptions {
            check: true,
            capture: true,
            ..Default::default()
        }
    }

    pub fn unchecked() -> Self {
        RunOptions {
            check: false,
            capture: true,
            ..Default::default()
        }
    }
}

/// 바깥 명령을 실행해요 (`run`). 시간을 넘기면 그 명령을 끝내고 [`RunError::Timeout`]이에요.
/// 도는 동안 Ctrl-C를 누르면 [`children`]이 그 명령을 끝내고 qakit도 같은 신호로 끝나요(R10).
pub fn run(cmd: &[&str], options: RunOptions) -> std::result::Result<RunOutput, RunError> {
    let mut command = Command::new(cmd[0]);
    command.args(&cmd[1..]);
    if let Some(cwd) = options.cwd {
        command.current_dir(cwd);
    }
    if let Some(env) = options.env {
        command.env_clear();
        command.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    }
    let reader = if options.capture {
        let (read, write) = std::io::pipe().map_err(RunError::Spawn)?;
        command
            .stdout(write.try_clone().map_err(RunError::Spawn)?)
            .stderr(write);
        Some(read)
    } else {
        None
    };
    command.stdin(Stdio::inherit());
    children::fresh(&mut command);
    let mut child = command.spawn().map_err(RunError::Spawn)?;
    // 파이프의 쓰기 쪽은 Command가 들고 있어서 spawn 뒤 Command를 버려야 읽기가 끝나요.
    drop(command);
    let _guard = children::track(child.id());

    let collector = reader.map(|mut read| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = read.read_to_end(&mut bytes);
            bytes
        })
    });

    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(RunError::Spawn)? {
            break status;
        }
        if options
            .timeout
            .is_some_and(|limit| started.elapsed() >= limit)
        {
            let _ = child.kill();
            let _ = child.wait();
            // 손자 프로세스가 파이프를 쥐고 있으면 읽기 스레드가 끝나지 않아요. 파이썬 `subprocess.run`처럼
            // 자식만 기다리고 읽기 스레드는 놓아요(D-38).
            drop(collector);
            return Err(RunError::Timeout);
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let stdout = collector
        .map(|handle| String::from_utf8_lossy(&handle.join().unwrap_or_default()).into_owned())
        .unwrap_or_default();
    let code = exit_code(status);
    if options.check && code != 0 {
        let head: Vec<&str> = cmd.iter().take(4).copied().collect();
        let tail: String = {
            let chars: Vec<char> = stdout.chars().collect();
            chars[chars.len().saturating_sub(3000)..].iter().collect()
        };
        return Err(RunError::Failed(Fail::new(format!(
            "명령 실패 ({code}): {} ...\n{tail}",
            head.join(" ")
        ))));
    }
    Ok(RunOutput { code, stdout })
}

/// stdout · stderr를 따로 받은 결과 (`subprocess.run(capture_output=True, text=True)`).
#[derive(Clone, Debug, Default)]
pub struct Captured {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// stdout · stderr를 따로 받는 실행. `input`이 있으면 표준 입력으로 넣어요. `discard`면 출력을 버려요(`DEVNULL`).
pub fn capture(
    cmd: &[&str],
    input: Option<&str>,
    env: Option<&[(String, String)]>,
    cwd: Option<&Path>,
    timeout: Option<Duration>,
    discard: bool,
) -> std::result::Result<Captured, RunError> {
    let mut command = Command::new(cmd[0]);
    command.args(&cmd[1..]);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    if let Some(env) = env {
        command.env_clear();
        command.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    }
    let out = if discard {
        Stdio::null()
    } else {
        Stdio::piped()
    };
    let err = if discard {
        Stdio::null()
    } else {
        Stdio::piped()
    };
    command.stdout(out).stderr(err).stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::inherit()
    });
    children::fresh(&mut command);
    let mut child = command.spawn().map_err(RunError::Spawn)?;
    let _guard = children::track(child.id());
    let writer = input.map(|text| {
        let mut stdin = child.stdin.take().unwrap();
        let text = text.to_string();
        std::thread::spawn(move || {
            let _ = stdin.write_all(text.as_bytes());
        })
    });
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        pipe.map(|mut p| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = p.read_to_end(&mut bytes);
                bytes
            })
        })
    };
    let out_reader = read(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let err_reader = read(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(RunError::Spawn)? {
            break status;
        }
        if timeout.is_some_and(|limit| started.elapsed() >= limit) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(RunError::Timeout);
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    if let Some(w) = writer {
        let _ = w.join();
    }
    let text = |h: Option<std::thread::JoinHandle<Vec<u8>>>| {
        h.map(|h| String::from_utf8_lossy(&h.join().unwrap_or_default()).into_owned())
            .unwrap_or_default()
    };
    Ok(Captured {
        code: exit_code(status),
        stdout: text(out_reader),
        stderr: text(err_reader),
    })
}

/// 파이썬 `returncode`: 신호로 끝나면 음수 신호 번호예요.
fn exit_code(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .unwrap_or_else(|| -status.signal().unwrap_or(0))
}

/// 파이썬 `time.sleep(secs)`. 음수 · 무한대 · NaN은 파이썬처럼 멈춰요(파이썬은 traceback, 여기는 그 마지막 줄 문구, D-32).
pub fn py_sleep(secs: f64) -> Result<()> {
    if secs.is_nan() {
        return Err(Fail::new("ValueError: Invalid value NaN (not a number)"));
    }
    if secs < 0.0 {
        return Err(Fail::new("ValueError: sleep length must be non-negative"));
    }
    if !secs.is_finite() || secs > 9.2e9 {
        return Err(Fail::new(
            "OverflowError: timestamp too large to convert to C _PyTime_t",
        ));
    }
    std::thread::sleep(Duration::from_secs_f64(secs));
    Ok(())
}

/// 시간 제한이 있는 일을 돌려 `(결과, 시간을 넘겼는지)`를 돌려줘요 (`limited`). doctor가 그 항목만 "확인 못 함"으로 표시해요.
pub fn limited<T>(
    f: impl FnOnce() -> std::result::Result<T, RunError>,
) -> std::result::Result<(Option<T>, bool), RunError> {
    match f() {
        Ok(value) => Ok((Some(value), false)),
        Err(RunError::Timeout) => Ok((None, true)),
        Err(other) => Err(other),
    }
}

/// 비밀값을 `•••`로 가리는 함수 (`masker`). 3글자 이상 값만, 긴 값부터 바꿔요.
pub fn masker(secrets: &[(String, String)]) -> impl Fn(&str) -> String {
    let mut values: Vec<String> = Vec::new();
    for (_, v) in secrets {
        if v.chars().count() >= 3 && !values.contains(v) {
            values.push(v.clone());
        }
    }
    values.sort_by_key(|v| std::cmp::Reverse(v.chars().count()));
    move |text: &str| {
        let mut out = text.to_string();
        for v in &values {
            out = out.replace(v.as_str(), "•••");
        }
        out
    }
}

/// 지금 시각 `YYYYmmdd-HHMMSS`(로컬 시간) (`timestamp`).
pub fn timestamp() -> String {
    // SAFETY: time(NULL)과 localtime_r은 넘긴 구조체만 채워요.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut tm);
        format!(
            "{:04}{:02}{:02}-{:02}{:02}{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        )
    }
}

/// 도는 자식 프로세스 목록. Ctrl-C(SIGINT) · SIGTERM이 오면 자식을 끝내고 qakit도 같은 신호로 끝나요(R10).
/// 신호 처리기 안에서는 잠금 없이 원자값만 읽어요.
pub mod children {
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

    const SLOTS: usize = 64;
    static PIDS: [AtomicI32; SLOTS] = [const { AtomicI32::new(0) }; SLOTS];
    static INSTALLED: AtomicBool = AtomicBool::new(false);

    /// 자식 하나를 목록에 올려요. 돌려받은 값을 버리면 목록에서 빠져요.
    pub fn track(pid: u32) -> Tracked {
        install();
        let pid = pid as i32;
        let slot = PIDS.iter().position(|p| {
            p.compare_exchange(0, pid, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        });
        Tracked { slot }
    }

    /// 프로세스 그룹 하나를 목록에 올려요 (`process_group(0)`으로 띄운 자식). 끝낼 때 그 아래 손자까지 끝내요(D-24).
    pub fn track_group(pid: u32) -> Tracked {
        install();
        let pid = -(pid as i32);
        let slot = PIDS.iter().position(|p| {
            p.compare_exchange(0, pid, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        });
        Tracked { slot }
    }

    pub struct Tracked {
        slot: Option<usize>,
    }

    impl Drop for Tracked {
        fn drop(&mut self) {
            if let Some(slot) = self.slot {
                PIDS[slot].store(0, Ordering::SeqCst);
            }
        }
    }

    /// 목록의 자식을 모두 끝내요(SIGKILL). 앱이 닫힐 때도 불러요(D-24).
    pub fn kill_all() {
        for pid in &PIDS {
            let p = pid.load(Ordering::SeqCst);
            // 음수는 프로세스 그룹이에요 (`kill(-pgid)`).
            if p != 0 {
                // SAFETY: kill은 신호 처리기 안에서 불러도 되는 함수예요.
                unsafe {
                    libc::kill(p, libc::SIGKILL);
                }
            }
        }
    }

    extern "C" fn on_signal(signal: libc::c_int) {
        kill_all();
        // SAFETY: 기본 처리로 되돌리고 같은 신호를 다시 보내, 셸이 신호로 끝난 것을 알게 해요(파이썬과 같아요).
        unsafe {
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
        }
    }

    /// 이 스레드의 신호 막힘을 모두 풀어요. 앱(gpui)의 백그라운드 스레드는 GCD 작업 스레드라 모든 신호를 막아 두는데,
    /// 거기서 띄운 프로세스는 exec 뒤에도 그 막힘을 물려받아 SIGINT · SIGTERM을 끝내 받지 못해요
    /// (앱의 멈추기를 눌러도 `qakit run`이 끝까지 돌던 원인). CLI는 시작하자마자 이것을 불러요.
    pub fn unblock() {
        // SAFETY: 빈 집합으로 이 스레드의 막힘만 바꿔요. 신호 처리기 안에서도 불러도 되는 함수들이에요.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::pthread_sigmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());
        }
    }

    /// 자식이 exec하기 전에 신호 막힘을 풀고 SIGINT · SIGTERM을 기본 처리로 되돌려요 (앱 · 백그라운드 스레드에서 띄울 때).
    pub fn fresh(cmd: &mut std::process::Command) -> &mut std::process::Command {
        use std::os::unix::process::CommandExt;
        // SAFETY: fork 뒤 exec 전에는 신호 안전 함수만 불러야 해요 — sigemptyset · pthread_sigmask · signal만 써요.
        unsafe {
            cmd.pre_exec(|| {
                unblock();
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                libc::signal(libc::SIGTERM, libc::SIG_DFL);
                Ok(())
            })
        }
    }

    /// 줄 잇기로 쓰는 [`fresh`]: `Command::new(..).arg(..).fresh_signals().spawn()`.
    pub trait FreshSignals {
        fn fresh_signals(&mut self) -> &mut Self;
    }

    impl FreshSignals for std::process::Command {
        fn fresh_signals(&mut self) -> &mut Self {
            fresh(self)
        }
    }

    fn install() {
        if INSTALLED.swap(true, Ordering::SeqCst) {
            return;
        }
        // SAFETY: 처리기는 원자값 읽기와 kill · signal · raise만 해요.
        unsafe {
            libc::signal(libc::SIGINT, on_signal as *const () as libc::sighandler_t);
            libc::signal(libc::SIGTERM, on_signal as *const () as libc::sighandler_t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_is_lenient_like_python() {
        let tmp = std::env::temp_dir().canonicalize().unwrap();
        assert_eq!(resolve(Path::new("a/../b/./c"), &tmp), tmp.join("b/c"));
        assert_eq!(
            resolve(Path::new("/nope/x/../y"), &tmp),
            PathBuf::from("/nope/y")
        );
    }

    #[test]
    fn run_captures_and_times_out() {
        let out = run(
            &["/bin/sh", "-c", "echo hi; echo err >&2; exit 3"],
            RunOptions::unchecked(),
        )
        .unwrap();
        assert_eq!(out.code, 3);
        assert_eq!(out.stdout, "hi\nerr\n");
        let fail = run(&["/bin/sh", "-c", "exit 4"], RunOptions::checked()).unwrap_err();
        assert!(
            matches!(fail, RunError::Failed(f) if f.msg.starts_with("명령 실패 (4): /bin/sh -c exit 4 ..."))
        );
        let started = Instant::now();
        let timed = run(
            &["/bin/sleep", "5"],
            RunOptions {
                timeout: Some(Duration::from_millis(200)),
                ..RunOptions::unchecked()
            },
        );
        assert!(matches!(timed, Err(RunError::Timeout)));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn run_timeout_does_not_wait_for_grandchild() {
        // sh가 띄운 sleep이 출력 파이프를 쥔 채 남아도 시간 제한 안에 돌아와야 해요(D-38).
        let started = Instant::now();
        let timed = run(
            &["/bin/sh", "-c", "/bin/sleep 5; echo done"],
            RunOptions {
                timeout: Some(Duration::from_millis(200)),
                ..RunOptions::unchecked()
            },
        );
        assert!(matches!(timed, Err(RunError::Timeout)));
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn masker_hides_longer_first() {
        let mask = masker(&[
            ("A".into(), "abc".into()),
            ("B".into(), "abcdef".into()),
            ("C".into(), "x".into()),
        ]);
        assert_eq!(mask("abcdef abc x"), "••• ••• x");
    }

    #[test]
    fn timestamp_shape() {
        let t = timestamp();
        assert_eq!(t.len(), 15);
        assert_eq!(&t[8..9], "-");
    }
}
