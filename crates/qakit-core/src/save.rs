//! 저장 · 복구 · 기록 · install-skill · serve · do (`70_save_do.py`, `86_ui_server.py`의 `cmd_do`).

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::base::{self, info, ok, warn, Fail, Result, Workspace};
use crate::py::{self, Json};
use crate::results::{self, git};
use crate::run::{self, ServeError};
use crate::tools::scenario;
use crate::{build, device, setup};

// ─────────────────────────────── 저장 · 복구 · 기록 ───────────────────────────────

/// 결과물로 보는 파일과 폴더 (`USER_FILES`).
pub const USER_FILES: [&str; 12] = [
    "README.md",
    "qakit.yml",
    "NOTES.md",
    "AGENTS.md",
    "CLAUDE.md",
    "secrets.example.txt",
    ".gitignore",
    "history.jsonl",
    "scenarios",
    "steps",
    "Runner/UITests/Pages",
    "Runner/UITests/Flows",
];

/// 보관소 (`ARCHIVE_DIR`).
pub fn archive_dir() -> PathBuf {
    base::home_dir().join(".qakit").join("archive")
}

/// 작업공간의 결과물 파일 (`user_files`). 폴더는 안의 파일을 경로 순서로 넣어요.
pub fn user_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in USER_FILES {
        let p = root.join(entry);
        if p.is_file() {
            out.push(p);
        } else if p.is_dir() {
            let mut all = base::rglob(&p);
            base::sort_paths(&mut all);
            out.extend(
                all.into_iter()
                    .filter(|f| f.is_file() && f.file_name().is_some_and(|n| n != ".DS_Store")),
            );
        }
    }
    out
}

/// 파일 내용의 sha1 앞 12자리 (`file_hash`).
pub fn file_hash(path: &Path) -> String {
    let bytes = std::fs::read(path).unwrap_or_default();
    let mut h = crate::hash::Sha1::new();
    h.update(&bytes);
    h.hexdigest()[..12].to_string()
}

fn rel(path: &Path, root: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .display()
        .to_string()
}

fn copy_into(src: &Path, dest: &Path) -> Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Fail::new(e.to_string()))?;
    }
    std::fs::copy(src, dest).map_err(|e| Fail::new(format!("{}: {e}", src.display())))?;
    Ok(())
}

/// `qakit save`: 결과물 목록과 해시를 `qa.lock.json`에 남기고 보관소에 복사해요.
pub fn cmd_save(workspace: Option<&str>, message: Option<&str>) -> Result<()> {
    let ws = base::find_workspace(workspace)?;
    build::update_readme(&ws, false);
    let files: Vec<(String, String)> = user_files(&ws.root)
        .iter()
        .map(|f| (rel(f, &ws.root), file_hash(f)))
        .collect();
    let state = results::app_state(&ws);
    let mut app = Json::dict();
    for k in ["branch", "commit"] {
        if let Some(v) = state.get(k) {
            app.set(k, v.clone());
        }
    }
    let saved_at = base::iso_now();
    let lock = Json::from_pairs([
        ("name", Json::from_yaml(&ws.name)),
        ("savedAt", Json::str(&saved_at)),
        ("message", Json::str(message.unwrap_or_default())),
        ("kit", Json::str(build::kit_version())),
        ("app", app),
        (
            "files",
            Json::Dict(
                files
                    .iter()
                    .map(|(k, h)| (k.clone(), Json::str(h)))
                    .collect(),
            ),
        ),
    ]);
    base::write_file(&ws.root.join("qa.lock.json"), lock.dumps(Some(2)))?;
    let dest_root = archive_dir().join(ws.name_str());
    let snap = dest_root.join(saved_at.replace(':', ""));
    for target in [snap, dest_root.join("latest")] {
        if target.exists() {
            let _ = std::fs::remove_dir_all(&target);
        }
        for r in files
            .iter()
            .map(|(k, _)| k.as_str())
            .chain(["qa.lock.json"])
        {
            copy_into(&ws.root.join(r), &target.join(r))?;
        }
    }
    let mut snaps: Vec<PathBuf> = std::fs::read_dir(&dest_root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n != "latest"))
        .collect();
    base::sort_paths(&mut snaps);
    if snaps.len() > 20 {
        for old in &snaps[..snaps.len() - 20] {
            let _ = std::fs::remove_dir_all(old);
        }
    }
    ok(&format!(
        "저장: 파일 {}개 → qa.lock.json, 보관소 {}/latest",
        files.len(),
        dest_root.display()
    ));
    if git(&ws.root, &["ls-files", "--error-unmatch", "qa.lock.json"]).is_some() {
        info("ℹ️  이 폴더는 git으로 관리 중입니다. 커밋은 평소처럼: git add QA && git commit");
    }
    Ok(())
}

/// `qakit restore` 인자.
pub struct RestoreArgs {
    pub workspace: Option<String>,
    pub from_name: Option<String>,
    pub to: Option<String>,
    pub force: bool,
}

/// `qakit restore`: (보관소에서 복사) → 생성물 다시 만들기 → 해시 확인 → 앱 설치 확인.
pub fn cmd_restore(args: &RestoreArgs) -> Result<()> {
    let mut workspace = args.workspace.clone();
    if let Some(from) = args.from_name.as_deref().filter(|s| !s.is_empty()) {
        let archive = archive_dir();
        let src = archive.join(from).join("latest");
        if !src.exists() {
            let names = if archive.exists() {
                std::fs::read_dir(&archive)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                "(없음)".into()
            };
            return Err(Fail::new(format!("보관소에 '{from}'이(가) 없습니다."))
                .hint(format!("보관소 목록: {names}")));
        }
        let cwd = std::env::current_dir().unwrap_or_default();
        let dest = match args.to.as_deref().filter(|s| !s.is_empty()) {
            Some(to) => base::resolve(&base::expand_user(to), &cwd),
            None => cwd.join("QA"),
        };
        if dest.join("qakit.yml").exists() && !args.force {
            return Err(
                Fail::new(format!("이미 작업공간이 있습니다: {}", dest.display()))
                    .hint("덮어쓰려면 --force"),
            );
        }
        for f in base::rglob(&src) {
            if f.is_file() {
                copy_into(&f, &dest.join(f.strip_prefix(&src).unwrap()))?;
            }
        }
        ok(&format!("보관소 → {}", dest.display()));
        workspace = Some(dest.display().to_string());
    }
    let mut ws = base::find_workspace(workspace.as_deref())?;
    let lock_path = ws.root.join("qa.lock.json");
    if lock_path.exists() {
        let lock = py::read_text(&lock_path)
            .ok()
            .and_then(|t| Json::loads(&t))
            .ok_or_else(|| Fail::new(format!("{}: JSON 형식 오류", lock_path.display())))?;
        let files = lock
            .get("files")
            .and_then(Json::as_dict)
            .cloned()
            .unwrap_or_default();
        let (mut missing, mut changed) = (Vec::new(), Vec::new());
        for (r, h) in &files {
            let f = ws.root.join(r);
            if !f.exists() {
                missing.push(r.clone());
            } else if Json::str(file_hash(&f)) != *h {
                changed.push(r.clone());
            }
        }
        let head = |v: &[String]| v.iter().take(10).cloned().collect::<Vec<_>>().join(", ");
        if !missing.is_empty() {
            warn(&format!(
                "저장 기록에 있는데 없는 파일 {}개: {}",
                missing.len(),
                head(&missing)
            ));
        }
        if !changed.is_empty() {
            info(&format!(
                "ℹ️  저장 이후 바뀐 파일 {}개: {}",
                changed.len(),
                head(&changed)
            ));
        }
        if missing.is_empty() {
            let app = lock.get("app").cloned().unwrap_or_else(Json::dict);
            let field =
                |d: &Json, k: &str| d.get(k).map(Json::py_str).unwrap_or_else(|| "None".into());
            ok(&format!(
                "결과물 {}개 확인 (저장: {}, 앱 {}@{})",
                files.len(),
                field(&lock, "savedAt"),
                field(&app, "branch"),
                field(&app, "commit")
            ));
        }
    } else {
        warn("qa.lock.json이 없습니다 (qakit save로 만든 적 없음). 있는 파일로 복구합니다.");
    }
    if build::has_swift_runner(&ws) {
        build::refresh_runner_template(&ws)?;
    }
    results::generate_ids(&ws, false)?;
    let udid = device::ensure_booted(&mut ws)?;
    let (changed_app, why, _) = results::app_changed(&ws);
    if changed_app || !device::app_installed(&udid, &ws.bundle_id_str(), None)? {
        info(&format!(
            "앱 빌드·설치: {}",
            if why.is_empty() {
                "설치 안 됨"
            } else {
                &why
            }
        ));
        setup::cmd_build_app_ws(&mut ws)?;
    }
    let secrets_missing = ws.secrets_path.as_ref().is_none_or(|p| !p.exists());
    if secrets_missing && ws.root.join("secrets.example.txt").exists() {
        let path = ws
            .secrets_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "None".into());
        warn(&format!(
            "secrets.txt가 없습니다 (보안상 저장·복구하지 않음). {path}에 다시 넣으세요."
        ));
    }
    build::update_readme(&ws, true);
    let scenarios = base::glob_sorted(&ws.root.join("scenarios"), ".qa.yml");
    ok("복구 완료 — AI 없이 바로 실행할 수 있습니다:");
    for p in scenarios.iter().take(10) {
        let name = p
            .file_name()
            .unwrap()
            .to_string_lossy()
            .replace(".qa.yml", "");
        info(&format!("   qakit run {name}"));
    }
    if build::has_swift_runner(&ws) {
        info("   qakit test   (Swift 테스트)");
    }
    Ok(())
}

/// 파이썬 `rows[-n:]`.
fn tail<T>(rows: &[T], n: i64) -> &[T] {
    let len = rows.len() as i64;
    let start = if n > 0 {
        (len - n).max(0)
    } else {
        (-n).min(len)
    };
    &rows[start as usize..]
}

/// `qakit history`: 실행 기록 보기.
pub fn cmd_history(workspace: Option<&str>, n: i64, test: Option<&str>) -> Result<()> {
    let ws = base::find_workspace(workspace)?;
    let f = ws.root.join("history.jsonl");
    if !f.exists() {
        return Err(
            Fail::new("실행 기록이 없습니다.").hint("qakit run / qakit test를 실행하면 쌓입니다.")
        );
    }
    let text = py::read_text(&f).map_err(|e| Fail::new(e.to_string()))?;
    let mut rows = Vec::new();
    for line in py::splitlines(&text) {
        if py::strip(line).is_empty() {
            continue;
        }
        rows.push(Json::loads(line).ok_or_else(|| Fail::new("history.jsonl: JSON 형식 오류"))?);
    }
    if let Some(test) = test.filter(|t| !t.is_empty()) {
        rows.retain(|r| r.get_str("test").unwrap_or_default().contains(test));
    }
    let get = |d: &Json, k: &str, default: &str| {
        d.get(k)
            .map(Json::py_str)
            .unwrap_or_else(|| default.to_string())
    };
    for r in tail(&rows, n) {
        let mark = match r.get_str("result") {
            Some("Passed") => "✅",
            Some("Failed") => "❌",
            Some("Skipped") => "⏭",
            _ => "•",
        };
        let app = r.get("app").cloned().unwrap_or_else(Json::dict);
        println!(
            "{}  {mark} {:<45} {:>6}s  앱 {}@{}  [{}]",
            get(r, "at", ""),
            get(r, "test", ""),
            get(r, "seconds", "0"),
            get(&app, "branch", "-"),
            get(&app, "commit", "-"),
            get(r, "kind", "None"),
        );
    }
    Ok(())
}

// ─────────────────────────────── install-skill ───────────────────────────────

/// 레포 이름이 ios-qa-kit이던 때의 스킬 이름 (`OLD_SKILL_NAMES`).
const OLD_SKILL_NAMES: [&str; 1] = ["ios-qa-kit"];

/// 설치할 링크 `(링크, 대상, 이름)` (`skill_links`). 링크는 이 프로세스가 끝나도 남으니 도구 폴더의 `bin/qakit`을
/// 가리켜요(D-39).
pub fn skill_links() -> Vec<(PathBuf, PathBuf, &'static str)> {
    let kit = base::kit_dir();
    let home = base::home_dir();
    let skill = kit.join("skills").join("qa-kit");
    vec![
        (
            home.join(".claude").join("skills").join("qa-kit"),
            skill.clone(),
            "Claude Code 스킬",
        ),
        (
            home.join(".agents").join("skills").join("qa-kit"),
            skill,
            "Codex 스킬",
        ),
        (
            home.join(".local").join("bin").join("qakit"),
            kit.join("bin").join("qakit"),
            "qakit 명령",
        ),
    ]
}

pub fn is_symlink(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

/// 이 도구의 옛 스킬 폴더(`…/skills/ios-qa-kit`)를 가리키는 링크 (`old_skill_links`).
fn old_skill_links() -> Vec<(PathBuf, &'static str)> {
    let home = base::home_dir();
    let mut found = Vec::new();
    for old in OLD_SKILL_NAMES {
        for (dir, label) in [
            (home.join(".claude").join("skills"), "Claude Code 스킬"),
            (home.join(".agents").join("skills"), "Codex 스킬"),
        ] {
            let link = dir.join(old);
            if !is_symlink(&link) {
                continue;
            }
            let Ok(dest) = std::fs::read_link(&link) else {
                continue;
            };
            let parent_is_skills = dest
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|n| n == "skills");
            if dest.file_name().is_some_and(|n| n == old) && parent_is_skills {
                found.push((link, label));
            }
        }
    }
    found
}

/// 옛 이름 스킬 링크를 지우고 새 이름 링크를 만들어요 (`migrate_old_skill_links`).
pub fn migrate_old_skill_links() -> Result<bool> {
    let found = old_skill_links();
    for (link, label) in &found {
        let _ = std::fs::remove_file(link);
        let new = link.with_file_name("qa-kit");
        if !new.exists() && !is_symlink(&new) {
            symlink(&base::kit_dir().join("skills").join("qa-kit"), &new)?;
        }
        ok(&format!(
            "옮김: {label} {} → {}  (이제 /qa-kit, $qa-kit으로 부릅니다)",
            link.display(),
            new.display()
        ));
    }
    Ok(!found.is_empty())
}

fn symlink(target: &Path, link: &Path) -> Result<()> {
    std::os::unix::fs::symlink(target, link)
        .map_err(|e| Fail::new(format!("{}: {e}", link.display())))
}

/// `qakit install-skill`: 스킬을 Claude Code · Codex에, qakit을 PATH에 심볼릭 링크로 설치해요.
pub fn cmd_install_skill(uninstall: bool) -> Result<()> {
    if uninstall {
        for (link, label) in old_skill_links() {
            let _ = std::fs::remove_file(&link);
            ok(&format!("제거: {label} ({})", link.display()));
        }
    } else {
        migrate_old_skill_links()?;
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    for (link, target, label) in skill_links() {
        if uninstall {
            if is_symlink(&link) {
                let _ = std::fs::remove_file(&link);
                ok(&format!("제거: {label} ({})", link.display()));
            }
            continue;
        }
        if is_symlink(&link) {
            if base::resolve(&link, &cwd) == base::resolve(&target, &cwd) {
                ok(&format!("이미 설치됨: {label} → {}", link.display()));
                continue;
            }
            let _ = std::fs::remove_file(&link);
        } else if link.exists() {
            warn(&format!(
                "건너뜀: {}가 이미 있습니다 (링크 아님). 직접 확인하세요.",
                link.display()
            ));
            continue;
        }
        if let Some(parent) = link.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Fail::new(e.to_string()))?;
        }
        symlink(&target, &link)?;
        ok(&format!("설치: {label} → {}", link.display()));
    }
    let local_bin = base::home_dir().join(".local").join("bin");
    let path = std::env::var("PATH").unwrap_or_default();
    if !uninstall && !path.contains(&local_bin.display().to_string()) {
        warn("~/.local/bin이 PATH에 없습니다. 셸 설정에 추가하세요: export PATH=\"$HOME/.local/bin:$PATH\"");
    }
    Ok(())
}

// ─────────────────────────────── serve ───────────────────────────────

/// 상주 실행기를 띄울 기기 (`_serve_udid`): 실기기면 그 udid, 아니면 시뮬레이터(꺼져 있으면 부팅).
pub fn serve_udid(ws: &mut Workspace) -> Result<String> {
    match &ws.device {
        Some(d) => Ok(d.udid.clone()),
        None => device::ensure_booted(ws),
    }
}

/// `qakit serve` 인자.
pub struct ServeArgs {
    pub workspace: Option<String>,
    pub status: bool,
    pub stop: bool,
    pub idle: i64,
    pub no_launch: bool,
}

/// `qakit serve`: 상주 실행기 띄우기 · 상태 · 멈추기.
pub fn cmd_serve(args: &ServeArgs) -> Result<()> {
    let mut ws = base::find_workspace(args.workspace.as_deref())?;
    let udid = serve_udid(&mut ws)?;
    let st = run::serve_load(&udid);
    let field = |st: &Json, k: &str| st.get(k).map(Json::py_str).unwrap_or_else(|| "None".into());
    if args.status {
        match &st {
            Some(st) if run::serve_alive(st) => {
                let stale =
                    st.get_str("runnerHash") != Some(run::scenario_runner_source_hash().as_str());
                let where_ = match &ws.device {
                    Some(d) => format!(
                        "실기기 {} ({})",
                        d.name,
                        if st.get_truthy("usbmux") {
                            "USB"
                        } else {
                            "Wi-Fi"
                        }
                    ),
                    None => ws.simulator.clone(),
                };
                ok(&format!(
                    "상주 실행기 실행 중: {where_} · 포트 {} · {} 시작 · {}{}",
                    field(st, "port"),
                    field(st, "started"),
                    field(st, "workspace"),
                    if stale {
                        " (실행기 코드가 바뀜 → 다음 명령 때 다시 띄움)"
                    } else {
                        ""
                    }
                ));
            }
            _ => {
                info(&format!(
                    "상주 실행기 없음{}",
                    if st.is_some() {
                        " (기록만 남아 있어 정리함)"
                    } else {
                        ""
                    }
                ));
                if st.is_some() {
                    run::serve_stop(&udid, None, true, false);
                }
            }
        }
        return Ok(());
    }
    if args.stop {
        if run::serve_stop(&udid, None, false, false) {
            ok("상주 실행기를 멈췄습니다");
        } else {
            info("상주 실행기 없음");
        }
        return Ok(());
    }
    {
        let _lock = device::sim_lock(&mut ws, "qakit serve")?;
        if let Some(st) = &st {
            if run::serve_alive(st)
                && st.get_str("workspace") == Some(ws.root.display().to_string().as_str())
                && run::serve_same_app(&ws, st)
                && st.get_str("runnerHash") == Some(run::scenario_runner_source_hash().as_str())
            {
                ok(&format!(
                    "이미 실행 중입니다 (포트 {}). 멈추려면 qakit serve --stop",
                    field(st, "port")
                ));
                return Ok(());
            }
        }
        run::serve_stop(&udid, None, true, false);
        run::serve_start(&mut ws, &udid, args.idle, !args.no_launch)?;
    }
    info("이제 qakit do '<단계>' 로 바로 실행합니다. 예) qakit do 'tap: <ID>'  ·  qakit do dump");
    Ok(())
}

// ─────────────────────────────── do 기록 ───────────────────────────────

/// 상주 실행기 명령 이름 → 경로 (`SERVE_COMMANDS`).
pub fn serve_command(text: &str) -> Option<&'static str> {
    match text {
        "dump" => Some("/dump"),
        "launch" => Some("/launch"),
        "ping" => Some("/ping"),
        "reset" => Some("/reset"),
        _ => None,
    }
}

pub fn do_log_path(ws: &Workspace) -> PathBuf {
    ws.root.join(".qakit").join("do-steps.jsonl")
}

/// 기록 줄들에서 마지막 launch 이후 단계 (`do_log_read`의 본문).
fn steps_of(text: &str) -> (Vec<String>, bool) {
    let mut steps = Vec::new();
    let mut from_launch = false;
    for line in py::splitlines(text) {
        let Some(row) = Json::loads(line) else {
            continue;
        };
        if row.get_str("event") == Some("launch") {
            steps.clear();
            from_launch = true;
        } else if let Some(step) = row.get("step").filter(|s| s.truthy()) {
            steps.push(step.py_str());
        }
    }
    (steps, from_launch)
}

/// 마지막 `qakit do launch` 이후 통과한 단계 (`do_log_read`) → `(단계 목록, launch부터인지)`.
pub fn do_log_read(ws: &Workspace) -> (Vec<String>, bool) {
    match py::read_text(&do_log_path(ws)) {
        Ok(text) => steps_of(&text),
        Err(_) => (Vec::new(), false),
    }
}

/// 직접 터치 커서 기록 (`touch_mark`). 화면 대비 0~1 좌표 그대로예요.
pub fn touch_mark(ws: &Workspace, kind: &str, x: f64, y: f64) {
    let round = |v: f64, n: i32| {
        let p = 10f64.powi(n);
        (v * p).round() / p
    };
    let row = Json::from_pairs([
        ("t", Json::float(round(base::unix_now(), 3))),
        ("kind", Json::str(kind)),
        ("x", Json::float(round(x, 4))),
        ("y", Json::float(round(y, 4))),
        ("w", Json::int(0)),
        ("h", Json::int(0)),
        ("sw", Json::int(1)),
        ("sh", Json::int(1)),
    ]);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(run::taps_path(ws, false))
    {
        let _ = writeln!(f, "{}", row.dumps(None));
    }
}

/// launch로 비우기 전 기록을 몇 개까지 남기나 (`DO_LOG_KEEP`).
pub const DO_LOG_KEEP: usize = 10;

pub fn do_log_prev_dir(ws: &Workspace) -> PathBuf {
    ws.root.join(".qakit").join("do-steps-prev")
}

fn stamp_now() -> String {
    let (y, mo, d, h, mi, s) = base::local_now();
    format!("{y:04}-{mo:02}-{d:02}_{h:02}-{mi:02}-{s:02}")
}

/// 지금 기록에 단계가 있으면 이전 기록 폴더에 남겨요 (`do_log_backup`) → 이름.
pub fn do_log_backup(ws: &Workspace) -> Option<String> {
    let (steps, _) = do_log_read(ws);
    if steps.is_empty() {
        return None;
    }
    let d = do_log_prev_dir(ws);
    let _ = std::fs::create_dir_all(&d);
    let mut name = stamp_now();
    let mut n = 1;
    while d.join(format!("{name}.jsonl")).exists() {
        n += 1;
        name = format!("{}-{n}", stamp_now());
    }
    let _ = std::fs::copy(do_log_path(ws), d.join(format!("{name}.jsonl")));
    let olds = base::glob_sorted(&d, ".jsonl");
    if olds.len() > DO_LOG_KEEP {
        for old in &olds[..olds.len() - DO_LOG_KEEP] {
            let _ = std::fs::remove_file(old);
        }
    }
    Some(name)
}

/// 남겨 둔 이전 기록 하나.
pub struct PrevLog {
    pub name: String,
    pub steps: Vec<String>,
}

/// 남겨 둔 이전 기록 (새 것부터) (`do_log_prev`).
pub fn do_log_prev(ws: &Workspace) -> Vec<PrevLog> {
    let mut files = base::glob_sorted(&do_log_prev_dir(ws), ".jsonl");
    files.reverse();
    files
        .iter()
        .map(|f| {
            let name = f
                .file_name()
                .unwrap()
                .to_string_lossy()
                .trim_end_matches(".jsonl")
                .to_string();
            let steps = py::read_text(f).map(|t| steps_of(&t).0).unwrap_or_default();
            PrevLog { name, steps }
        })
        .collect()
}

/// 이전 기록 하나를 지금 기록으로 (`do_log_restore`) → 단계 목록 또는 오류.
pub fn do_log_restore(ws: &Workspace, name: &str) -> std::result::Result<Vec<String>, String> {
    let src = do_log_prev_dir(ws).join(format!("{name}.jsonl"));
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_digit() || c == '_' || c == '-');
    if !valid || !src.is_file() {
        return Err(format!("이전 기록이 없습니다: {name}"));
    }
    let data = std::fs::read(&src).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&src);
    do_log_backup(ws);
    std::fs::write(do_log_path(ws), data).map_err(|e| e.to_string())?;
    Ok(do_log_read(ws).0)
}

/// 기록에 한 줄 더하기 (`do_log_write`). `reset`이면 지금 기록을 남기고 새로 시작해요.
pub fn do_log_write(ws: &Workspace, row: Json, reset: bool) {
    let f = do_log_path(ws);
    if let Some(parent) = f.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if reset {
        do_log_backup(ws);
    }
    let mut row = row;
    row.set("at", Json::str(base::iso_now()));
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(!reset)
        .truncate(reset)
        .open(&f);
    if let Ok(mut file) = file {
        let _ = writeln!(file, "{}", row.dumps(None));
    }
}

/// 단계 값을 YAML 한 줄(`{ … }` 형식)로 (`flow_text`).
pub fn flow_text(value: &Json) -> String {
    match value {
        Json::Dict(items) => format!(
            "{{ {} }}",
            items
                .iter()
                .map(|(k, v)| format!("{k}: {}", flow_text(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Json::List(items) => format!(
            "[ {} ]",
            items.iter().map(flow_text).collect::<Vec<_>>().join(", ")
        ),
        other => {
            let text = match other {
                Json::Bool(b) => b.to_string(),
                v => v.py_str(),
            };
            let first = text.chars().next();
            let quote = text.is_empty()
                || text != py::strip(&text)
                || first.is_some_and(|c| "{[\"'&*!|>%@`#-".contains(c))
                || text.chars().any(|c| ",{}[]#".contains(c))
                || text.contains(": ");
            if quote {
                format!("\"{}\"", text.replace('"', "\\\""))
            } else {
                text
            }
        }
    }
}

/// `qakit do restore [이름]`: 앱을 다시 켜며 비운 이전 기록 보기 · 되살리기.
pub fn do_restore(ws: &Workspace, name: Option<&str>) -> Result<()> {
    let prev = do_log_prev(ws);
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        if prev.is_empty() {
            info("남겨 둔 이전 기록이 없습니다 (launch가 단계가 있는 기록을 비울 때 남깁니다).");
            return Ok(());
        }
        info(&format!(
            "이전 기록 {}개 (새 것부터) — 되살리기: qakit do restore <이름>",
            prev.len()
        ));
        for p in &prev {
            let first = p
                .steps
                .first()
                .map(|s| format!("  · {}", s.chars().take(60).collect::<String>()))
                .unwrap_or_default();
            println!("  {}  단계 {}개{first}", p.name, p.steps.len());
        }
        return Ok(());
    };
    match do_log_restore(ws, name) {
        Ok(steps) => {
            ok(&format!(
                "이전 기록을 되살렸습니다: 단계 {}개 (원래 기록은 이전 기록으로 남김)",
                steps.len()
            ));
            Ok(())
        }
        Err(e) => Err(Fail::new(e).hint("qakit do restore 로 목록 보기")),
    }
}

/// `qakit do steps`: 기록된 단계 보기.
pub fn do_steps(ws: &Workspace) -> Result<()> {
    let (steps, from_launch) = do_log_read(ws);
    if steps.is_empty() {
        info("기록된 단계가 없습니다. qakit do launch 뒤 단계를 실행하면 통과한 단계가 쌓입니다.");
        return Ok(());
    }
    info(&format!(
        "{} 통과한 단계 {}개:",
        if from_launch {
            "qakit do launch 이후"
        } else {
            "기록 처음부터"
        },
        steps.len()
    ));
    for (i, st) in steps.iter().enumerate() {
        println!("  {:2}. {st}", i + 1);
    }
    println!("   → 시나리오로: qakit do save <이름>");
    Ok(())
}

/// 시나리오 이름으로 쓸 수 있는가 (`SCENARIO_NAME_RE`: `[A-Za-z0-9가-힣_.-]+`).
pub fn scenario_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ('가'..='힣').contains(&c) || "_.-".contains(c))
}

/// 시나리오 초안의 머리 정보 (`build_scenario_text`의 선택 인자).
#[derive(Default)]
pub struct ScenarioHead<'a> {
    pub title: Option<&'a str>,
    pub description: Option<&'a str>,
    pub tags: &'a [String],
    pub start: Option<&'a str>,
}

/// 시나리오 초안 글과 숫자 (`build_scenario_text`의 돌려주는 값).
pub struct ScenarioText {
    pub text: String,
    pub merged: usize,
    pub steps: usize,
    pub from_launch: bool,
}

/// qakit do 기록(또는 `recorded` — AI 세션)으로 시나리오 글을 만들어요 (`build_scenario_text`).
/// 탭 바로 다음 기다림은 탭의 expect로 합쳐요. 기록이 없으면 오류 글이에요.
pub fn build_scenario_text(
    ws: &Workspace,
    name: &str,
    head_info: &ScenarioHead,
    recorded: Option<(Vec<String>, bool)>,
) -> std::result::Result<ScenarioText, String> {
    let from_ai = recorded.is_some();
    let (steps, from_launch) = recorded.unwrap_or_else(|| do_log_read(ws));
    if steps.is_empty() {
        return Err("기록된 단계가 없습니다 (앱을 다시 켠 뒤 통과한 단계만 기록됩니다)".into());
    }
    let parsed: Vec<Json> = steps
        .iter()
        .map(|st| match scenario::parse_yaml(st) {
            Ok(Json::List(items)) if items.len() == 1 => items.into_iter().next().unwrap(),
            Ok(v) => v,
            Err(_) => Json::str(st),
        })
        .collect();
    let mut body = Vec::new();
    let mut merged = 0;
    let mut i = 0;
    if let Some(start) = head_info.start.filter(|s| !s.is_empty()) {
        body.push(format!("  - use: {start}"));
    }
    while i < steps.len() {
        let end = (i + 2).min(parsed.len());
        let pair = run::merge_tap_wait(&parsed[i..end]);
        if parsed.len() > i + 1 && pair.1 == 1 {
            let m = &pair.0[0];
            let tap_text = py::strip(&steps[i]);
            if tap_text.starts_with('{') {
                body.push(format!(
                    "  - tap: {}",
                    flow_text(m.get("tap").unwrap_or(&Json::Null))
                ));
                if let Some(t) = m.get("timeout") {
                    body.push(format!("    timeout: {}", t.py_str()));
                }
            } else {
                body.push(format!("  - {tap_text}"));
            }
            body.push(format!(
                "    expect: {}",
                flow_text(m.get("expect").unwrap_or(&Json::Null))
            ));
            if let Some(t) = m.get("expect-timeout") {
                body.push(format!("    expect-timeout: {}", t.py_str()));
            }
            merged += 1;
            i += 2;
            continue;
        }
        let lines = py::splitlines(&steps[i]);
        let (first, rest) = lines
            .split_first()
            .map(|(f, r)| (*f, r))
            .unwrap_or(("", &[]));
        body.push(format!("  - {first}"));
        body.extend(rest.iter().map(|line| format!("    {line}")));
        i += 1;
    }
    let (y, mo, d, h, mi, _) = base::local_now();
    let stamp = format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}");
    let title = head_info
        .title
        .filter(|t| !t.is_empty())
        .map(|t| flow_text(&Json::str(t)))
        .unwrap_or_else(|| name.to_string());
    let mut head = vec![format!("name: {title}")];
    let described: Vec<String> = py::splitlines(head_info.description.unwrap_or_default())
        .into_iter()
        .filter(|l| !py::strip(l).is_empty())
        .map(|l| format!("# {l}"))
        .collect();
    if described.is_empty() {
        head.push(format!(
            "# ({} 만든 초안, {stamp}) 무엇을 확인하는지 1~2줄로 바꿔 쓰고, 판정(expect)을 더한다.",
            if from_ai {
                "AI QA 세션에서 통과한 단계로"
            } else {
                "qakit do 기록에서"
            }
        ));
    } else {
        head.extend(described);
    }
    if !head_info.tags.is_empty() {
        head.push(format!(
            "tags: [{}]",
            head_info
                .tags
                .iter()
                .map(|t| flow_text(&Json::str(t)))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let start_n = usize::from(head_info.start.is_some_and(|s| !s.is_empty()));
    let mut all = head;
    all.push("steps:".into());
    all.extend(body);
    Ok(ScenarioText {
        text: format!("{}\n", all.join("\n")),
        merged,
        steps: steps.len() + start_n - merged,
        from_launch,
    })
}

/// `qakit do save <이름>`: 기록된 단계로 `scenarios/<이름>.qa.yml` 초안을 쓰고 바로 검사해요.
pub fn do_save(ws: &Workspace, name: &str, force: bool, head_info: &ScenarioHead) -> Result<()> {
    if !scenario_name_ok(name) {
        return Err(Fail::new(format!(
            "시나리오 이름으로 쓸 수 없습니다: {}",
            py::repr_str(name)
        ))
        .hint("영문·숫자·한글·-·_ 만. 예) qakit do save home-12-banner"));
    }
    if let Some(start) = head_info.start.filter(|s| !s.is_empty()) {
        if !ws
            .root
            .join("steps")
            .join(format!("{start}.qa.yml"))
            .exists()
        {
            return Err(Fail::new(format!(
                "공통 단계가 없습니다: steps/{start}.qa.yml"
            )));
        }
    }
    let target = ws.root.join("scenarios").join(format!("{name}.qa.yml"));
    if target.exists() && !force {
        return Err(
            Fail::new(format!("이미 있습니다: {}", target.display())).hint("덮어쓰려면 --force")
        );
    }
    let built = build_scenario_text(ws, name, head_info, None)
        .map_err(|e| Fail::new(e).hint("qakit do launch 뒤 단계를 실행하세요"))?;
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Fail::new(e.to_string()))?;
    }
    base::write_file(&target, &built.text)?;
    ok(&format!(
        "시나리오 초안: {} (단계 {}개{})",
        target.display(),
        built.steps,
        if built.merged > 0 {
            format!(", 탭 다음 기다림 {}곳을 탭의 expect로 합침", built.merged)
        } else {
            String::new()
        }
    ));
    if !built.from_launch {
        warn("qakit do launch 뒤의 기록이 아닙니다. 시나리오는 앱을 새로 켜고 시작하므로 앞부분(진입 단계)이 빠졌을 수 있습니다");
    }
    run::load_checked_scenario(ws, &target.display().to_string(), false)?;
    ok(&format!("형식·ID 검사 통과 → 다듬은 뒤 qakit run {name}"));
    Ok(())
}

// ─────────────────────────────── do ───────────────────────────────

/// `qakit do` 인자.
pub struct DoArgs {
    pub workspace: Option<String>,
    pub step: Vec<String>,
    pub force: bool,
    pub no_record: bool,
    pub title: Option<String>,
    pub tag: Vec<String>,
    pub start: Option<String>,
    pub timeout: i64,
    pub settle: f64,
}

/// `qakit do`: 시나리오 단계 하나를 상주 실행기로 바로 실행해요(없으면 띄워요). 통과한 단계는 기록해요.
pub fn cmd_do(args: &DoArgs) -> Result<()> {
    let mut ws = base::find_workspace(args.workspace.as_deref())?;
    let first = args.step.first().map(String::as_str).unwrap_or_default();
    if first == "steps" && args.step.len() == 1 {
        return do_steps(&ws);
    }
    if first == "restore" && args.step.len() <= 2 {
        return do_restore(&ws, args.step.get(1).map(String::as_str));
    }
    if first == "save" {
        if args.step.len() != 2 {
            return Err(Fail::new("저장할 시나리오 이름이 필요합니다.")
                .hint("예) qakit do save home-12-banner"));
        }
        let head_info = ScenarioHead {
            title: args.title.as_deref(),
            description: None,
            tags: &args.tag,
            start: args.start.as_deref(),
        };
        return do_save(&ws, &args.step[1], args.force, &head_info);
    }
    let udid = serve_udid(&mut ws)?;
    let text = py::strip(&args.step.join(" ")).to_string();
    if text.is_empty() {
        return Err(Fail::new("실행할 단계가 필요합니다.")
            .hint("예) qakit do 'tap: home_search_button'  ·  qakit do dump"));
    }
    let (path, body) = match serve_command(&text) {
        Some("/dump") => (
            "/dump",
            Json::from_pairs([("settle", Json::float(args.settle))]),
        ),
        Some(p) => (p, Json::dict()),
        None => ("/step", step_body(&ws, &text)?),
    };

    let t0 = std::time::Instant::now();
    let (res, fresh) = {
        let _lock = device::sim_lock(&mut ws, &format!("qakit do {}", head_chars(&text, 40)))?;
        let before = run::serve_load(&udid).and_then(|s| s.get("pid").cloned());
        let st = run::serve_ensure(&mut ws, &udid)?;
        let fresh = st.get("pid").cloned() != before;
        match run::serve_request(&st, path, Some(&body), args.timeout as f64) {
            Ok(res) => (res, fresh),
            Err(ServeError::Timeout) => {
                run::serve_stop(&udid, None, true, true);
                return Err(Fail::new(format!(
                    "{}초 안에 끝나지 않아 상주 실행기를 멈췄습니다 (다음 명령 때 다시 띄움).",
                    args.timeout
                ))
                .hint("앱이 계속 움직이는 화면(애니메이션)이면 XCUITest가 멈출 수 있습니다. --timeout 으로 늘릴 수 있습니다"));
            }
            Err(ServeError::Connection(e)) => {
                run::serve_stop(&udid, None, true, false);
                return Err(Fail::new(format!("상주 실행기에 연결하지 못했습니다: {e}"))
                    .hint("다시 실행하면 새로 띄웁니다"));
            }
        }
    };

    let secs = res.get("durationMs").and_then(Json::as_f64).unwrap_or(0.0) / 1000.0;
    for f in run::save_serve_files(&ws, &res, None)? {
        info(&format!("덤프 저장: {}", f.display()));
    }
    let total = t0.elapsed().as_secs_f64();
    let extra_time = if fresh {
        format!(" · 실행기 시작 포함 전체 {total:.0}초")
    } else {
        String::new()
    };
    let mask = base::masker(&ws.secrets());
    let dump = res.get("dump").filter(|d| d.truthy()).map(Json::py_str);
    if res.get_truthy("ok") {
        if path == "/launch" {
            do_log_write(
                &ws,
                Json::from_pairs([("event", Json::str("launch"))]),
                true,
            );
        } else if path == "/step" && !args.no_record {
            do_log_write(&ws, Json::from_pairs([("step", Json::str(&text))]), false);
        }
        match (path, dump) {
            ("/dump", Some(dump)) => {
                let out = mask(&dump);
                let _ = std::fs::create_dir(&ws.results_dir);
                base::write_file(&ws.results_dir.join("ui-dump.txt"), &out)?;
                if out.ends_with('\n') {
                    print!("{out}");
                } else {
                    println!("{out}");
                }
            }
            ("/ping", _) => ok(&format!(
                "응답 {secs:.2}초 · 앱 상태 {}{extra_time}",
                res.get("appState")
                    .map(Json::py_str)
                    .unwrap_or_else(|| "None".into())
            )),
            _ => ok(&format!("{secs:.1}초{extra_time}")),
        }
        return Ok(());
    }
    let message = res.get("message").filter(|m| m.truthy()).map(Json::py_str);
    println!(
        "❌ {}  ({secs:.1}초{extra_time})",
        mask(message.as_deref().unwrap_or("실패"))
    );
    if let Some(dump) = dump {
        let out = ws.results_dir.join("do-fail-dump.txt");
        let _ = std::fs::create_dir(&ws.results_dir);
        base::write_file(&out, mask(&dump))?;
        for line in
            crate::results::suggestion_lines(message.as_deref().unwrap_or_default(), Some(&dump))
        {
            println!("{}", mask(&line));
        }
        println!("   실패 시점 화면 구조: {}", out.display());
    }
    let _ = std::io::stdout().flush();
    Err(Fail::exit(1))
}

fn head_chars(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

/// `qakit do '<단계>'`의 단계 글을 상주 실행기에 보낼 값으로 (`use:`는 펼쳐요).
fn step_body(ws: &Workspace, text: &str) -> Result<Json> {
    let step = scenario::parse_yaml(text).map_err(|e| {
        Fail::new(format!("단계를 읽지 못했습니다: {}", e.0))
            .hint("시나리오 단계 문법 그대로: 'tap: X', 'wait: { for: X, timeout: 10 }'")
    })?;
    let step = match step {
        Json::List(items) if items.len() == 1 => items.into_iter().next().unwrap(),
        v => v,
    };
    if !step.is_dict() {
        return Err(Fail::new(format!(
            "단계는 '이름: 값' 형식이어야 합니다: {text}"
        )));
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    let steps = scenario::expand(
        &Json::List(vec![step]),
        &ws.root,
        &[Json::str("qakit do")],
        &cwd,
    )
    .map_err(|e| Fail::new(e.0))?;
    let steps = steps.as_list().cloned().unwrap_or_default();
    Ok(if steps.len() == 1 {
        steps.into_iter().next().unwrap()
    } else {
        Json::from_pairs([
            ("group", Json::str("qakit do")),
            ("steps", Json::List(steps)),
        ])
    })
}
