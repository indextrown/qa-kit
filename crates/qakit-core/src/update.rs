//! `qakit update` (`90_update_main.py`의 `cmd_update`): 설치한 도구 폴더를 원격의 최신으로 받아요(git fast-forward만).

use crate::base::{self, info, ok, warn, Fail, Result, RunOptions};
use crate::build;
use crate::py;
use crate::results::git;
use crate::save;

fn last_chars(text: &str, n: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars[chars.len().saturating_sub(n)..].iter().collect()
}

/// `qakit update [--check]`. 명령 · 스킬은 링크라 그대로 바뀌어요.
pub fn cmd_update(check: bool) -> Result<()> {
    let repo = base::kit_dir().to_path_buf();
    let repo_text = repo.display().to_string();
    if repo_text.contains(".app/Contents/") {
        return Err(
            Fail::new("맥 앱 안의 qakit은 앱을 새 버전으로 바꿔 업데이트합니다.")
                .hint("https://github.com/indextrown/qa-kit/releases 에서 새 버전 받기"),
        );
    }
    if git(&repo, &["rev-parse", "--git-dir"]).is_none() {
        return Err(Fail::new(format!("{repo_text}는 git 저장소가 아닙니다."))
            .hint("git clone으로 설치한 경우만 qakit update를 쓸 수 있습니다"));
    }
    let branch =
        git(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]).unwrap_or_else(|| "None".into());
    let upstream = git(
        &repo,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    );
    if upstream.as_deref().unwrap_or_default().is_empty() {
        return Err(
            Fail::new(format!("브랜치 {branch}에 연결된 원격 브랜치가 없습니다."))
                .hint(format!("git -C {repo_text} branch -u origin/main")),
        );
    }
    if branch != "main" {
        warn(&format!(
            "설치 폴더가 {branch} 브랜치입니다. 배포 버전은 main입니다 (개발 중이 아니면 git -C {repo_text} switch main)"
        ));
    }

    let old_version = build::kit_version();
    info(&format!("확인 중: {repo_text} ({branch}, {old_version})"));
    let r = base::run(
        &["git", "-C", &repo_text, "fetch", "--tags", "--quiet"],
        RunOptions::unchecked(),
    )?;
    if r.code != 0 {
        return Err(
            Fail::new("원격 저장소에서 받지 못했습니다 (네트워크·권한 확인)")
                .hint(last_chars(&r.stdout, 400)),
        );
    }

    let count = |range: &str| -> i64 {
        git(&repo, &["rev-list", "--count", range])
            .and_then(|s| s.parse().ok())
            .unwrap_or(0)
    };
    let behind = count("HEAD..@{u}");
    let ahead = count("@{u}..HEAD");
    if behind == 0 {
        ok(&format!("이미 최신입니다: qakit {old_version} ({branch})"));
        if ahead > 0 {
            info(&format!("   로컬에만 있는 커밋 {ahead}개가 있습니다"));
        }
        return Ok(());
    }
    let new_version = git(&repo, &["show", "@{u}:VERSION"])
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "?".into());
    info(&format!(
        "새 버전: {old_version} → {} (커밋 {behind}개)",
        py::strip(&new_version)
    ));
    let log = git(&repo, &["log", "--oneline", "--no-merges", "HEAD..@{u}"]).unwrap_or_default();
    for line in py::splitlines(&log).into_iter().take(20) {
        println!("   {line}");
    }
    if check {
        info("받으려면: qakit update");
        return Ok(());
    }

    let status = git(&repo, &["status", "--porcelain", "--untracked-files=no"]).unwrap_or_default();
    let dirty: Vec<&str> = py::splitlines(&status)
        .into_iter()
        .filter(|l| !py::strip(l).is_empty())
        .collect();
    if !dirty.is_empty() {
        let names: Vec<String> = dirty
            .iter()
            .take(5)
            .map(|l| l.chars().skip(3).collect())
            .collect();
        return Err(Fail::new(format!(
            "설치 폴더에 고친 파일이 있어 업데이트하지 않습니다: {}",
            names.join(", ")
        ))
        .hint(format!(
            "git -C {repo_text} status 로 확인 (버려도 되면 git -C {repo_text} checkout -- .)"
        )));
    }
    if ahead > 0 {
        return Err(Fail::new(format!(
            "설치 폴더에 원격에 없는 커밋이 {ahead}개 있어 빨리 감기(fast-forward)가 안 됩니다."
        ))
        .hint(format!("git -C {repo_text} log @{{u}}..HEAD 로 확인")));
    }
    let r = base::run(
        &[
            "git",
            "-C",
            &repo_text,
            "merge",
            "--ff-only",
            "--quiet",
            "@{u}",
        ],
        RunOptions::unchecked(),
    )?;
    if r.code != 0 {
        return Err(Fail::new("업데이트 실패").hint(last_chars(&r.stdout, 400)));
    }
    build::forget_kit_version();
    ok(&format!("업데이트 완료: qakit {}", build::kit_version()));

    save::migrate_old_skill_links()?;
    let cwd = std::env::current_dir().unwrap_or_default();
    let repo_real = base::resolve(&repo, &cwd);
    let elsewhere: Vec<String> = save::skill_links()
        .into_iter()
        .map(|(link, _, _)| link)
        .filter(|l| save::is_symlink(l) && !base::resolve(l, &cwd).starts_with(&repo_real))
        .map(|l| l.display().to_string())
        .collect();
    if !elsewhere.is_empty() {
        warn(&format!(
            "다른 폴더를 가리키는 링크가 있습니다: {} → {repo_text}/bin/qakit install-skill",
            elsewhere.join(", ")
        ));
    }
    info("AutoID·swiftui-ids 도구는 다음 build-app 때 바뀐 것만 자동으로 다시 빌드됩니다.");
    Ok(())
}
