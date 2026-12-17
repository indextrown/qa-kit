//! 저장 · do · MCP · AI · 업데이트 골든 비교 (5단계).
//!
//! `tests/cases/mcp.json`의 케이스를 4단계와 같은 가짜 도구(`tests/fake-bin`)가 먼저 오는 PATH에서 돌려
//! `tests/golden/mcp/<이름>.json`과 비교해요. 가짜 `xcodebuild`의 상주 실행기가 `/step` · `/dump` · `/launch`에도 답해서
//! `qakit do`와 MCP 조작 도구가 실제 요청 순서대로 돌아요.
//!
//! 케이스 키 (golden_run과 같은 것 말고):
//! - `stdin`: 표준 입력으로 넣을 글 (MCP JSON-RPC 줄)
//! - `more`: 같은 임시 폴더에서 이어서 돌릴 명령들. 결과는 `more` 배열에 넣어요
//! - `kit`: 임시 도구 폴더를 만들어 거기서 실행해요(`true`면 `<임시>/kit`, 글자면 그 경로). 원래 도구 폴더의 항목은
//!   링크로 잇고 `VERSION`은 `1.0.0`으로 둬요. 파이썬은 `bin/qakit` 사본을, Rust는 `bin/qakit-rs` 사본만 둬서
//!   Rust가 자기 하위 명령을 파이썬 `bin/qakit`이 아니라 지금 바이너리로 띄우는지 봐요(D-16, R9)
//! - `kit_git`: 임시 도구 폴더를 git 저장소로 만들고 원격과의 관계를 정해요(`behind` · `latest` · `ahead` ·
//!   `diverged` · `dirty` · `no-upstream` · `branch`). 이때 PATH 앞에 진짜 git을 둬요
//! - `links`: 만들 심볼릭 링크 (임시 폴더 기준 경로 → 대상). 대상의 `{TMP}` · `{KIT}`는 바꿔 넣어요
//! - `fake_tools`: PATH 앞에 둘 가짜 도구 이름(`claude` · `codex`)
//! - `path_first`: PATH 맨 앞에 더할 폴더 (`{TMP}` 바꿔 넣음)
//! - `list_dir` · `list_links`: 실행 뒤 파일 목록 · 링크 목록을 결과에 넣을 폴더
//! - `env` 값의 `{TMP}`는 임시 폴더로 바꿔요
//!
//! `QAKIT_GOLDEN_RECORD=1`이면 파이썬으로 골든을 다시 써요(`scripts/record-golden.sh`).

mod common;

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use regex::Regex;
use serde_json::{json, Value};

use common::{args_of, check_group, kit_dir, Sandbox, PYTHON};

const GIT: &str = "/usr/bin/git";

/// 시각 · 걸린 시간 · 포트 · 프로세스 번호처럼 실행마다 다른 값을 고정 글자로 바꿔요.
fn normalize_more(text: &str) -> String {
    let rules: [(&str, &str); 17] = [
        // 300자에서 잘린 요약 속 임시 폴더 경로는 `<TMP>`로 못 바꿔요. 맥마다 다른 앞부분만 바꿔요.
        (
            r"(?:/private)?/var/folders/[A-Za-z0-9_]+/[A-Za-z0-9_]+/T/",
            "<SYSTMP>/",
        ),
        (r"\d{4}-\d{2}-\d{2}/\d{2}-\d{2}-\d{2}_", "<DAY>/<HMS>_"),
        (r"\.video-\d+-\d+\.mp4", ".video-<N>.mp4"),
        (r"\b[0-9a-f]{40}\b", "<TOKEN>"),
        (r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}", "<AT>"),
        (r"\d{4}-\d{2}-\d{2}T\d{6}", "<SNAP>"),
        (r"\d{4}-\d{2}-\d{2}_\d{2}-\d{2}-\d{2}(?:-\d+)?", "<STAMP>"),
        (r"\d{4}-\d{2}-\d{2} \d{2}:\d{2}", "<MINUTE>"),
        (r"\d{8}-\d{6}", "<TS>"),
        (r"\d+(?:\.\d+)?초", "N초"),
        (r"포트 \d+", "포트 N"),
        (r#""seconds": [\d.]+"#, r#""seconds": N"#),
        (r#""port": \d+"#, r#""port": N"#),
        (r#""pid": \d+"#, r#""pid": N"#),
        (r#""kit": "[^"]*""#, r#""kit": "<KITVER>""#),
        (r#""durationMs": \d+"#, r#""durationMs": N"#),
        (r"\d+ms\b", "Nms"),
    ];
    let mut out = text.to_string();
    for (pattern, to) in rules {
        out = Regex::new(pattern)
            .unwrap()
            .replace_all(&out, to)
            .into_owned();
    }
    out
}

fn fill(text: &str, sandbox: &Sandbox, kit: &Path) -> String {
    text.replace("{TMP}", &sandbox.root.display().to_string())
        .replace("{KIT}", &kit.display().to_string())
}

/// 임시 도구 폴더. 원래 도구 폴더의 항목을 링크로 잇고 `VERSION`은 고정 값으로 둬요.
fn make_kit(sandbox: &Sandbox, case: &Value, record: bool) -> Option<PathBuf> {
    let rel = match &case["kit"] {
        Value::Bool(true) => "kit".to_string(),
        Value::String(s) => s.clone(),
        _ => return None,
    };
    let kit = sandbox.root.join(rel);
    fs::create_dir_all(kit.join("bin")).unwrap();
    let real = kit_dir();
    for entry in fs::read_dir(&real).unwrap() {
        let name = entry.unwrap().file_name();
        let text = name.to_string_lossy();
        if [
            "bin",
            "VERSION",
            "target",
            ".git",
            ".gitignore",
            "NOTES.txt",
            "CLAUDE.local.md",
        ]
        .contains(&text.as_ref())
        {
            continue;
        }
        symlink(real.join(&name), kit.join(&name)).unwrap();
    }
    fs::write(kit.join("VERSION"), "1.0.0\n").unwrap();
    if record {
        fs::copy(real.join("bin/qakit"), kit.join("bin/qakit")).unwrap();
    } else {
        fs::copy(env!("CARGO_BIN_EXE_qakit"), kit.join("bin/qakit-rs")).unwrap();
    }
    Some(kit)
}

fn git(dir: &Path, home: &Path, args: &[&str]) {
    let out = Command::new(GIT)
        .current_dir(dir)
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_AUTHOR_NAME", "golden")
        .env("GIT_AUTHOR_EMAIL", "golden@example.com")
        .env("GIT_COMMITTER_NAME", "golden")
        .env("GIT_COMMITTER_EMAIL", "golden@example.com")
        .env("GIT_AUTHOR_DATE", "2026-12-01T10:00:00+0900")
        .env("GIT_COMMITTER_DATE", "2026-12-01T10:00:00+0900")
        .args([
            "-c",
            "init.defaultBranch=main",
            "-c",
            "advice.detachedHead=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// 도구 폴더를 원격(`<임시>/upstream.git`)을 따라가는 git 저장소로 만들어요. 커밋 시각 · 작성자를 고정해서
/// 파이썬 기록과 Rust 비교의 커밋 해시가 같아요.
fn make_kit_git(sandbox: &Sandbox, kit: &Path, mode: &str) {
    let home = sandbox.root.join("home");
    let upstream = sandbox.root.join("upstream.git");
    let up = upstream.display().to_string();
    fs::write(
        kit.join(".gitignore"),
        "*\n!.gitignore\n!VERSION\n!NOTES.txt\n",
    )
    .unwrap();
    fs::write(kit.join("NOTES.txt"), "처음\n").unwrap();
    git(kit, &home, &["init", "-q"]);
    git(kit, &home, &["add", ".gitignore", "VERSION", "NOTES.txt"]);
    git(kit, &home, &["commit", "-q", "-m", "시작"]);
    if mode == "no-upstream" {
        return;
    }
    git(&sandbox.root, &home, &["init", "-q", "--bare", &up]);
    git(kit, &home, &["remote", "add", "origin", &up]);
    git(kit, &home, &["push", "-q", "-u", "origin", "main"]);
    if mode != "latest" && mode != "ahead" {
        let dev = sandbox.root.join("dev");
        git(&sandbox.root, &home, &["clone", "-q", &up, "dev"]);
        fs::write(dev.join("VERSION"), "1.1.0\n").unwrap();
        git(&dev, &home, &["commit", "-q", "-am", "기능 추가"]);
        fs::write(dev.join("NOTES.txt"), "고침\n").unwrap();
        git(&dev, &home, &["commit", "-q", "-am", "버그 고침"]);
        git(&dev, &home, &["push", "-q", "origin", "main"]);
    }
    match mode {
        "ahead" | "diverged" => {
            fs::write(kit.join("NOTES.txt"), "로컬\n").unwrap();
            git(kit, &home, &["commit", "-q", "-am", "로컬 커밋"]);
        }
        "dirty" => fs::write(kit.join("VERSION"), "1.0.0-local\n").unwrap(),
        "branch" => {
            git(kit, &home, &["checkout", "-q", "-b", "feature"]);
            git(kit, &home, &["branch", "-q", "-u", "origin/main"]);
        }
        _ => {}
    }
}

fn prepare(sandbox: &Sandbox, case: &Value, kit: &Path) {
    for rel in case["remove"].as_array().into_iter().flatten() {
        let path = sandbox.root.join(rel.as_str().unwrap());
        if path.is_dir() {
            fs::remove_dir_all(&path).unwrap();
        } else {
            let _ = fs::remove_file(&path);
        }
    }
    if let Some(links) = case["links"].as_object() {
        for (rel, target) in links {
            let path = sandbox.root.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            symlink(fill(target.as_str().unwrap(), sandbox, kit), &path).unwrap();
        }
    }
}

/// `list_dir`: 폴더 아래 파일 (상대 경로, 정렬).
fn list_dir(root: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() && !path.is_symlink() {
                walk(base, &path, out);
            } else {
                out.push(path.strip_prefix(base).unwrap().display().to_string());
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// `list_links`: 폴더의 항목. 링크면 `이름 -> 대상`, 파일이면 `이름 (파일)`.
fn list_links(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return vec!["<없음>".into()];
    };
    let mut out: Vec<String> = entries
        .map(|e| {
            let path = e.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            match fs::read_link(&path) {
                Ok(target) => format!("{name} -> {}", target.display()),
                Err(_) if path.is_dir() => format!("{name}/"),
                Err(_) => format!("{name} (파일)"),
            }
        })
        .collect();
    out.sort();
    out
}

struct Runner<'a> {
    sandbox: &'a Sandbox,
    case: &'a Value,
    record: bool,
    kit: Option<PathBuf>,
    path_first: Vec<String>,
}

impl Runner<'_> {
    fn command(&self, args: &[String]) -> Command {
        let kind = self.case["kind"].as_str().unwrap();
        let real = kit_dir();
        let kit = self.kit.clone().unwrap_or_else(|| real.clone());
        let rust = match &self.kit {
            Some(k) => k.join("bin/qakit-rs"),
            None => PathBuf::from(env!("CARGO_BIN_EXE_qakit")),
        };
        let mut command = match (kind, self.record) {
            ("cli", true) => {
                let mut c = self.sandbox.command(Path::new(PYTHON), self.case);
                c.arg(kit.join("bin/qakit")).args(args);
                c
            }
            ("cli", false) => {
                let mut c = self.sandbox.command(&rust, self.case);
                // 이 묶음의 명령은 모두 Rust로 옮겼어요. 파이썬으로 넘어가면 99로 끝나 골든과 달라져요.
                c.env("QAKIT_FALLBACK_FORBID", "1").args(args);
                c
            }
            ("call", true) => {
                let mut c = self.sandbox.command(Path::new(PYTHON), self.case);
                c.arg(real.join("tests/golden/py_dump.py"))
                    .arg("call")
                    .args(args);
                c
            }
            ("call", false) => {
                let mut c = self.sandbox.command(&rust, self.case);
                c.env("QAKIT_GOLDEN_DUMP", "call").args(args);
                c
            }
            _ => panic!("모르는 케이스 종류: {kind}"),
        };
        command.env("QAKIT_HOME", self.sandbox.root.join("qhome"));
        if let Some(env) = self.case["env"].as_object() {
            for (key, value) in env {
                command.env(key, fill(value.as_str().unwrap(), self.sandbox, &kit));
            }
        }
        if !self.path_first.is_empty() {
            let old = command
                .get_envs()
                .find(|(k, _)| *k == "PATH")
                .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
                .unwrap_or_default();
            command.env("PATH", format!("{}:{old}", self.path_first.join(":")));
        }
        command
    }

    fn run(&self, args: &[String], stdin: Option<&str>) -> Value {
        let mut command = self.command(args);
        command
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().expect("실행 실패");
        if let Some(text) = stdin {
            let mut pipe = child.stdin.take().unwrap();
            pipe.write_all(text.as_bytes()).unwrap();
        }
        let output = child.wait_with_output().unwrap();
        let norm = |b: &[u8]| normalize_more(&self.sandbox.normalize(&String::from_utf8_lossy(b)));
        json!({
            "code": output.status.code().unwrap_or(-1),
            "stdout": norm(&output.stdout),
            "stderr": norm(&output.stderr),
        })
    }
}

fn run_case(case: &Value, record: bool) -> Value {
    let name = case["name"].as_str().unwrap();
    let sandbox = Sandbox::new("mcp", name, case);
    let kit = make_kit(&sandbox, case, record);
    let kit_or_real = kit.clone().unwrap_or_else(kit_dir);
    let mut path_first: Vec<String> = case["path_first"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| fill(p.as_str().unwrap(), &sandbox, &kit_or_real))
        .collect();
    if let (Some(k), Some(mode)) = (&kit, case["kit_git"].as_str()) {
        make_kit_git(&sandbox, k, mode);
        let bin = sandbox.root.join("realgit");
        fs::create_dir_all(&bin).unwrap();
        symlink(GIT, bin.join("git")).unwrap();
        path_first.push(bin.display().to_string());
    }
    if let Some(tools) = case["fake_tools"].as_array() {
        let bin = sandbox.root.join("extra-bin");
        fs::create_dir_all(&bin).unwrap();
        for tool in tools {
            symlink(
                kit_dir().join("tests/fake-bin/fake_tool.py"),
                bin.join(tool.as_str().unwrap()),
            )
            .unwrap();
        }
        path_first.push(bin.display().to_string());
    }
    prepare(&sandbox, case, &kit_or_real);
    let runner = Runner {
        sandbox: &sandbox,
        case,
        record,
        kit,
        path_first,
    };
    let mut result = runner.run(&args_of(case), case["stdin"].as_str());
    if let Some(more) = case["more"].as_array() {
        let rows: Vec<Value> = more
            .iter()
            .map(|args| {
                let args: Vec<String> = args
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|a| a.as_str().unwrap().to_string())
                    .collect();
                runner.run(&args, None)
            })
            .collect();
        result["more"] = Value::Array(rows);
    }
    let calls: Value =
        serde_json::from_str(&normalize_more(&sandbox.calls(case).to_string())).unwrap();
    result["calls"] = calls;
    let mut files = serde_json::Map::new();
    for rel in case["read"].as_array().into_iter().flatten() {
        let rel = rel.as_str().unwrap();
        let text = fs::read_to_string(sandbox.root.join(rel))
            .map(|t| normalize_more(&sandbox.normalize(&t)))
            .unwrap_or_else(|_| "<없음>".into());
        files.insert(rel.to_string(), Value::String(text));
    }
    for rel in case["list_dir"].as_array().into_iter().flatten() {
        let rel = rel.as_str().unwrap();
        let items: Vec<Value> = list_dir(&sandbox.root.join(rel))
            .into_iter()
            .map(|p| Value::String(normalize_more(&p)))
            .collect();
        files.insert(format!("{rel}/"), Value::Array(items));
    }
    for rel in case["list_links"].as_array().into_iter().flatten() {
        let rel = rel.as_str().unwrap();
        let items: Vec<Value> = list_links(&sandbox.root.join(rel))
            .into_iter()
            .map(|p| Value::String(normalize_more(&sandbox.normalize(&p))))
            .collect();
        files.insert(format!("{rel} (링크)"), Value::Array(items));
    }
    sandbox.cleanup();
    if !files.is_empty() {
        result["files"] = Value::Object(files);
    }
    result
}

#[test]
fn golden_mcp() {
    check_group("mcp", run_case);
}
