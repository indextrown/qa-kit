//! 빌드 · 테스트 실행 공통 (`lib/qakit/20_build.py`).
//!
//! AutoID · SwiftUI ID 도구 빌드, Runner(Swift 테스트) 준비, `xcodebuild test` 실행과 결과 폴더 · 실행 기록을 맡아요.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::OnceLock;
use std::time::Duration;

use crate::base::{
    self, build_dir, info, kit_dir, ok, sh, sh_ok, template_dir, warn, work_dir, Fail, Result,
    RunOptions, Workspace, RUNNER_SCHEME,
};
use crate::device;
use crate::hash::Sha1;
use crate::py::{self, Json};
use crate::results;
use crate::run;
use crate::tools::{gen_ids, qa_readme};
use crate::yaml::Value;

fn cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_default()
}

fn io(e: std::io::Error) -> Fail {
    Fail::new(e.to_string())
}

/// 설정 값이 그 글자인가 (파이썬 `ws.autoid == "inject"`).
pub fn value_is(value: &Value, text: &str) -> bool {
    matches!(value, Value::Str(s) if s == text)
}

/// 출력 끝 `n`글자 (파이썬 `text[-n:]`).
pub fn tail(text: &str, n: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars[chars.len().saturating_sub(n)..].iter().collect()
}

/// `dict.fromkeys(items)`: 순서를 지키며 겹친 것을 빼요.
pub fn unique<S: AsRef<str>>(items: impl IntoIterator<Item = S>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let item = item.as_ref();
        if !out.iter().any(|x| x == item) {
            out.push(item.to_string());
        }
    }
    out
}

/// 빌드 출력의 `error:` 줄 앞 `n`개를 겹침 없이 (`dict.fromkeys(errors[:n])`).
pub fn error_lines(output: &str, n: usize) -> Vec<String> {
    let errors: Vec<&str> = py::splitlines(output)
        .into_iter()
        .filter(|l| l.contains("error:"))
        .take(n)
        .collect();
    unique(errors)
}

/// 파일 수정 시각(초, 소수점까지).
pub fn mtime(path: &Path) -> Option<f64> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(
        modified
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs_f64(),
    )
}

// ─────────────────────────────── 빌드 ───────────────────────────────

/// AutoID dylib을 소스가 dylib보다 새로우면 다시 빌드해요 (`ensure_autoid`). `autoid: inject`일 때만이에요.
pub fn ensure_autoid(ws: &Workspace) -> Result<()> {
    if !value_is(&ws.autoid, "inject") {
        return Ok(());
    }
    let src = kit_dir().join("AutoID");
    let dylib = ws.autoid_dylib();
    let newest = std::fs::read_dir(&src)
        .map_err(io)?
        .flatten()
        .filter_map(|e| mtime(&e.path()))
        .fold(f64::MIN, f64::max);
    if !dylib.exists() || mtime(&dylib).unwrap_or(0.0) < newest {
        info(&format!(
            "AutoID dylib 빌드 중...{}",
            if ws.device.is_some() {
                " (실기기용)"
            } else {
                ""
            }
        ));
        let script = kit_dir().join("scripts").join("build-autoid.sh");
        let parent = dylib.parent().unwrap_or(Path::new(".")).to_path_buf();
        sh_ok(&[
            script.display().to_string(),
            parent.display().to_string(),
            if ws.device.is_some() {
                "device"
            } else {
                "simulator"
            }
            .to_string(),
        ])?;
    }
    Ok(())
}

pub fn swiftui_ids_dir() -> PathBuf {
    kit_dir().join("Tools").join("swiftui-ids")
}

/// git 설치는 패키지 안 `.build`(옮기면 SwiftSyntax를 다시 몇 분 빌드), 아니면 `WORK_DIR` 아래예요.
pub fn swiftui_ids_scratch() -> PathBuf {
    if work_dir() == kit_dir() {
        swiftui_ids_dir().join(".build")
    } else {
        build_dir().join("swiftui-ids")
    }
}

pub fn swiftui_ids_bin() -> PathBuf {
    swiftui_ids_scratch().join("release").join("swiftui-ids")
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!("{stem}{suffix}"))
}

/// swiftui-ids 도구를 소스 해시가 바뀌었을 때만 빌드해요 (`ensure_swiftui_ids`).
pub fn ensure_swiftui_ids() -> Result<PathBuf> {
    let dir = swiftui_ids_dir();
    let mut files = vec![dir.join("Package.swift")];
    files.extend(
        base::rglob(&dir.join("Sources"))
            .into_iter()
            .filter(|p| p.extension().is_some_and(|e| e == "swift")),
    );
    base::sort_paths(&mut files);
    let mut h = Sha1::new();
    for f in &files {
        h.update(
            f.strip_prefix(&dir)
                .unwrap_or(f)
                .to_string_lossy()
                .as_bytes(),
        );
        h.update(&std::fs::read(f).map_err(io)?);
    }
    let digest = h.hexdigest();
    let bin = swiftui_ids_bin();
    let stamp = with_suffix(&bin, ".stamp");
    let current = std::fs::read_to_string(&stamp).unwrap_or_default();
    if !bin.exists() || !stamp.exists() || py::strip(&current) != digest {
        info("swiftui-ids 도구 빌드 중... (처음엔 SwiftSyntax 컴파일로 몇 분 걸립니다)");
        let pkg = base::writable_src(&["Tools/swiftui-ids"])?
            .join("Tools")
            .join("swiftui-ids");
        let r = sh(&[
            "swift".to_string(),
            "build".into(),
            "-c".into(),
            "release".into(),
            "--package-path".into(),
            pkg.display().to_string(),
            "--scratch-path".into(),
            swiftui_ids_scratch().display().to_string(),
        ])?;
        if r.code != 0 || !bin.exists() {
            return Err(Fail::new("swiftui-ids 빌드 실패").hint(tail(&r.stdout, 800)));
        }
        base::write_file(&stamp, &digest)?;
    }
    Ok(bin)
}

/// `Tools/<name>/<name>.swift` 한 파일짜리 도구를 소스가 바뀌었을 때만 swiftc로 빌드해요 (`ensure_swift_tool`).
pub fn ensure_swift_tool(name: &str) -> Option<PathBuf> {
    let src = kit_dir()
        .join("Tools")
        .join(name)
        .join(format!("{name}.swift"));
    let out = if work_dir() == kit_dir() {
        kit_dir().join("Tools").join(name).join(".build").join(name)
    } else {
        build_dir().join("tools").join(name).join(name)
    };
    let bytes = std::fs::read(&src).ok()?;
    let mut h = Sha1::new();
    h.update(&bytes);
    let digest = h.hexdigest();
    let stamp = with_suffix(&out, ".stamp");
    let current = std::fs::read_to_string(&stamp).unwrap_or_default();
    if !out.exists() || !stamp.exists() || py::strip(&current) != digest {
        std::fs::create_dir_all(out.parent()?).ok()?;
        let r = sh(&[
            "xcrun".to_string(),
            "swiftc".into(),
            "-O".into(),
            src.display().to_string(),
            "-o".into(),
            out.display().to_string(),
        ])
        .ok()?;
        if r.code != 0 || !out.exists() {
            return None;
        }
        std::fs::write(&stamp, digest).ok()?;
    }
    Some(out)
}

/// 시뮬레이터 화면을 바로 읽는 도구. 빌드가 안 되면 `None`이에요 (`ensure_simscreen`).
pub fn ensure_simscreen() -> Option<PathBuf> {
    ensure_swift_tool("simscreen")
}

/// 시뮬레이터 화면 한 장 → 작은 JPEG 바이트 (`screen_jpeg`). simscreen, 안 되면 simctl 스크린샷이에요.
pub fn screen_jpeg(udid: &str, width: u32) -> Option<Vec<u8>> {
    let tmp = base::mkstemp(".jpg").ok()?;
    let result = (|| {
        let tmp_text = tmp.display().to_string();
        if let Some(tool) = ensure_simscreen() {
            let r = sh(&[
                tool.display().to_string(),
                udid.to_string(),
                "--once".into(),
                tmp_text.clone(),
                "--width".into(),
                width.to_string(),
            ])
            .ok()?;
            if r.code == 0 {
                return std::fs::read(&tmp).ok();
            }
        }
        let r = sh(&[
            "xcrun",
            "simctl",
            "io",
            udid,
            "screenshot",
            "--type=jpeg",
            &tmp_text,
        ])
        .ok()?;
        if r.code == 0 {
            return std::fs::read(&tmp).ok();
        }
        None
    })();
    let _ = std::fs::remove_file(&tmp);
    result
}

/// 두 화면이 사실상 같은가 (`screens_alike`): JPEG 크기 차이가 2% 이하예요.
pub fn screens_alike(a: &[u8], b: &[u8]) -> bool {
    let (la, lb) = (a.len() as f64, b.len() as f64);
    (la - lb).abs() <= la.max(lb) * 0.02
}

/// 시뮬레이터에 터치 신호를 직접 넣는 도우미(simtouch)를 띄워 두고 한 줄 명령을 보내요 (`TouchHelper`).
/// 좌표는 화면 대비 0~1이에요.
pub struct TouchHelper {
    pub udid: String,
    pub tool: Option<PathBuf>,
    pub ready_timeout: u64,
    pub mode: Option<String>,
    proc: Option<Child>,
    stdin: Option<ChildStdin>,
    lines: Option<Receiver<Option<String>>>,
}

impl TouchHelper {
    pub fn new(udid: &str) -> Self {
        TouchHelper {
            udid: udid.to_string(),
            tool: None,
            ready_timeout: 15,
            mode: None,
            proc: None,
            stdin: None,
            lines: None,
        }
    }

    fn alive(&mut self) -> bool {
        self.proc
            .as_mut()
            .is_some_and(|p| matches!(p.try_wait(), Ok(None)))
    }

    /// 띄워요. 띄우지 못하면 그 까닭이에요.
    pub fn start(&mut self) -> Option<String> {
        if self.alive() {
            return None;
        }
        let Some(tool) = self.tool.clone().or_else(|| ensure_swift_tool("simtouch")) else {
            return Some("터치 도우미(simtouch)를 빌드하지 못함".into());
        };
        let mut child = match Command::new(&tool)
            .arg(&self.udid)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => return Some(e.to_string()),
        };
        let (tx, rx) = mpsc::channel();
        let stdout = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let _ = tx.send(Some(py::strip(&line).to_string()));
            }
            let _ = tx.send(None);
        });
        self.stdin = child.stdin.take();
        self.proc = Some(child);
        let first = rx
            .recv_timeout(Duration::from_secs(self.ready_timeout))
            .ok()
            .flatten();
        self.lines = Some(rx);
        if !first.as_deref().is_some_and(|f| f.starts_with("ready")) {
            let mut err = String::new();
            if let Some(proc) = self.proc.as_mut() {
                if matches!(proc.try_wait(), Ok(Some(_))) {
                    if let Some(mut e) = proc.stderr.take() {
                        let _ = std::io::Read::read_to_string(&mut e, &mut err);
                    }
                }
            }
            self.stop();
            let lines = py::splitlines(py::strip(&err))
                .into_iter()
                .map(String::from)
                .collect::<Vec<_>>();
            return Some(lines.last().cloned().unwrap_or_else(|| {
                first.unwrap_or_else(|| format!("{}초 안에 준비되지 않음", self.ready_timeout))
            }));
        }
        self.mode = first
            .as_deref()
            .and_then(|f| py::split_whitespace(f).last().map(|s| s.to_string()));
        None
    }

    /// 명령 한 줄 → `(성공, 답)`. 도우미가 죽어 있으면 한 번 다시 띄워요.
    /// `&mut self`라 한 번에 하나만 보내요(파이썬은 잠금으로 막아요).
    pub fn send(&mut self, cmd: &str, timeout: Option<f64>) -> (bool, String) {
        {
            for attempt in [1, 2] {
                if let Some(why) = self.start() {
                    return (false, why);
                }
                // 손 조작 줄기(`send_silent`)가 남긴 실패 줄을 비워 이번 답과 섞이지 않게 해요.
                let mut ended = false;
                while let Some(rx) = self.lines.as_ref() {
                    match rx.try_recv() {
                        Ok(Some(_)) => continue,
                        Ok(None) => ended = true,
                        Err(_) => {}
                    }
                    break;
                }
                if ended {
                    // 줄기 사이에 도우미가 끝났어요 → 다시 띄워요.
                    self.stop();
                    if let Some(why) = self.start() {
                        return (false, why);
                    }
                }
                let mut why = None;
                let wrote = self.stdin.as_mut().map(|s| {
                    s.write_all(format!("{}\n", py::strip(cmd)).as_bytes())
                        .and_then(|_| s.flush())
                });
                let line = match wrote {
                    Some(Ok(())) => {
                        let wait = Duration::from_secs_f64(timeout.unwrap_or(30.0));
                        match self.lines.as_ref().map(|rx| rx.recv_timeout(wait)) {
                            Some(Ok(line)) => line,
                            Some(Err(RecvTimeoutError::Timeout)) => {
                                why = Some("Empty".to_string());
                                None
                            }
                            _ => None,
                        }
                    }
                    _ => {
                        why = Some("BrokenPipeError".to_string());
                        None
                    }
                };
                let Some(line) = line else {
                    self.stop();
                    if attempt == 2 {
                        return (false, why.unwrap_or_else(|| "터치 도우미가 끝남".into()));
                    }
                    continue;
                };
                return (line.starts_with("ok"), line);
            }
            (false, "?".into())
        }
    }

    pub fn tap(&mut self, x: f64, y: f64, hold_ms: u64) -> (bool, String) {
        self.send(&format!("tap {x:.4} {y:.4} {hold_ms}"), None)
    }

    /// 답을 기다리지 않는 명령 (`sdown` · `smove` · `sup`, 손 조작 줄기). 써졌으면 `true`.
    /// 도우미가 죽어 있으면 한 번 다시 띄워요 (띄우는 동안의 줄기는 버려져요).
    pub fn send_silent(&mut self, cmd: &str) -> bool {
        for _ in 0..2 {
            if self.start().is_some() {
                return false;
            }
            let wrote = self.stdin.as_mut().is_some_and(|s| {
                s.write_all(format!("{}\n", py::strip(cmd)).as_bytes())
                    .and_then(|_| s.flush())
                    .is_ok()
            });
            if wrote {
                return true;
            }
            self.stop();
        }
        false
    }

    pub fn stop(&mut self) {
        self.stdin = None;
        if let Some(mut proc) = self.proc.take() {
            if matches!(proc.try_wait(), Ok(None)) {
                let deadline = std::time::Instant::now() + Duration::from_secs(2);
                loop {
                    if !matches!(proc.try_wait(), Ok(None)) {
                        break;
                    }
                    if std::time::Instant::now() >= deadline {
                        let _ = proc.kill();
                        let _ = proc.wait();
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }
}

impl Drop for TouchHelper {
    fn drop(&mut self) {
        self.stop();
    }
}

/// SwiftUI ID를 읽을 소스 폴더 (`swiftui_sources`).
pub fn swiftui_sources(ws: &Workspace) -> Vec<PathBuf> {
    if ws.id_sources.is_empty() {
        vec![ws.app_dir().unwrap_or_default()]
    } else {
        ws.id_sources.iter().flatten().cloned().collect()
    }
}

/// swiftui: off → 안 함 / insert → 함 / auto → 앱 소스에 `import SwiftUI`가 있으면 함 (`swiftui_enabled`).
pub fn swiftui_enabled(ws: &Workspace) -> bool {
    if ws.swiftui == "off" {
        return false;
    }
    if ws.swiftui == "insert" {
        return true;
    }
    let here = cwd();
    for f in gen_ids::iter_swift_files(&swiftui_sources(ws), &here) {
        let abs = base::resolve(&f, &here);
        if abs.ancestors().skip(1).any(|a| a == ws.root) {
            continue;
        }
        if let Ok(bytes) = std::fs::read(&abs) {
            let text = String::from_utf8_lossy(&bytes);
            let head: String = text.chars().take(4000).collect();
            if head.contains("import SwiftUI") {
                return true;
            }
        }
    }
    false
}

/// 앱 폴더가 git 연결 워크트리(`qakit init --worktree`)인가 (`is_qa_worktree`).
pub fn is_qa_worktree(app_dir: &Path) -> bool {
    let git_dir = results::git(app_dir, &["rev-parse", "--git-dir"]);
    let common = results::git(app_dir, &["rev-parse", "--git-common-dir"]);
    match (git_dir, common) {
        (Some(g), Some(c)) if !g.is_empty() && !c.is_empty() => {
            let here = cwd();
            let resolve = |p: &str| {
                let joined = app_dir.join(p);
                joined
                    .canonicalize()
                    .unwrap_or_else(|_| base::resolve(&joined, &here))
            };
            resolve(&g) != resolve(&c)
        }
        _ => false,
    }
}

/// QA 워크트리의 SwiftUI 소스에 ID를 끼워 넣어요 (`swiftui_insert`). 빌드가 끝나면 꼭 [`swiftui_restore`].
pub fn swiftui_insert(ws: &Workspace) -> Result<Option<PathBuf>> {
    if !swiftui_enabled(ws) {
        return Ok(None);
    }
    let app_dir = ws.app_dir().unwrap_or_default();
    if !is_qa_worktree(&app_dir) {
        if ws.swiftui == "insert" {
            return Err(Fail::new(
                "SwiftUI ID 삽입은 QA 워크트리에서만 합니다 (개발 폴더의 소스는 고치지 않습니다).",
            )
            .hint(
                "qakit init <앱> --worktree 로 만든 작업공간을 쓰거나, qakit.yml에 swiftui: off",
            ));
        }
        warn("SwiftUI 소스가 있지만 앱 폴더가 QA 워크트리가 아니라 ID를 삽입하지 않습니다 (qakit init --worktree)");
        return Ok(None);
    }
    let tool = ensure_swiftui_ids()?;
    let manifest = ws.swiftui_manifest();
    if manifest.exists() {
        return Err(Fail::new("이전 SwiftUI ID 삽입이 복원되지 않았습니다.")
            .hint("qakit swiftui-ids --restore"));
    }
    let mut args = vec!["status".to_string(), "--porcelain".into(), "--".into()];
    args.extend(results::app_pathspec(ws));
    let status = results::git(&app_dir, &args).unwrap_or_default();
    let dirty: Vec<String> = py::splitlines(&status)
        .into_iter()
        .filter(|l| {
            let head: String = l.chars().take(2).collect();
            !py::strip(&head).is_empty() && head != "??" && l.ends_with(".swift")
        })
        .map(|l| l.chars().skip(3).collect())
        .collect();
    if !dirty.is_empty() {
        return Err(Fail::new(format!(
            "워크트리의 Swift 소스에 커밋되지 않은 변경이 있어 ID를 삽입하지 않습니다: {}",
            dirty.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
        ))
        .hint("워크트리는 개발 브랜치와 같아야 합니다. git -C <워크트리> status 로 확인"));
    }
    base::mkdirs(manifest.parent().unwrap())?;
    let mut cmd = vec![tool.display().to_string(), "insert".into()];
    cmd.extend(swiftui_sources(ws).iter().map(|p| p.display().to_string()));
    cmd.extend([
        "--exclude".to_string(),
        root_name(ws),
        "--manifest".into(),
        manifest.display().to_string(),
    ]);
    let r = sh(&cmd)?;
    if r.code != 0 {
        return Err(Fail::new("SwiftUI ID 삽입 실패").hint(tail(&r.stdout, 800)));
    }
    let lines = py::splitlines(py::strip(&r.stdout));
    info(&format!(
        "   SwiftUI ID: {}",
        lines.last().copied().unwrap_or_default()
    ));
    Ok(Some(manifest))
}

fn root_name(ws: &Workspace) -> String {
    ws.root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// 끼워 넣은 SwiftUI ID를 되돌려요 (`swiftui_restore`).
pub fn swiftui_restore(_ws: &Workspace, manifest: Option<&Path>) -> Result<()> {
    let Some(manifest) = manifest.filter(|m| m.exists()) else {
        return Ok(());
    };
    let tool = ensure_swiftui_ids()?;
    let r = sh(&[
        tool.display().to_string(),
        "restore".into(),
        "--manifest".into(),
        manifest.display().to_string(),
    ])?;
    if r.code != 0 || manifest.exists() {
        return Err(
            Fail::new("SwiftUI ID 복원 실패 — 워크트리 소스가 바뀐 채 남아 있습니다.").hint(
                format!(
                    "qakit swiftui-ids --restore  (manifest: {})",
                    manifest.display()
                ),
            ),
        );
    }
    Ok(())
}

/// `swiftui-ids list --json` → `[{id, kind, view, file, line, overridable}]` (`swiftui_list`).
pub fn swiftui_list(ws: &Workspace) -> Result<Vec<Json>> {
    if !swiftui_enabled(ws) {
        return Ok(Vec::new());
    }
    let tool = ensure_swiftui_ids()?;
    let mut cmd = vec![tool.display().to_string(), "list".into()];
    cmd.extend(swiftui_sources(ws).iter().map(|p| p.display().to_string()));
    cmd.extend(["--exclude".to_string(), root_name(ws), "--json".into()]);
    let r = sh(&cmd)?;
    if r.code != 0 {
        return Err(Fail::new("swiftui-ids list 실패").hint(tail(&r.stdout, 800)));
    }
    let text = &r.stdout;
    let (Some(a), Some(b)) = (text.find('['), text.rfind(']')) else {
        return Ok(Vec::new());
    };
    let items = Json::loads(&text[a..=b.max(a)])
        .ok_or_else(|| Fail::new("swiftui-ids list 결과를 읽지 못했습니다"))?;
    Ok(items.as_list().cloned().unwrap_or_default())
}

pub const RUNNER_MANAGED: [&str; 3] = [
    "Runner/project.yml",
    "Runner/Host/HostApp.swift",
    "Runner/UITests/QAKit/QAKitDumpTests.swift",
];

/// 템플릿이 관리하는 Runner 파일을 이 PC의 도구 경로로 다시 써요 (`refresh_runner_template`).
pub fn refresh_runner_template(ws: &Workspace) -> Result<()> {
    let values = [
        ("KIT_DIR", kit_dir().display().to_string()),
        ("NAME", ws.name_str()),
    ];
    for rel in RUNNER_MANAGED {
        let src = template_dir().join(rel);
        let mut text = py::read_text(&src).map_err(io)?;
        for (k, v) in &values {
            text = text.replace(&format!("{{{{{k}}}}}"), v);
        }
        let dst = ws.root.join(rel);
        if py::read_text(&dst).ok().as_deref() != Some(text.as_str()) {
            base::mkdirs(dst.parent().unwrap())?;
            base::write_file(&dst, &text)?;
        }
    }
    Ok(())
}

pub fn has_swift_runner(ws: &Workspace) -> bool {
    ws.runner_dir.join("UITests").exists()
}

/// Runner 프로젝트를 준비해요 (`ensure_runner`). 소스가 프로젝트보다 새로우면 xcodegen으로 다시 만들어요.
pub fn ensure_runner(ws: &Workspace) -> Result<()> {
    if !has_swift_runner(ws) {
        return Err(
            Fail::new("이 작업공간에는 Swift 테스트(Runner/UITests)가 없습니다.")
                .hint("시나리오 파일은 qakit run <시나리오>로 실행하세요."),
        );
    }
    refresh_runner_template(ws)?;
    let spec = ws.runner_dir.join("project.yml");
    let proj = ws.runner_project().join("project.pbxproj");
    let mut newest = mtime(&spec).unwrap_or(f64::MIN);
    for f in base::rglob(&ws.runner_dir.join("UITests")) {
        if f.extension().is_some_and(|e| e == "swift") {
            newest = newest.max(mtime(&f).unwrap_or(f64::MIN));
        }
    }
    if !proj.exists() || mtime(&proj).unwrap_or(0.0) < newest {
        if base::which("xcodegen").is_none() {
            return Err(Fail::new("xcodegen이 없습니다.").hint("brew install xcodegen"));
        }
        base::run(
            &["xcodegen", "generate", "--quiet"],
            RunOptions {
                cwd: Some(&ws.runner_dir),
                ..RunOptions::checked()
            },
        )?;
    }
    Ok(())
}

/// Runner 테스트 코드를 빌드해요 (`build_runner`). 로그는 `log_path`에 남겨요.
pub fn build_runner(ws: &Workspace, udid: &str, log_path: &Path) -> Result<()> {
    ensure_runner(ws)?;
    let r = sh(&[
        "xcodebuild".to_string(),
        "build-for-testing".into(),
        "-project".into(),
        ws.runner_project().display().to_string(),
        "-scheme".into(),
        RUNNER_SCHEME.into(),
        "-destination".into(),
        format!("id={udid}"),
        "-derivedDataPath".into(),
        ws.build_dir.join("runner").display().to_string(),
    ])?;
    base::write_file(log_path, &r.stdout)?;
    if r.code != 0 {
        let errors = error_lines(&r.stdout, 15);
        let hint = if errors.is_empty() {
            format!("로그: {}", log_path.display())
        } else {
            errors.join("\n   ")
        };
        return Err(Fail::new("테스트 코드 빌드 실패").hint(hint));
    }
    Ok(())
}

// ─────────────────────────────── 테스트 실행 공통 ───────────────────────────────

/// `test-without-building`에 넘길 환경 변수 (`test_env`): 지금 환경에 `TEST_RUNNER_QA_*`를 더해요.
pub fn test_env(ws: &Workspace, extra: &[(String, String)]) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = std::env::vars().collect();
    let mut put = |key: &str, value: Option<String>| {
        if let Some(value) = value {
            let key = format!("TEST_RUNNER_{key}");
            match env.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = value,
                None => env.push((key, value)),
            }
        }
    };
    put("QA_BUNDLE_ID", Some(ws.bundle_id_str()));
    let autoid = value_is(&ws.autoid, "inject").then(|| {
        if ws.device.is_some() {
            device::DEVICE_AUTOID_PATH.to_string()
        } else {
            ws.autoid_dylib().display().to_string()
        }
    });
    put("QA_AUTOID_DYLIB", autoid);
    put("QA_DEVICE", ws.device.as_ref().map(|_| "1".to_string()));
    if ws.device.is_none() {
        put(
            "QA_TAPS_FILE",
            Some(run::taps_path(ws, true).display().to_string()),
        );
    }
    put("QA_LANGUAGE", ws.language.as_ref().map(Value::py_str));
    put("QA_LOCALE", ws.locale.as_ref().map(Value::py_str));
    put("QA_RESULTS_DIR", Some(ws.results_dir.display().to_string()));
    put(
        "QA_SECRETS_FILE",
        ws.secrets_path.as_ref().map(|p| p.display().to_string()),
    );
    for (k, v) in ws.secrets() {
        put(&format!("QA_SECRET_{k}"), Some(v));
    }
    for (k, v) in extra {
        put(&format!("QA_ARG_{k}"), Some(v.clone()));
    }
    env
}

/// 실행 한 번의 결과 폴더: `results/<날짜>/<시-분-초>_<종류>[_<이름>][_<실기기>]/` (`new_run_dir`).
pub fn new_run_dir(ws: &Workspace, label: &str, name: Option<&str>) -> Result<PathBuf> {
    let (y, mo, d, h, mi, s) = base::local_now();
    let mut folder = format!("{h:02}-{mi:02}-{s:02}_{label}");
    if let Some(n) = name.map(base::slug).filter(|n| !n.is_empty()) {
        folder.push_str(&format!("_{n}"));
    }
    if let Some(dev) = &ws.device {
        let model = if dev.model.is_empty() {
            "device"
        } else {
            &dev.model
        };
        let s = base::slug(model);
        folder.push_str(&format!("_{}", if s.is_empty() { "device" } else { &s }));
    }
    let dir = ws
        .results_dir
        .join(format!("{y:04}-{mo:02}-{d:02}"))
        .join(folder);
    base::mkdirs(&dir)?;
    Ok(dir)
}

/// 심볼릭 링크를 다시 걸어요 (`_relink`). 링크는 상대 경로예요.
pub fn relink(link: &Path, target: &Path) {
    if link.is_symlink() || link.exists() {
        let _ = std::fs::remove_file(link);
    }
    let rel = base::relpath(target, link.parent().unwrap_or(Path::new(".")));
    let _ = std::os::unix::fs::symlink(rel, link);
}

/// `xcodebuild test` 실행 (`run_tests`) → `(성공, xcresult 경로, 가린 출력)`.
pub fn run_tests(
    ws: &mut Workspace,
    only: &[String],
    extra: &[(String, String)],
    label: &str,
    quiet: bool,
) -> Result<(bool, PathBuf, String)> {
    let _ = std::fs::create_dir(&ws.results_dir);
    ensure_autoid(ws)?;
    let udid = device::ensure_booted(ws)?;
    if !device::app_installed(&udid, &ws.bundle_id_str(), None)? {
        return Err(Fail::new(format!(
            "시뮬레이터에 {}가 설치되어 있지 않습니다.",
            ws.bundle_id_str()
        ))
        .hint("qakit build-app"));
    }
    run::serve_stop(&udid, Some(&format!("qakit {label}")), false, false);
    let name = (!only.is_empty()).then(|| {
        only.iter()
            .take(2)
            .map(|o| o.split('/').next().unwrap_or_default().to_string())
            .collect::<Vec<_>>()
            .join("-")
    });
    let rd = new_run_dir(ws, label, name.as_deref())?;
    build_runner(ws, &udid, &rd.join("build.log"))?;
    let xcresult = rd.join("result.xcresult");
    let mut cmd = vec![
        "xcodebuild".to_string(),
        "test-without-building".into(),
        "-project".into(),
        ws.runner_project().display().to_string(),
        "-scheme".into(),
        RUNNER_SCHEME.into(),
        "-destination".into(),
        format!("id={udid}"),
        "-derivedDataPath".into(),
        ws.build_dir.join("runner").display().to_string(),
        "-resultBundlePath".into(),
        xcresult.display().to_string(),
    ];
    for o in only {
        cmd.push("-only-testing".into());
        cmd.push(if o.starts_with("UITests/") {
            o.clone()
        } else {
            format!("UITests/{o}")
        });
    }
    if only.is_empty() {
        cmd.push("-skip-testing".into());
        cmd.push("UITests/QAKitDumpTests".into());
    }
    execute_xctest(ws, &cmd, extra, label, &xcresult, quiet, None, None)
}

fn shown_re() -> &'static regex::Regex {
    static R: OnceLock<regex::Regex> = OnceLock::new();
    R.get_or_init(|| {
        py::re_static(
            r"Test Case .* (passed|failed|started)|error:|\[qakit-|Executed \d+ test",
            "",
        )
    })
}

/// 줄마다 부르는 함수 (실기기 성능 측정이 실행기 신호를 봐요).
pub type OnLine<'a> = &'a mut dyn FnMut(&str);

/// xcodebuild 테스트 실행 공통 (`execute_xctest`): 출력 가리기 · 거르기, 로그, latest 링크, 실행 기록.
#[allow(clippy::too_many_arguments)]
pub fn execute_xctest(
    ws: &Workspace,
    cmd: &[String],
    extra: &[(String, String)],
    label: &str,
    xcresult: &Path,
    quiet: bool,
    history_name: Option<&str>,
    mut on_line: Option<OnLine>,
) -> Result<(bool, PathBuf, String)> {
    let mask = base::masker(&ws.secrets());
    let log_path = xcresult.parent().unwrap().join("output.log");
    let env = test_env(ws, extra);
    let (read, write) = std::io::pipe().map_err(io)?;
    let mut command = Command::new(&cmd[0]);
    command
        .args(&cmd[1..])
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdout(write.try_clone().map_err(io)?)
        .stderr(write)
        .stdin(Stdio::inherit());
    let mut child = command.spawn().map_err(io)?;
    drop(command);
    let _guard = base::children::track(child.id());
    let mut log = std::fs::File::create(&log_path).map_err(io)?;
    let mut lines = String::new();
    let mut reader = BufReader::new(read);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf).map_err(io)?;
        if n == 0 {
            break;
        }
        let line = mask(&String::from_utf8_lossy(&buf));
        let _ = log.write_all(line.as_bytes());
        lines.push_str(&line);
        if let Some(f) = on_line.as_mut() {
            f(&line);
        }
        if !quiet && shown_re().is_match(&line) {
            info(&format!("  {}", simplify_line(py::rstrip(&line))));
        }
    }
    let status = child.wait().map_err(io)?;
    drop(log);

    relink(
        &ws.results_dir.join("latest"),
        xcresult.parent().unwrap_or(Path::new(".")),
    );
    let latest = ws.results_dir.join("latest.xcresult");
    if latest.is_symlink() || latest.exists() {
        let _ = std::fs::remove_file(&latest);
    }
    if xcresult.exists() {
        relink(&latest, xcresult);
        if label != "dump" {
            record_history(ws, xcresult, label, history_name)?;
        }
    }
    Ok((status.success(), xcresult.to_path_buf(), lines))
}

/// 결과 폴더의 `results/` 기준 상대 경로 (`results_rel`).
pub fn results_rel(ws: &Workspace, path: &Path) -> Option<String> {
    let path = path.canonicalize().ok()?;
    let root = ws.results_dir.canonicalize().ok()?;
    path.strip_prefix(&root)
        .ok()
        .map(|p| p.display().to_string())
        .map(|s| if s.is_empty() { ".".into() } else { s })
}

/// xcresult의 테스트 케이스 노드 (`walk`).
pub fn test_cases(tree: &Json) -> Vec<Json> {
    fn walk(node: &Json, out: &mut Vec<Json>) {
        if node.get("nodeType").and_then(Json::as_str) == Some("Test Case") {
            out.push(node.clone());
        }
        for c in node
            .get("children")
            .and_then(Json::as_list)
            .into_iter()
            .flatten()
        {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    for n in tree
        .get("testNodes")
        .and_then(Json::as_list)
        .into_iter()
        .flatten()
    {
        walk(n, &mut out);
    }
    out
}

/// `round(x, 1)`: 정수면 정수 그대로예요.
pub fn round1(value: Option<&Json>) -> Json {
    match value {
        Some(Json::Int(s)) => Json::Int(s.clone()),
        Some(Json::Float(f)) => Json::Float(py_round(*f, 1)),
        None => Json::int(0),
        Some(other) => other.clone(),
    }
}

/// `round(f, n)` (반올림 짝수, 십진 표현 기준).
pub fn py_round(f: f64, n: usize) -> f64 {
    format!("{f:.n$}").parse().unwrap_or(f)
}

/// 앱 상태에서 실행 기록에 남길 키 (`{k: state.get(k) for k in (...) if k in state}`).
pub fn history_app(state: &Json) -> Json {
    let mut out = Json::dict();
    for k in ["branch", "commit", "dirtyFiles"] {
        if let Some(v) = state.get(k) {
            out.set(k, v.clone());
        }
    }
    out
}

static DRAFT_RUN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 이 프로세스의 실행은 초안 재생이에요: 기록 줄에 `"draft": true`를 붙여요.
pub fn mark_draft_run() {
    DRAFT_RUN.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub fn append_history(ws: &Workspace, row: &Json) -> Result<()> {
    let marked;
    let row = if DRAFT_RUN.load(std::sync::atomic::Ordering::Relaxed)
        && row.get("kind").and_then(Json::as_str) == Some("run")
    {
        let mut r = row.clone();
        r.set("draft", Json::Bool(true));
        marked = r;
        &marked
    } else {
        row
    };
    let path = ws.root.join("history.jsonl");
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(io)?;
    writeln!(f, "{}", row.dumps(None)).map_err(io)
}

/// 실행 기록 한 줄씩 (`record_history`, history.jsonl).
pub fn record_history(
    ws: &Workspace,
    xcresult: &Path,
    kind: &str,
    scenario: Option<&str>,
) -> Result<()> {
    let r = sh(&[
        "xcrun",
        "xcresulttool",
        "get",
        "test-results",
        "tests",
        "--path",
        &xcresult.display().to_string(),
    ])?;
    let text = if r.stdout.is_empty() { "{}" } else { &r.stdout };
    let Some(tree) = Json::loads(text) else {
        return Ok(());
    };
    let cases = test_cases(&tree);
    let state = results::app_state(ws);
    for c in cases {
        let test = match scenario {
            Some(s) => Json::str(s),
            None => c
                .get("nodeIdentifier")
                .or_else(|| c.get("name"))
                .cloned()
                .unwrap_or(Json::Null),
        };
        let row = Json::from_pairs([
            ("at", Json::str(base::iso_now())),
            ("kind", Json::str(kind)),
            ("test", test),
            ("result", c.get("result").cloned().unwrap_or(Json::Null)),
            ("seconds", round1(c.get("durationInSeconds"))),
            (
                "dir",
                Json::opt_str(results_rel(ws, xcresult.parent().unwrap())),
            ),
            ("app", history_app(&state)),
            ("kit", Json::str(kit_version())),
        ]);
        append_history(ws, &row)?;
    }
    Ok(())
}

/// QA 폴더 README.md의 자동 목록을 갱신해요 (`update_readme`). README 때문에 본 작업이 실패하지 않게 경고만 해요.
pub fn update_readme(ws: &Workspace, quiet: bool) {
    let raw = ws
        .cfg
        .get("app")
        .and_then(Value::as_map)
        .and_then(|m| m.get("project"))
        .map(Value::py_str)
        .unwrap_or_default();
    match qa_readme::write(
        &ws.root,
        &ws.name_str(),
        &format!("테스트 대상 앱: `{raw}`"),
    ) {
        Ok(changed) => {
            if changed && !quiet {
                ok(&format!(
                    "README 갱신: {}",
                    ws.root.join("README.md").display()
                ));
            }
        }
        Err(e) => warn(&format!("README 갱신 실패: {e}")),
    }
}

pub fn cmd_readme(workspace: Option<&str>) -> Result<()> {
    let ws = base::find_workspace(workspace)?;
    update_readme(&ws, false);
    ok(&ws.root.join("README.md").display().to_string());
    Ok(())
}

static KIT_VERSION: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// 도구 버전 `VERSION+커밋` (`kit_version`). 한 번 실행 안에서는 다시 써요.
pub fn kit_version() -> String {
    KIT_VERSION
        .lock()
        .unwrap()
        .get_or_insert_with(read_kit_version)
        .clone()
}

/// 기억해 둔 도구 버전을 버려요 (`kit_version.cache_clear()`). `qakit update`가 받은 뒤 다시 읽어요.
pub fn forget_kit_version() {
    *KIT_VERSION.lock().unwrap() = None;
}

fn read_kit_version() -> String {
    let file = kit_dir().join("VERSION");
    let v = if file.exists() {
        py::strip(&std::fs::read_to_string(&file).unwrap_or_default()).to_string()
    } else {
        "dev".into()
    };
    match results::git(kit_dir(), &["rev-parse", "--short", "HEAD"]) {
        Some(c) if !c.is_empty() => format!("{v}+{c}"),
        _ => v,
    }
}

fn simplify_re() -> &'static regex::Regex {
    static R: OnceLock<regex::Regex> = OnceLock::new();
    R.get_or_init(|| py::re_static(r"^.*Test Case '-\[UITests\.(\S+) (\S+)\]' ", ""))
}

/// xcodebuild 테스트 출력 한 줄을 짧게 (`simplify_line`).
pub fn simplify_line(line: &str) -> String {
    let line = simplify_re().replace(line, "$1/$2 ");
    line.replace(" started.", " …")
        .replace(" passed ", " ✅ ")
        .replace(" failed ", " ❌ ")
}
