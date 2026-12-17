//! 작업공간 · 설정 · 출력 · 실행 유틸 (`lib/qakit/00_base.py`).
//!
//! 파이썬은 `fail()`이 프로세스를 끝내지만, 여기서는 앱이 같은 프로세스에서 부르므로 [`Fail`]을 돌려주고
//! 명령(`qakit-cli`)이 [`Fail::report`]로 찍은 뒤 끝내요.

use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::android::ANDROID_AVD;
use crate::py;
use crate::yaml::{self, Map, Value};

// ─────────────────────────────── 도구 폴더 ───────────────────────────────

/// qakit 도구 폴더. 실행 파일 위치에서 위로 올라가며 `VERSION`이 있는 첫 폴더예요(D-16).
/// 저장소의 `target/<타깃>/release/qakit`, 커밋한 `bin/qakit`, 앱 번들 안 `kit/bin/qakit`이 같은 규칙으로 찾아요.
pub fn kit_dir() -> &'static Path {
    static KIT: OnceLock<PathBuf> = OnceLock::new();
    KIT.get_or_init(|| {
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.canonicalize().ok())
            .unwrap_or_default();
        exe.ancestors()
            .skip(1)
            .find(|dir| dir.join("VERSION").is_file())
            .map(Path::to_path_buf)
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

pub fn info(msg: &str) {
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

    /// stderr 문구. 앞서 찍은 stdout 줄보다 먼저 나오지 않게 stdout을 먼저 비워요.
    pub fn report(&self) {
        let _ = std::io::stdout().flush();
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
            root,
        })
    }

    pub fn state_dir(&self) -> PathBuf {
        self.root.join(".qakit")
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

/// release 빌드의 bundle ID (`_release_bundle_id`): `qakit.yml`에 없으면 `.qakit/release.json` 기억을 써요.
/// 프로젝트에서 읽는 일(`app_bundle_id`, xcodebuild)은 4단계에서 `setup` 모듈로 옮겨요.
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
    Err(Fail::new(format!(
        "release 빌드({})의 bundle ID를 찾지 못했습니다.",
        configuration.py_str()
    ))
    .hint("qakit.yml에 app.release.bundleId 또는 app.release.configuration을 적으세요"))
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
            if let Some(handle) = collector {
                let _ = handle.join();
            }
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

/// 파이썬 `returncode`: 신호로 끝나면 음수 신호 번호예요.
fn exit_code(status: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .unwrap_or_else(|| -status.signal().unwrap_or(0))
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
            if p > 0 {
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
