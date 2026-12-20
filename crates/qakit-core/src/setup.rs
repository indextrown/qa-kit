//! init · doctor · build-app · dump-ui · test (`lib/qakit/30_setup.py`).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;

use crate::android;
use crate::base::{
    self, info, kit_dir, ok, sh, sh_ok, warn, Fail, Result, RunError, RunOptions, Workspace,
};
use crate::build;
use crate::device;
use crate::py::{self, Json};
use crate::results;

fn cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_default()
}

fn io(e: std::io::Error) -> Fail {
    Fail::new(e.to_string())
}

fn none_text(p: &Option<PathBuf>) -> String {
    p.as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "None".into())
}

// ─────────────────────────────── 명령: init ───────────────────────────────

/// `qakit init`의 인자.
#[derive(Default, Clone)]
pub struct InitArgs {
    pub project: String,
    pub name: Option<String>,
    pub dir: Option<String>,
    pub scheme: Option<String>,
    pub simulator: Option<String>,
    pub force: bool,
    pub in_project: bool,
    pub git_exclude: bool,
    pub worktree: bool,
    pub worktree_dir: Option<String>,
    pub branch: Option<String>,
    pub base: Option<String>,
}

/// `qakit init <프로젝트>`.
pub fn cmd_init(args: &InitArgs) -> Result<()> {
    let mut args = args.clone();
    let here = cwd();
    let target = results::real(&here.join(base::expand_user(&args.project)));
    let Some(mut project) = base::find_project(&target) else {
        return Err(Fail::new(format!(
            "{}에서 .xcworkspace / .xcodeproj를 찾지 못했습니다.",
            target.display()
        )));
    };
    let name = args
        .name
        .clone()
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            base::slug(
                &project
                    .parent()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            )
        });
    if args.worktree {
        project = make_qa_worktree(&project, &args)?;
        args.in_project = true;
        args.git_exclude = true;
    }
    let parent = project.parent().unwrap_or(Path::new("/")).to_path_buf();
    let root = if args.in_project {
        parent.join("QA")
    } else if let Some(dir) = args.dir.as_deref().filter(|d| !d.is_empty()) {
        results::real(&here.join(base::expand_user(dir)))
    } else {
        parent
            .parent()
            .unwrap_or(Path::new("/"))
            .join("qa-workspaces")
            .join(&name)
    };
    if root.join("qakit.yml").exists() && !args.force {
        return Err(
            Fail::new(format!("이미 작업공간이 있습니다: {}", root.display()))
                .hint("덮어쓰려면 --force"),
        );
    }
    info(&format!("프로젝트 분석 중: {}", project.display()));
    let flag = base::project_flag(&project);
    let r = sh_ok(&["xcodebuild", "-list", "-json", &flag[0], &flag[1]])?;
    let listing = Json::loads(&r.stdout)
        .ok_or_else(|| Fail::new("xcodebuild -list 결과를 읽지 못했습니다"))?;
    let container = listing
        .get("project")
        .filter(|v| v.truthy())
        .or_else(|| listing.get("workspace").filter(|v| v.truthy()));
    let schemes: Vec<String> = container
        .and_then(|c| c.get("schemes"))
        .and_then(Json::as_list)
        .map(|l| l.iter().map(Json::py_str).collect())
        .unwrap_or_default();
    if schemes.is_empty() {
        return Err(
            Fail::new("공유된 scheme이 없습니다.").hint("Xcode에서 scheme을 Shared로 설정하세요.")
        );
    }
    let mut scheme = args.scheme.clone().filter(|s| !s.is_empty());
    let mut configuration: Option<String> = None;
    let mut bundle_id: Option<String> = None;
    if let Some(s) = &scheme {
        let conf = scheme_configuration(&project, s).unwrap_or_else(|| "Debug".into());
        bundle_id = app_bundle_id(&project, s, &conf);
        configuration = Some(conf);
    } else {
        for candidate in rank_schemes(&schemes, &project) {
            let conf = scheme_configuration(&project, &candidate).unwrap_or_else(|| "Debug".into());
            if let Some(bid) = app_bundle_id(&project, &candidate, &conf) {
                scheme = Some(candidate);
                configuration = Some(conf);
                bundle_id = Some(bid);
                break;
            }
        }
        if scheme.is_none() {
            scheme = Some(schemes[0].clone());
            configuration = Some("Debug".into());
            warn("앱을 빌드하는 scheme을 찾지 못했습니다. qakit.yml의 scheme/bundleId를 직접 입력하세요.");
        }
    }
    let scheme = scheme.unwrap_or_default();
    let configuration = configuration.unwrap_or_default();
    info(&format!(
        "  scheme: {scheme} (후보: {})",
        schemes.join(", ")
    ));
    info(&format!("  configuration: {configuration}"));
    info(&format!(
        "  bundleId: {}",
        bundle_id
            .clone()
            .unwrap_or_else(|| "(찾지 못함 — qakit.yml에 직접 입력)".into())
    ));

    base::mkdirs(&root)?;
    let home = base::home_dir().display().to_string();
    let project_value = if args.in_project {
        base::relpath(&project, &root).display().to_string()
    } else {
        project.display().to_string().replace(&home, "~")
    };
    let simulator = match args.simulator.clone().filter(|s| !s.is_empty()) {
        Some(s) => s,
        None => default_simulator()?,
    };
    let values: Vec<(&str, String)> = vec![
        ("NAME", name.clone()),
        ("PROJECT", project_value),
        ("SCHEME", scheme),
        ("CONFIGURATION", configuration),
        (
            "BUNDLE_ID",
            bundle_id.unwrap_or_else(|| "TODO.bundle.id".into()),
        ),
        ("SIMULATOR", simulator),
        ("KIT_DIR", kit_dir().display().to_string()),
        (
            "WORKTREE_BASE",
            args.base
                .clone()
                .filter(|b| !b.is_empty())
                .unwrap_or_else(|| "develop".into()),
        ),
    ];
    copy_template(&base::template_dir(), &root, &values, args.force)?;
    let _ = std::fs::create_dir(root.join("results"));
    if args.in_project && args.git_exclude {
        add_git_exclude(&parent, &root);
    }
    let ws = Workspace::load(&root, None)?;
    build::update_readme(&ws, true);
    ok(&format!("작업공간 생성: {}", root.display()));
    info("다음 할 일:");
    info(&format!(
        "  1. {}/qakit.yml 확인 (permissions, language)",
        root.display()
    ));
    info("  2. secrets.example.txt를 참고해 secrets.txt 작성 (로그인이 필요한 앱이면)");
    info(&format!(
        "  3. cd {} && qakit doctor && qakit build-app && qakit dump-ui",
        root.display()
    ));
    Ok(())
}

/// 앱 레포에 QA 전용 워크트리를 만들어요 (`make_qa_worktree`). 이미 있으면 그대로 써요.
pub fn make_qa_worktree(project: &Path, args: &InitArgs) -> Result<PathBuf> {
    let repo = project.parent().unwrap_or(Path::new("/"));
    if results::git(repo, &["rev-parse", "--git-dir"]).is_none() {
        return Err(
            Fail::new(format!("{}는 git 레포가 아닙니다.", repo.display()))
                .hint("--worktree 없이 --in-project 또는 기본 작업공간을 쓰세요"),
        );
    }
    let top =
        PathBuf::from(results::git(repo, &["rev-parse", "--show-toplevel"]).unwrap_or_default());
    let wt = match args.worktree_dir.as_deref().filter(|d| !d.is_empty()) {
        Some(d) => results::real(&cwd().join(base::expand_user(d))),
        None => top.parent().unwrap_or(Path::new("/")).join(format!(
            "{}-qa",
            top.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        )),
    };
    let branch = args
        .branch
        .clone()
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| "qa/workspace".into());
    let listing = results::git(repo, &["worktree", "list", "--porcelain"]).unwrap_or_default();
    if listing.contains(&format!("worktree {}", wt.display())) {
        ok(&format!("기존 QA 워크트리 사용: {}", wt.display()));
    } else {
        if wt.exists() {
            return Err(Fail::new(format!(
                "{}가 이미 있지만 이 레포의 워크트리가 아닙니다.",
                wt.display()
            ))
            .hint("--worktree-dir로 다른 위치를 지정하세요"));
        }
        let exists = results::git(repo, &["rev-parse", "--verify", "--quiet", &branch]).is_some();
        let repo_text = repo.display().to_string();
        let wt_text = wt.display().to_string();
        let cmd: Vec<String> = if exists {
            [
                "git", "-C", &repo_text, "worktree", "add", &wt_text, &branch,
            ]
            .iter()
            .map(|s| s.to_string())
            .collect()
        } else {
            let base = match args.base.clone().filter(|b| !b.is_empty()) {
                Some(b) => b,
                None => {
                    if results::git(repo, &["rev-parse", "--verify", "--quiet", "develop"])
                        .is_some_and(|s| !s.is_empty())
                    {
                        "develop".into()
                    } else {
                        "HEAD".into()
                    }
                }
            };
            [
                "git", "-C", &repo_text, "worktree", "add", "-b", &branch, &wt_text, &base,
            ]
            .iter()
            .map(|s| s.to_string())
            .collect()
        };
        let r = sh(&cmd)?;
        if r.code != 0 {
            return Err(Fail::new("워크트리 생성 실패").hint(build::tail(&r.stdout, 500)));
        }
        ok(&format!(
            "QA 워크트리 생성: {} (브랜치 {branch}{})",
            wt.display(),
            if exists {
                String::new()
            } else {
                format!(
                    ", {}에서",
                    args.base
                        .clone()
                        .filter(|b| !b.is_empty())
                        .unwrap_or_else(|| "develop".into())
                )
            }
        ));
    }
    copy_local_files(&top, &wt);
    Ok(wt.join(project.strip_prefix(&top).unwrap_or(project)))
}

fn local_skip_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        py::re_static(
            r"(^|/)(xcuserdata|\.build|build|DerivedData|Derived|\.claude|\.codex|\.githooks|\.tuist|\.obsidian|QA|Pods|node_modules|\.swiftpm|SourcePackages|[^/]+\.xcodeproj|[^/]+\.xcworkspace)(/|$)|\.DS_Store$",
            "",
        )
    })
}

/// git에 없는 로컬 설정 파일을 원래 폴더에서 워크트리로 복사해요 (`copy_local_files`). 내용은 출력하지 않아요.
pub fn copy_local_files(src_repo: &Path, wt: &Path) {
    let max_bytes = 1_000_000;
    let out = results::git(
        src_repo,
        &["ls-files", "--others", "--ignored", "--exclude-standard"],
    )
    .unwrap_or_default();
    let mut copied = Vec::new();
    for rel in py::splitlines(&out) {
        if local_skip_re().is_match(rel) {
            continue;
        }
        let (src, dst) = (src_repo.join(rel), wt.join(rel));
        let Ok(meta) = std::fs::metadata(&src) else {
            continue;
        };
        if !meta.is_file() || meta.len() > max_bytes || dst.exists() {
            continue;
        }
        if let Some(parent) = dst.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if base::copy2(&src, &dst).is_ok() {
            copied.push(rel.to_string());
        }
    }
    if !copied.is_empty() {
        ok(&format!(
            "git에 없는 로컬 설정 파일 {}개를 원래 폴더에서 복사: {}",
            copied.len(),
            copied
                .iter()
                .take(10)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
}

/// 레포의 .gitignore를 건드리지 않고 이 PC에서만 무시해요 (`add_git_exclude`, `.git/info/exclude`).
pub fn add_git_exclude(repo_dir: &Path, path: &Path) {
    let Some(git_dir) =
        results::git(repo_dir, &["rev-parse", "--git-common-dir"]).filter(|g| !g.is_empty())
    else {
        return;
    };
    let exclude = results::real(&repo_dir.join(git_dir))
        .join("info")
        .join("exclude");
    let rel = format!(
        "/{}/",
        base::relpath(path, repo_dir)
            .display()
            .to_string()
            .trim_end_matches('/')
    );
    if let Some(parent) = exclude.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let current = std::fs::read_to_string(&exclude).unwrap_or_default();
    if !py::splitlines(&current).contains(&rel.as_str()) {
        let sep = if current.ends_with('\n') || current.is_empty() {
            ""
        } else {
            "\n"
        };
        let _ = std::fs::write(&exclude, format!("{current}{sep}{rel}\n"));
        ok(&format!(
            "{rel}를 이 PC의 git 무시 목록(.git/info/exclude)에 추가"
        ));
    }
}

fn shared_schemes(project: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let Some(dir) = project.parent() else {
        return out;
    };
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if !entry.file_name().to_string_lossy().ends_with(".xcodeproj") {
            continue;
        }
        let schemes = entry.path().join("xcshareddata").join("xcschemes");
        for s in std::fs::read_dir(&schemes).into_iter().flatten().flatten() {
            let p = s.path();
            if p.extension().is_some_and(|e| e == "xcscheme") {
                out.push(p.file_stem().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    out
}

/// 앱 scheme일 가능성 순 (`rank_schemes`): 개발용 키워드 > 프로젝트 이름과 같음 > 공유된 scheme > 나머지.
pub fn rank_schemes(schemes: &[String], project: &Path) -> Vec<String> {
    let shared = shared_schemes(project);
    let name = project
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let score = |s: &str| {
        let low = s.to_lowercase();
        if ["develop", "dev", "debug", "staging"]
            .iter()
            .any(|k| low.contains(k))
        {
            0
        } else if low == name {
            1
        } else if shared.iter().any(|x| x == s) {
            2
        } else {
            3
        }
    };
    let mut ranked: Vec<(i32, usize, String)> = schemes
        .iter()
        .map(|s| {
            (
                score(s),
                schemes.iter().position(|x| x == s).unwrap(),
                s.clone(),
            )
        })
        .collect();
    ranked.sort_by_key(|(sc, idx, _)| (*sc, *idx));
    ranked.into_iter().map(|(_, _, s)| s).collect()
}

/// scheme 파일의 `LaunchAction buildConfiguration` (`scheme_configuration`).
pub fn scheme_configuration(project: &Path, scheme: &str) -> Option<String> {
    let mut candidates = Vec::new();
    if project.extension().is_some_and(|e| e == "xcodeproj") {
        candidates.push(
            project
                .join("xcshareddata")
                .join("xcschemes")
                .join(format!("{scheme}.xcscheme")),
        );
    }
    if let Some(dir) = project.parent() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().ends_with(".xcodeproj") {
                let c = entry
                    .path()
                    .join("xcshareddata")
                    .join("xcschemes")
                    .join(format!("{scheme}.xcscheme"));
                if c.exists() {
                    candidates.push(c);
                }
            }
        }
    }
    for c in candidates {
        let Ok(text) = std::fs::read_to_string(&c) else {
            continue;
        };
        let Ok(doc) = roxmltree::Document::parse(&text) else {
            continue;
        };
        let node = doc
            .root_element()
            .children()
            .find(|n| n.has_tag_name("LaunchAction"));
        if let Some(conf) = node
            .and_then(|n| n.attribute("buildConfiguration"))
            .filter(|c| !c.is_empty())
        {
            return Some(conf.to_string());
        }
    }
    None
}

/// 빌드 설정에서 앱(.app) 타깃의 bundle ID (`app_bundle_id`).
pub fn app_bundle_id(project: &Path, scheme: &str, configuration: &str) -> Option<String> {
    let flag = base::project_flag(project);
    let r = sh(&[
        "xcodebuild",
        "-showBuildSettings",
        "-json",
        &flag[0],
        &flag[1],
        "-scheme",
        scheme,
        "-configuration",
        configuration,
        "-sdk",
        "iphonesimulator",
    ])
    .ok()?;
    // 경고 문구가 섞여 나오므로 줄 맨 앞의 '['부터 JSON으로 읽어요.
    let start = py::re_static(r"^\[", "m").find(&r.stdout)?.start();
    let mut stream =
        serde_json::Deserializer::from_str(&r.stdout[start..]).into_iter::<serde_json::Value>();
    let targets = stream.next()?.ok()?;
    for t in targets.as_array()? {
        let s = t.get("buildSettings")?;
        if s.get("WRAPPER_EXTENSION").and_then(|v| v.as_str()) == Some("app") {
            if let Some(bid) = s
                .get("PRODUCT_BUNDLE_IDENTIFIER")
                .and_then(|v| v.as_str())
                .filter(|v| !v.is_empty())
            {
                return Some(bid.to_string());
            }
        }
    }
    None
}

/// 기본 시뮬레이터 이름 (`default_simulator`).
pub fn default_simulator() -> Result<String> {
    let r = sh_ok(&["xcrun", "simctl", "list", "devices", "available", "-j"])?;
    let data: serde_json::Value = serde_json::from_str(&r.stdout)
        .map_err(|e| Fail::new(format!("simctl 결과를 읽지 못했습니다: {e}")))?;
    let mut runtimes: Vec<(&String, &serde_json::Value)> = data
        .get("devices")
        .and_then(|d| d.as_object())
        .map(|m| m.iter().collect())
        .unwrap_or_default();
    runtimes.sort_by(|a, b| a.0.cmp(b.0));
    let names: Vec<String> = runtimes
        .iter()
        .filter(|(rt, _)| rt.contains("iOS"))
        .flat_map(|(_, ds)| ds.as_array().cloned().unwrap_or_default())
        .filter_map(|d| d.get("name").and_then(|n| n.as_str()).map(String::from))
        .collect();
    for preferred in ["iPhone 17", "iPhone 16", "iPhone 15"] {
        if names.iter().any(|n| n == preferred) {
            return Ok(preferred.into());
        }
    }
    Ok(names
        .iter()
        .rfind(|n| n.starts_with("iPhone"))
        .cloned()
        .unwrap_or_else(|| "iPhone 17".into()))
}

/// 템플릿 폴더를 작업공간으로 복사하며 `{{KEY}}`를 바꿔요 (`copy_template`).
pub fn copy_template(src: &Path, dst: &Path, values: &[(&str, String)], force: bool) -> Result<()> {
    for path in base::rglob(src) {
        let rel = path.strip_prefix(src).unwrap_or(&path);
        let rel = PathBuf::from(
            rel.display()
                .to_string()
                .replace("_gitignore", ".gitignore"),
        );
        let target = dst.join(&rel);
        if path.is_dir() {
            base::mkdirs(&target)?;
            continue;
        }
        if target.exists() && !force {
            continue;
        }
        // 사용자가 작성한 테스트는 --force여도 덮어쓰지 않아요.
        if target.exists() && rel.components().any(|c| c.as_os_str() == "Flows") {
            continue;
        }
        let mut text = py::read_text(&path).map_err(io)?;
        for (k, v) in values {
            text = text.replace(&format!("{{{{{k}}}}}"), v);
        }
        if let Some(parent) = target.parent() {
            base::mkdirs(parent)?;
        }
        base::write_file(&target, text)?;
    }
    Ok(())
}

// ─────────────────────────────── 명령: doctor ───────────────────────────────

pub const DOCTOR_TIMEOUT: i64 = 20;

/// 도구 점검 한 줄 (`system_checks`의 항목).
#[derive(Clone, Debug)]
pub struct CheckRow {
    pub key: String,
    pub name: String,
    pub need: String,
    pub ok: bool,
    pub unknown: bool,
    pub detail: String,
    pub hint: String,
}

impl CheckRow {
    pub fn to_json(&self) -> Json {
        Json::from_pairs([
            ("key", Json::str(&self.key)),
            ("name", Json::str(&self.name)),
            ("need", Json::str(&self.need)),
            ("ok", Json::Bool(self.ok)),
            ("unknown", Json::Bool(self.unknown)),
            ("detail", Json::str(&self.detail)),
            ("hint", Json::str(&self.hint)),
        ])
    }
}

fn spawn_lenient(
    cmd: &[&str],
    timeout: Duration,
) -> std::result::Result<base::RunOutput, RunError> {
    match base::run(
        cmd,
        RunOptions {
            timeout: Some(timeout),
            ..RunOptions::unchecked()
        },
    ) {
        Err(RunError::Spawn(_)) => Ok(base::RunOutput {
            code: 127,
            stdout: String::new(),
        }),
        other => other,
    }
}

/// 작업공간 없이 이 맥에 qakit이 쓰는 도구가 있는지 (`system_checks`). 파이썬 줄은 없어요(D-15).
/// 바깥 명령은 동시에 돌리고 각각 `timeout`초까지만 기다려요. 넘기면 그 항목은 확인 못 함(unknown)이에요.
pub fn system_checks(timeout: i64) -> Result<Vec<CheckRow>> {
    let wait = Duration::from_secs(timeout.max(0) as u64);
    let mut rows: Vec<CheckRow> = Vec::new();
    let add = |rows: &mut Vec<CheckRow>,
               key: &str,
               name: &str,
               need: &str,
               good: bool,
               detail: String,
               hint: &str| {
        rows.push(CheckRow {
            key: key.into(),
            name: name.into(),
            need: need.into(),
            ok: good,
            unknown: false,
            detail,
            hint: if good { String::new() } else { hint.into() },
        })
    };
    let unknown = |rows: &mut Vec<CheckRow>, key: &str, name: &str, need: &str, cmd: &str| {
        rows.push(CheckRow {
            key: key.into(),
            name: name.into(),
            need: need.into(),
            ok: false,
            unknown: true,
            detail: format!("확인 못 함 — {timeout}초 안에 답이 없음 ({cmd})"),
            hint: format!("qakit doctor --system --timeout {}", timeout * 3),
        })
    };
    let (dev_r, dev_slow) = base::limited(|| spawn_lenient(&["xcode-select", "-p"], wait))?;
    let dev = if dev_slow {
        String::new()
    } else {
        py::strip(&dev_r.as_ref().map(|r| r.stdout.clone()).unwrap_or_default()).to_string()
    };
    let has_xcode = !dev_slow
        && dev_r.as_ref().is_some_and(|r| r.code == 0)
        && !dev.contains("CommandLineTools");
    let (xc, sims, java) = std::thread::scope(|scope| {
        let xc = scope.spawn(|| base::limited(|| spawn_lenient(&["xcodebuild", "-version"], wait)));
        let sims = has_xcode.then(|| {
            scope.spawn(|| {
                base::limited(|| {
                    spawn_lenient(
                        &["xcrun", "simctl", "list", "devices", "available", "-j"],
                        wait,
                    )
                })
            })
        });
        let java = scope.spawn(|| {
            base::limited(|| match android::android_java_home(Some(wait)) {
                Err(RunError::Spawn(_)) => Ok(None),
                other => other,
            })
        });
        (
            xc.join().unwrap(),
            sims.map(|h| h.join().unwrap()),
            java.join().unwrap(),
        )
    });
    let (xc, xc_slow) = xc?;
    let (sims_r, sims_slow) = match sims {
        Some(r) => r?,
        None => (None, false),
    };
    let (jh, java_slow) = java?;
    if xc_slow || dev_slow {
        unknown(
            &mut rows,
            "xcode",
            "Xcode",
            "필수",
            if dev_slow {
                "xcode-select -p"
            } else {
                "xcodebuild -version"
            },
        );
    } else {
        let xc = xc.unwrap();
        let full = xc.code == 0 && has_xcode;
        let detail = if full {
            py::splitlines(&xc.stdout)
                .first()
                .copied()
                .unwrap_or_default()
                .to_string()
        } else if dev.is_empty() {
            "없음".into()
        } else {
            dev.clone()
        };
        add(
            &mut rows,
            "xcode",
            "Xcode",
            "필수",
            full,
            detail,
            "App Store에서 Xcode 설치 → sudo xcode-select -s /Applications/Xcode.app",
        );
    }
    if sims_slow {
        unknown(
            &mut rows,
            "simulator",
            "iOS 시뮬레이터",
            "필수",
            "xcrun simctl list",
        );
    } else {
        let mut count = 0usize;
        if let Some(r) = sims_r.filter(|r| r.code == 0) {
            let text = if r.stdout.is_empty() {
                "{}".to_string()
            } else {
                r.stdout.clone()
            };
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                if let Some(devs) = v.get("devices").and_then(|d| d.as_object()) {
                    count = devs
                        .iter()
                        .filter(|(rt, _)| rt.contains("iOS"))
                        .map(|(_, d)| d.as_array().map(Vec::len).unwrap_or(0))
                        .sum();
                }
            }
        }
        add(
            &mut rows,
            "simulator",
            "iOS 시뮬레이터",
            "필수",
            count > 0,
            if count > 0 {
                format!("{count}개")
            } else {
                "없음".into()
            },
            "Xcode → Settings → Components에서 iOS 플랫폼 받기",
        );
    }
    let which = |n: &str| base::which(n).map(|p| p.display().to_string());
    let xg = which("xcodegen");
    add(
        &mut rows,
        "xcodegen",
        "xcodegen",
        "필수",
        xg.is_some(),
        xg.clone().unwrap_or_else(|| "없음".into()),
        "brew install xcodegen",
    );
    let git = which("git");
    add(
        &mut rows,
        "git",
        "git",
        "필수",
        git.is_some(),
        git.clone().unwrap_or_else(|| "없음".into()),
        "xcode-select --install",
    );
    for (cli, label) in [("claude", "Claude Code"), ("codex", "Codex")] {
        let found = which(cli);
        add(
            &mut rows,
            cli,
            &format!("{label} (AI QA)"),
            "AI",
            found.is_some(),
            found.clone().unwrap_or_else(|| "없음".into()),
            if cli == "claude" {
                "npm install -g @anthropic-ai/claude-code"
            } else {
                "npm install -g @openai/codex"
            },
        );
    }
    if java_slow {
        unknown(
            &mut rows,
            "java",
            "JDK 17 이상",
            "안드로이드",
            "/usr/libexec/java_home",
        );
    } else {
        let jh = jh.flatten();
        add(
            &mut rows,
            "java",
            "JDK 17 이상",
            "안드로이드",
            jh.is_some(),
            jh.map(|p| p.display().to_string())
                .unwrap_or_else(|| "없음".into()),
            "brew install openjdk@17 (또는 qakit android setup)",
        );
    }
    let adb = android::android_tool("adb");
    add(
        &mut rows,
        "adb",
        "Android SDK (adb)",
        "안드로이드",
        adb.is_some(),
        adb.clone().unwrap_or_else(|| "없음".into()),
        "qakit android setup",
    );
    Ok(rows)
}

/// `qakit doctor --system [--json]`.
pub fn cmd_doctor_system(json: bool, timeout: i64) -> Result<()> {
    let rows = system_checks(timeout)?;
    let required: Vec<&CheckRow> = rows.iter().filter(|r| r.need == "필수" && !r.ok).collect();
    let bad = required.iter().filter(|r| !r.unknown).count();
    let unknown = required.len() - bad;
    if json {
        println!(
            "{}",
            Json::from_pairs([
                (
                    "checks",
                    Json::List(rows.iter().map(CheckRow::to_json).collect())
                ),
                ("problems", Json::int(bad as i64)),
                ("unknown", Json::int(unknown as i64)),
            ])
            .dumps(None)
        );
        return Ok(());
    }
    for need in ["필수", "AI", "안드로이드"] {
        println!(
            "{}",
            if need != "필수" {
                format!("\n[{need}]")
            } else {
                "[필수]".into()
            }
        );
        for r in rows.iter().filter(|x| x.need == need) {
            let mark = if r.ok {
                "✅"
            } else if r.unknown {
                "⚠️ "
            } else if need == "필수" {
                "❌"
            } else {
                "➖"
            };
            println!(
                "{mark} {}: {}{}",
                r.name,
                r.detail,
                if r.hint.is_empty() {
                    String::new()
                } else {
                    format!("\n   → {}", r.hint)
                }
            );
        }
    }
    println!();
    if bad > 0 {
        return Err(Fail::new(format!(
            "필수 도구 {bad}개 없음{}",
            if unknown > 0 {
                format!(" · {unknown}개 확인 못 함")
            } else {
                String::new()
            }
        ))
        .hint("위 → 안내대로 설치한 뒤 다시 qakit doctor --system"));
    }
    if unknown > 0 {
        return Err(Fail::new(format!(
            "필수 항목 {unknown}개를 {timeout}초 안에 확인하지 못함 (도구가 응답하지 않음)"
        ))
        .hint(format!(
            "잠시 뒤 다시 qakit doctor --system — 계속 느리면 --timeout {}",
            timeout * 3
        )));
    }
    ok("필수 도구 모두 있음 (AI·안드로이드는 쓸 때만)");
    Ok(())
}

/// doctor 점검 줄을 세는 곳.
pub struct Checker {
    pub problems: usize,
    pub timeout: i64,
}

impl Checker {
    pub fn check(&mut self, cond: bool, good: &str, bad: &str, hint: Option<&str>) {
        if cond {
            ok(good);
        } else {
            self.problems += 1;
            println!(
                "❌ {bad}{}",
                hint.map(|h| format!("\n   → {h}")).unwrap_or_default()
            );
        }
    }

    /// 바깥 도구가 `timeout`초 안에 답하지 않음: 없는 것과 구분해 알려요.
    pub fn slow(&mut self, what: &str, cmd: &str) {
        let t = self.timeout;
        self.check(
            false,
            "",
            &format!("{what} 확인 못 함 — {t}초 안에 답이 없음 ({cmd})"),
            Some(&format!(
                "잠시 뒤 다시 qakit doctor — 계속 느리면 --timeout {}",
                t * 3
            )),
        );
    }
}

fn last_dot(s: &str) -> &str {
    s.rsplit('.').next().unwrap_or(s)
}

/// doctor의 시뮬레이터 줄 → 쓸 시뮬레이터 udid (`doctor_simulator`).
pub fn doctor_simulator(ws: &Workspace, c: &mut Checker) -> Result<Option<String>> {
    let wait = Some(Duration::from_secs(c.timeout.max(0) as u64));
    let result = (|| -> std::result::Result<Option<String>, RunError> {
        if !ws.slim {
            let found = device::simulator_udid(&ws.simulator, wait)?;
            let (udid, state) = found.clone().unzip();
            c.check(
                found.is_some(),
                &format!(
                    "시뮬레이터: {} ({})",
                    ws.simulator,
                    state.unwrap_or_default()
                ),
                &format!("시뮬레이터 '{}' 없음", ws.simulator),
                Some("xcrun simctl list devices available"),
            );
            if base::overrides().slim.is_none() && ws.device.is_none() {
                warn(&format!(
                    "SimSlim이 없어서 기본 시뮬레이터를 씁니다 (슬림 시뮬레이터가 기본)\n   → {}  (끄려면 --no-slim)",
                    device::SIMSLIM_INSTALL
                ));
            }
            return Ok(udid);
        }
        c.check(
            base::which("simslim").is_some(),
            "SimSlim 설치됨 (슬림 시뮬레이터)",
            "SimSlim 없음 (--slim에 필요)",
            Some(device::SIMSLIM_INSTALL),
        );
        let stock = device::simulator_info(&ws.stock_simulator, wait)?;
        c.check(
            stock.is_some(),
            &stock
                .as_ref()
                .map(|s| format!("기본 시뮬레이터: {} ({})", s.name, last_dot(&s.runtime)))
                .unwrap_or_default(),
            &format!("기본 시뮬레이터 '{}' 없음", ws.stock_simulator),
            Some("xcrun simctl list devices available"),
        );
        let slim = device::simulator_info(&ws.simulator, wait)?;
        let Some(slim) = slim else {
            if let Some(stock) = &stock {
                if !ws.slim_explicit
                    && device::ios_runtime_version(&stock.runtime) < device::SLIM_MIN_IOS
                {
                    info("ℹ️  기본 시뮬레이터가 iOS 18.5보다 낮아서 슬림 대신 기본 시뮬레이터를 씁니다");
                    return Ok(Some(stock.udid.clone()));
                }
            }
            info(&format!(
                "ℹ️  슬림 시뮬레이터 '{}'는 아직 없습니다 — 첫 실행 때 만들어요 (1~2분, 끄려면 --no-slim)",
                ws.simulator
            ));
            return Ok(None);
        };
        c.check(
            true,
            &format!(
                "슬림 시뮬레이터: {} ({}, {})",
                ws.simulator,
                slim.state,
                last_dot(&slim.runtime)
            ),
            "",
            None,
        );
        if let Some(stock) = &stock {
            if stock.runtime != slim.runtime {
                warn(&format!(
                    "슬림 시뮬레이터 런타임({})이 기본 시뮬레이터({})와 다릅니다\n   → xcrun simctl delete {} 뒤 다시 실행하면 새 런타임으로 만듭니다",
                    last_dot(&slim.runtime),
                    last_dot(&stock.runtime),
                    slim.udid
                ));
            }
        }
        Ok(Some(slim.udid))
    })();
    match result {
        Ok(v) => Ok(v),
        Err(RunError::Timeout) => {
            c.slow("시뮬레이터", "xcrun simctl list");
            Ok(None)
        }
        Err(e) => Err(e.into()),
    }
}

/// `qakit doctor [--system] [--json] [--timeout N]`.
pub fn cmd_doctor(workspace: Option<&str>, system: bool, json: bool, timeout: i64) -> Result<()> {
    if system || json {
        return cmd_doctor_system(json, timeout);
    }
    let ws = base::find_workspace(workspace)?;
    let mut c = Checker {
        problems: 0,
        timeout,
    };
    info(&format!("작업공간: {}", ws.root.display()));
    if ws.platform == "android" {
        return android::android_doctor_ws(&ws, &mut c);
    }
    let wait = Some(Duration::from_secs(timeout.max(0) as u64));
    match base::run(
        &["xcodebuild", "-version"],
        RunOptions {
            timeout: wait,
            ..RunOptions::unchecked()
        },
    ) {
        Ok(xc) => {
            let first = if xc.stdout.is_empty() {
                String::new()
            } else {
                py::splitlines(&xc.stdout)
                    .first()
                    .copied()
                    .unwrap_or_default()
                    .to_string()
            };
            c.check(
                xc.code == 0,
                &first,
                "Xcode 없음",
                Some("Xcode 설치 후 sudo xcode-select -s /Applications/Xcode.app"),
            );
        }
        Err(RunError::Timeout) => c.slow("Xcode", "xcodebuild -version"),
        Err(e) => return Err(e.into()),
    }
    c.check(
        base::which("xcodegen").is_some(),
        "xcodegen 설치됨",
        "xcodegen 없음",
        Some("brew install xcodegen"),
    );
    c.check(
        ws.project.as_ref().is_some_and(|p| p.exists()),
        &format!("앱 프로젝트: {}", none_text(&ws.project)),
        &format!("앱 프로젝트 없음: {}", none_text(&ws.project)),
        Some("qakit.yml의 app.project 확인"),
    );
    c.check(
        ws.scheme.truthy(),
        &format!("scheme: {}", ws.scheme.py_str()),
        "app.scheme 비어 있음",
        None,
    );
    let bid = ws.bundle_id_str();
    c.check(
        ws.bundle_id.truthy() && !bid.contains("TODO"),
        &format!("bundleId: {bid}"),
        "app.bundleId 비어 있음",
        None,
    );
    let udid = doctor_simulator(&ws, &mut c)?;
    if let Some(udid) = udid.filter(|u| !u.is_empty()) {
        match device::app_installed(&udid, &bid, wait) {
            Ok(installed) => c.check(
                installed,
                "대상 앱 설치됨",
                "대상 앱이 시뮬레이터에 없음",
                Some("qakit build-app"),
            ),
            Err(RunError::Timeout) => c.slow("대상 앱 설치", "xcrun simctl get_app_container"),
            Err(e) => return Err(e.into()),
        }
    }
    if build::value_is(&ws.autoid, "inject") {
        c.check(
            ws.autoid_dylib().exists(),
            "AutoID dylib 빌드됨",
            "AutoID dylib 없음",
            Some("qakit build-app (자동으로 빌드됨)"),
        );
    } else {
        info("ℹ️  autoid: embedded — 앱에 AutoID.swift가 들어가 있어야 합니다.");
    }
    if let Some(app_dir) = ws.app_dir() {
        if build::swiftui_enabled(&ws) {
            if build::is_qa_worktree(&app_dir) {
                ok("SwiftUI ID 삽입: QA 워크트리 확인됨");
            } else if ws.swiftui == "insert" {
                c.check(
                    false,
                    "",
                    "swiftui: insert 인데 앱 폴더가 QA 워크트리가 아님 (삽입은 워크트리에서만)",
                    Some("qakit init <앱> --worktree 또는 qakit.yml에 swiftui: off"),
                );
            } else {
                warn("SwiftUI 소스가 있지만 앱 폴더가 QA 워크트리가 아니라 SwiftUI ID를 붙이지 않습니다 (qakit init --worktree)");
            }
            c.check(
                !ws.swiftui_manifest().exists(),
                "SwiftUI ID 삽입 복원 상태 정상",
                "이전 SwiftUI ID 삽입이 복원되지 않음 (워크트리 소스가 바뀐 채)",
                Some("qakit swiftui-ids --restore"),
            );
            if !build::swiftui_ids_bin().exists() {
                info("ℹ️  swiftui-ids 도구는 첫 qakit build-app 때 빌드됩니다 (몇 분)");
            }
        }
    }
    let st = if ws.app_dir().is_some() {
        results::worktree_status(&ws, None, true)
    } else {
        None
    };
    if let Some(st) = st {
        if let Some(r) = &st.reference {
            let branch = st.branch.clone().unwrap_or_else(|| "None".into());
            if st.behind > 0 {
                warn(&format!(
                    "QA 워크트리({branch})가 {r}보다 {}커밋 뒤처짐 → qakit worktree-update{}",
                    st.behind,
                    if ws.worktree_update == "auto" {
                        " (test/run 전에 자동으로 가져옴)"
                    } else {
                        ""
                    }
                ));
            } else {
                ok(&format!("QA 워크트리({branch})가 {r} 기준 최신"));
            }
        }
    }
    let secrets_path = ws.secrets_path.clone();
    if secrets_path.as_ref().is_some_and(|p| p.exists()) {
        let mut keys: Vec<String> = ws.secrets().into_iter().map(|(k, _)| k).collect();
        keys.sort();
        keys.dedup();
        let example = ws.root.join("secrets.example.txt");
        let mut needed = if example.exists() {
            parse_keys(&example)
        } else {
            Vec::new()
        };
        needed.sort();
        let missing: Vec<&String> = needed.iter().filter(|k| !keys.contains(k)).collect();
        c.check(
            missing.is_empty(),
            &format!(
                "secrets: {}",
                if keys.is_empty() {
                    "(비어 있음)".to_string()
                } else {
                    keys.join(", ")
                }
            ),
            &format!(
                "secrets에 키 누락: {}",
                missing
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Some(&format!("{}에 추가", none_text(&secrets_path))),
        );
    } else {
        warn(&format!(
            "secrets 파일 없음: {} (로그인이 필요 없으면 무시)",
            none_text(&secrets_path)
        ));
    }
    c.check(
        ws.runner_dir.join("project.yml").exists(),
        "Runner 준비됨",
        "Runner/project.yml 없음",
        Some("qakit init --force"),
    );
    println!();
    if c.problems > 0 {
        return Err(Fail::new(format!("문제 {}개", c.problems))
            .hint("위 → 안내대로 고친 뒤 다시 qakit doctor"));
    }
    ok("모두 정상");
    Ok(())
}

/// `KEY=값` 줄의 키 목록 (`_parse_keys`).
pub fn parse_keys(path: &Path) -> Vec<String> {
    let text = py::read_text(path).unwrap_or_default();
    let mut keys = Vec::new();
    for raw in py::splitlines(&text) {
        let line = py::strip(raw);
        if !line.is_empty() && !line.starts_with('#') && line.contains('=') {
            keys.push(py::strip(line.split_once('=').unwrap().0).to_string());
        }
    }
    keys
}

// ─────────────────────────────── 명령: build-app ───────────────────────────────

/// `qakit build-app`.
pub fn cmd_build_app(workspace: Option<&str>) -> Result<()> {
    let mut ws = base::find_workspace(workspace)?;
    let _lock = device::sim_lock(&mut ws, "qakit build-app")?;
    cmd_build_app_ws(&mut ws)
}

/// 시뮬레이터용으로 빌드할 아키텍처 = 이 맥 (`sim_arch`).
pub fn sim_arch() -> &'static str {
    match base::capture(
        &["sysctl", "-n", "hw.optional.arm64"],
        None,
        None,
        None,
        None,
        false,
    ) {
        Ok(r) if py::strip(&r.stdout) == "1" => "arm64",
        _ => "x86_64",
    }
}

/// 링크가 아키텍처 불일치로 실패했으면 원인 · 우회법 한 줄 (`arch_hint`).
pub fn arch_hint(log: &str) -> Option<String> {
    let re = py::re_static(
        r"found architecture '([\w-]+)', required architecture '([\w-]+)'",
        "",
    );
    let m = re.captures(log)?;
    Some(format!(
        "원인: 바이너리 의존성(xcframework·라이브러리)에 {} 조각이 없음 ({}만 있음). qakit.yml app.buildArgs로 아키텍처를 지정하세요 — 예) buildArgs: [\"ARCHS={}\", \"EXCLUDED_ARCHS={}\"]",
        &m[2], &m[1], &m[1], &m[2]
    ))
}

fn status_lines(text: &Option<String>) -> Vec<String> {
    py::splitlines(text.as_deref().unwrap_or_default())
        .into_iter()
        .map(String::from)
        .collect()
}

/// 빌드 중 앱 레포 파일이 바뀐 줄 (`sorted(set(after) - set(before))`).
pub fn changed_files(before: &Option<String>, after: &Option<String>) -> Vec<String> {
    let b = status_lines(before);
    let mut out: Vec<String> = status_lines(after)
        .into_iter()
        .filter(|l| !b.contains(l))
        .collect();
    out.sort();
    out.dedup();
    out.into_iter()
        .map(|c| c.chars().skip(3).collect())
        .collect()
}

/// 앱을 빌드하고 시뮬레이터(또는 실기기)에 설치해요 (`cmd_build_app_ws`).
pub fn cmd_build_app_ws(ws: &mut Workspace) -> Result<()> {
    if ws.platform == "android" {
        return android::android_build_app(ws);
    }
    let _ = std::fs::create_dir(&ws.results_dir);
    build::ensure_autoid(ws)?;
    let udid = match &ws.device {
        Some(d) => d.udid.clone(),
        None => device::ensure_booted(ws)?,
    };
    info(&format!(
        "앱 빌드 중: {} ({}, {}){} — 처음엔 몇 분 걸립니다",
        ws.scheme.py_str(),
        ws.configuration.py_str(),
        ws.build.as_str(),
        if ws.device.is_some() {
            " · 실기기용"
        } else {
            ""
        }
    ));
    let log_path = ws.results_dir.join("build-app.log");
    let project = ws.project.clone().unwrap_or_default();
    let flag = base::project_flag(&project);
    let mut cmd: Vec<String> = vec![
        "xcodebuild".into(),
        "build".into(),
        flag[0].clone(),
        flag[1].clone(),
        "-scheme".into(),
        ws.scheme.py_str(),
        "-configuration".into(),
        ws.configuration.py_str(),
        "-destination".into(),
        if ws.device.is_some() {
            "generic/platform=iOS".into()
        } else {
            "generic/platform=iOS Simulator".into()
        },
        "-derivedDataPath".into(),
        ws.app_build_dir().display().to_string(),
    ];
    if ws.device.is_some() {
        cmd.push("-allowProvisioningUpdates".into());
        cmd.push(format!("DEVELOPMENT_TEAM={}", device::device_team(ws)?));
    } else {
        cmd.push(format!("ARCHS={}", sim_arch()));
        cmd.push("ONLY_ACTIVE_ARCH=YES".into());
    }
    cmd.extend(ws.build_args.iter().cloned());
    let mut state = results::app_state(ws);
    let app_dir = ws.app_dir().unwrap_or_default();
    let mut status_args = vec!["status".to_string(), "--porcelain".into(), "--".into()];
    status_args.extend(results::app_pathspec(ws));
    let before = results::git(&app_dir, &status_args);
    let manifest = build::swiftui_insert(ws)?;
    let r = (|| -> Result<base::RunOutput> {
        let mut pinned = cmd.clone();
        pinned.push("-onlyUsePackageVersionsFromResolvedFile".into());
        let mut r = sh(&pinned)?;
        if r.code != 0
            && r.stdout.to_lowercase().contains("resolved")
            && r.stdout.contains("error:")
        {
            warn("Package.resolved 고정 빌드 실패 → 고정 없이 다시 빌드 (앱 레포의 Package.resolved가 바뀔 수 있음)");
            r = sh(&cmd)?;
        }
        Ok(r)
    })();
    build::swiftui_restore(ws, manifest.as_deref())?;
    let r = r?;
    base::write_file(&log_path, &r.stdout)?;
    let after = results::git(&app_dir, &status_args);
    if before.is_some() && after != before {
        warn(&format!(
            "빌드 중 앱 레포 파일이 바뀌었습니다 (QA가 만든 변경일 수 있음): {}",
            changed_files(&before, &after).join(", ")
        ));
    }
    if r.code != 0 {
        let errors = build::unique(
            py::splitlines(&r.stdout)
                .into_iter()
                .filter(|l| l.contains("error:"))
                .take(15),
        );
        let mut lines = errors;
        if let Some(h) = arch_hint(&r.stdout) {
            lines.push(h);
        }
        let hint = if lines.is_empty() {
            format!("로그: {}", log_path.display())
        } else {
            lines.join("\n   ")
        };
        return Err(Fail::new("앱 빌드 실패").hint(hint));
    }
    let Some(app_path) = find_built_app(ws) else {
        return Err(Fail::new(format!(
            "빌드 결과에서 {} 앱을 찾지 못했습니다.",
            ws.bundle_id_str()
        ))
        .hint("qakit.yml의 bundleId/configuration 확인"));
    };
    let app_name = app_path.file_name().unwrap().to_string_lossy().into_owned();
    if let Some(dev) = ws.device.clone() {
        if build::value_is(&ws.autoid, "inject") {
            device::embed_autoid(&app_path, &ws.autoid_dylib())?;
        }
        device::device_install(ws, &app_path)?;
        ok(&format!("설치: {app_name} → {}", dev.name));
        if !ws.permissions.is_empty() {
            info(&format!(
                "ℹ️  실기기는 권한을 미리 허용할 수 없습니다 → 처음 한 번 기기에서 허용하거나 시나리오가 팝업을 누르게 하세요 ({})",
                ws.permissions.iter().map(|p| p.py_str()).collect::<Vec<_>>().join(", ")
            ));
        }
        state.set("installedOn", Json::str(&udid));
        results::save_state(ws, &ws.state_name, &state)?;
        return Ok(());
    }
    sh_ok(&[
        "xcrun",
        "simctl",
        "install",
        &udid,
        &app_path.display().to_string(),
    ])?;
    ok(&format!("설치: {app_name} → {}", ws.simulator));
    let bid = ws.bundle_id_str();
    for perm in &ws.permissions {
        let perm = perm.py_str();
        let r = sh(&["xcrun", "simctl", "privacy", &udid, "grant", &perm, &bid])?;
        if r.code == 0 {
            ok(&format!("권한 허용: {perm}"));
        } else {
            warn(&format!("권한 허용: {perm} 실패"));
        }
    }
    state.set("installedOn", Json::str(&udid));
    results::save_state(ws, &ws.state_name, &state)
}

/// `Info.plist`의 키 하나 (`plutil -extract <키> raw`). 없거나 읽지 못하면 `None`이에요(D-34).
pub fn plist_value(plist: &Path, key: &str) -> Option<String> {
    let r = base::capture(
        &[
            "plutil",
            "-extract",
            key,
            "raw",
            "-o",
            "-",
            &plist.display().to_string(),
        ],
        None,
        None,
        None,
        None,
        false,
    )
    .ok()?;
    (r.code == 0).then(|| r.stdout.trim_end_matches('\n').to_string())
}

/// 빌드 결과에서 이 작업공간 bundle ID의 `.app` (`find_built_app`).
pub fn find_built_app(ws: &Workspace) -> Option<PathBuf> {
    let products = ws.app_build_dir().join("Build").join("Products");
    let suffix = if ws.device.is_some() {
        "-iphoneos"
    } else {
        "-iphonesimulator"
    };
    let bid = ws.bundle_id_str();
    for dir in std::fs::read_dir(&products).into_iter().flatten().flatten() {
        if !dir.file_name().to_string_lossy().ends_with(suffix) {
            continue;
        }
        for app in std::fs::read_dir(dir.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = app.path();
            if !path.extension().is_some_and(|e| e == "app") {
                continue;
            }
            if plist_value(&path.join("Info.plist"), "CFBundleIdentifier").as_deref()
                == Some(bid.as_str())
            {
                return Some(path);
            }
        }
    }
    None
}

// ─────────────────────────────── 명령: dump-ui ───────────────────────────────

/// `qakit dump-ui`의 인자.
#[derive(Clone)]
pub struct DumpUiArgs {
    pub attach: bool,
    /// 파이썬 값 그대로(기본 `3`, `--settle 0.5`면 `0.5`) — 실행기에 넘기는 글자가 같게요.
    pub settle: Json,
    pub wait_id: Option<String>,
    pub print: bool,
}

/// `qakit dump-ui`.
pub fn cmd_dump_ui(workspace: Option<&str>, args: &DumpUiArgs) -> Result<()> {
    let mut ws = base::find_workspace(workspace)?;
    if ws.platform == "android" {
        let text = android::android_dump_ui_ws(&mut ws, args)?;
        return save_ui_dump(&ws, args, &text);
    }
    let _lock = device::sim_lock(&mut ws, "qakit dump-ui")?;
    let mut extra: Vec<(String, String)> = vec![
        (
            "DUMP_MODE".into(),
            if args.attach { "attach" } else { "launch" }.into(),
        ),
        ("DUMP_SETTLE".into(), args.settle.py_str()),
    ];
    if let Some(w) = args.wait_id.as_deref().filter(|w| !w.is_empty()) {
        extra.push(("DUMP_WAIT_ID".into(), w.into()));
    }
    let dump = ws.results_dir.join("ui-dump.txt");
    if dump.exists() {
        let _ = std::fs::remove_file(&dump);
    }
    let (_success, xcresult, _output) = if build::has_swift_runner(&ws) && ws.device.is_none() {
        build::run_tests(
            &mut ws,
            &[base::DUMP_TEST.to_string()],
            &extra,
            "dump",
            true,
        )?
    } else {
        crate::run::run_scenario_runner(
            &mut ws,
            "test_dump",
            &extra,
            "dump",
            true,
            None,
            None,
            None,
        )?
    };
    let mask = base::masker(&ws.secrets());
    if !dump.exists() {
        println!("{}", results::summarize(&xcresult, &mask)?);
        return Err(Fail::new("화면 덤프 실패"));
    }
    let text = py::read_text(&dump).map_err(io)?;
    save_ui_dump(&ws, args, &mask(&text))
}

/// 덤프 텍스트를 `results/ui-dump.txt`와 `results/dumps/`에 저장하고 요약을 보여 줘요 (`save_ui_dump`).
pub fn save_ui_dump(ws: &Workspace, args: &DumpUiArgs, text: &str) -> Result<()> {
    let dump = ws.results_dir.join("ui-dump.txt");
    base::mkdirs(dump.parent().unwrap())?;
    base::write_file(&dump, text)?;
    let archive = ws.results_dir.join("dumps");
    let _ = std::fs::create_dir(&archive);
    base::write_file(
        &archive.join(format!("ui-dump-{}.txt", base::timestamp())),
        text,
    )?;
    let header: Vec<&str> = py::splitlines(text)
        .into_iter()
        .filter(|l| l.starts_with('#'))
        .collect();
    for l in header.iter().skip(2) {
        info(l.trim_start_matches(['#', ' ']));
    }
    ok(&format!("저장: {}", dump.display()));
    if args.print {
        println!("{text}");
    }
    Ok(())
}

// ─────────────────────────────── 명령: test ───────────────────────────────

/// 앱 재설치 + 키체인 초기화 → 처음 설치한 상태 (`reset_app`).
pub fn reset_app(ws: &Workspace, udid: &str) -> Result<()> {
    if ws.platform == "android" {
        android::adb(udid, &["shell", "pm", "clear", &ws.package], true, None)?;
        ok("앱 초기화 (pm clear)");
        return android::android_grant_permissions(ws, udid);
    }
    let Some(app_path) = find_built_app(ws) else {
        return Err(Fail::new("재설치할 앱 빌드가 없습니다.").hint("qakit build-app"));
    };
    let bid = ws.bundle_id_str();
    if let Some(dev) = &ws.device {
        let id = dev.id.clone().unwrap_or_default();
        sh(&[
            "xcrun",
            "devicectl",
            "device",
            "uninstall",
            "app",
            "--device",
            &id,
            &bid,
        ])?;
        device::device_install(ws, &app_path)?;
        ok("앱 초기화 (재설치 — 실기기는 키체인을 지울 수 없어 저장된 로그인 정보가 남을 수 있음)");
        return Ok(());
    }
    sh(&["xcrun", "simctl", "terminate", udid, &bid])?;
    sh(&["xcrun", "simctl", "uninstall", udid, &bid])?;
    sh(&["xcrun", "simctl", "keychain", udid, "reset"])?;
    sh_ok(&[
        "xcrun",
        "simctl",
        "install",
        udid,
        &app_path.display().to_string(),
    ])?;
    for perm in &ws.permissions {
        sh(&[
            "xcrun",
            "simctl",
            "privacy",
            udid,
            "grant",
            &perm.py_str(),
            &bid,
        ])?;
    }
    ok("앱 초기화 (재설치 + 키체인 초기화)");
    Ok(())
}

/// `qakit test [필터...] [--reset]`.
pub fn cmd_test(workspace: Option<&str>, filters: &[String], reset: bool) -> Result<()> {
    let mut ws = base::find_workspace(workspace)?;
    let result = (|| {
        let _lock = device::sim_lock(&mut ws, &format!("qakit test {}", filters.join(" ")))?;
        test_ws(&mut ws, filters, reset)
    })();
    build::update_readme(&ws, true);
    result
}

fn test_ws(ws: &mut Workspace, only: &[String], reset: bool) -> Result<()> {
    if ws.device.is_some() {
        return Err(Fail::new("qakit test는 아직 실기기를 지원하지 않습니다.")
            .hint("실기기는 시나리오로: qakit run <시나리오> --device"));
    }
    if !build::has_swift_runner(ws) {
        return Err(Fail::new("Swift 테스트가 없는 작업공간입니다.")
            .hint("시나리오는 qakit run <시나리오>, 목록은 ls scenarios/"));
    }
    results::prefetch_worktree(ws);
    let mut extra: Vec<(String, String)> = Vec::new();
    results::auto_sync(ws)?;
    if reset {
        let udid = match &ws.device {
            Some(d) => d.udid.clone(),
            None => device::ensure_booted(ws)?,
        };
        reset_app(ws, &udid)?;
        extra.push(("RESET".into(), "1".into()));
    }
    info(&format!(
        "테스트 실행: {}",
        if only.is_empty() {
            "전체".to_string()
        } else {
            only.join(", ")
        }
    ));
    let (success, xcresult, _) = build::run_tests(ws, only, &extra, "test", false)?;
    println!();
    if success {
        ok(&format!("통과 — 결과: {}", xcresult.display()));
        return Ok(());
    }
    let mask = base::masker(&ws.secrets());
    println!("{}", results::summarize(&xcresult, &mask)?);
    Err(Fail::new("실패").hint(format!("자세한 결과: {}", xcresult.display())))
}
