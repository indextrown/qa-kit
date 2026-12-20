//! 앱 셸의 화면 밖 규칙: 최근 작업공간 목록, 작업공간 경로로 창 찾기, 열기 요청 경로 읽기.
//!
//! gpui 없이 돌아서 단위 테스트로 봐요(`cargo test -p qakit-app shell`).

use std::path::{Path, PathBuf};

/// 최근 작업공간은 이만큼만 기억해요 (Swift `Recents`와 같아요).
pub const MAX_RECENTS: usize = 10;

/// 작업공간 경로를 한 모양으로 맞춰요: 절대 경로, 심볼릭 링크 풀기, 끝 `/` 없애기.
/// 없는 경로는 `.` · `..`만 정리해요.
pub fn normalize(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    if let Ok(real) = abs.canonicalize() {
        return real;
    }
    let mut out = PathBuf::new();
    for part in abs.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// 맨 앞에 더하고, 같은 경로는 한 번만, 최대 [`MAX_RECENTS`]개.
pub fn add_recent(list: &mut Vec<String>, path: &str) {
    list.retain(|p| p != path);
    list.insert(0, path.to_string());
    list.truncate(MAX_RECENTS);
}

/// 목록에서 빼요.
pub fn remove_recent(list: &mut Vec<String>, path: &str) {
    list.retain(|p| p != path);
}

/// 열린 작업공간 창. 같은 작업공간은 창 하나만 열어요(서버 · 작업이 둘 생기지 않게).
#[derive(Debug)]
pub struct Registry<H> {
    windows: Vec<(PathBuf, H)>,
}

impl<H> Default for Registry<H> {
    fn default() -> Self {
        Registry {
            windows: Vec::new(),
        }
    }
}

impl<H: Clone + PartialEq> Registry<H> {
    pub fn insert(&mut self, path: &Path, handle: H) {
        let path = normalize(path);
        self.windows.retain(|(p, _)| *p != path);
        self.windows.push((path, handle));
    }

    /// 경로로 창 찾기 (끝 `/`, 링크, `.`가 달라도 같은 작업공간이면 찾아요).
    pub fn find(&self, path: &Path) -> Option<H> {
        let path = normalize(path);
        self.windows
            .iter()
            .find(|(p, _)| *p == path)
            .map(|(_, h)| h.clone())
    }

    /// 창이 닫히면 빼요. 뺀 작업공간 경로를 돌려줘요.
    pub fn remove(&mut self, handle: &H) -> Option<PathBuf> {
        let at = self.windows.iter().position(|(_, h)| h == handle)?;
        Some(self.windows.remove(at).0)
    }

    /// 경로 순으로 (메뉴 막대 목록).
    pub fn entries(&self) -> Vec<(PathBuf, H)> {
        let mut out = self.windows.clone();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }
}

/// 런처 · 메뉴에 보일 이름: 폴더 이름이 3글자 이하(`QA`)면 위 폴더 이름을 붙여요.
pub fn workspace_title(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    match path.parent().and_then(Path::file_name) {
        Some(parent) if name.chars().count() <= 3 => {
            format!("{} / {name}", parent.to_string_lossy())
        }
        _ => name,
    }
}

/// 홈을 `~`로 줄여요.
pub fn tilde(path: &Path) -> String {
    let home = qakit_core::base::home_dir();
    match path.strip_prefix(&home) {
        Ok(rest) if home != Path::new("/") => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

/// macOS가 넘긴 열기 주소(`file:///…/` 퍼센트 인코딩, 또는 그냥 경로)를 경로로 바꿔요. 다른 주소는 버려요.
pub fn path_from_url(url: &str) -> Option<PathBuf> {
    let raw = if let Some(rest) = url.strip_prefix("file://") {
        // file://localhost/… 도 받아요.
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        percent_decode(rest)?
    } else if url.starts_with('/') {
        url.to_string()
    } else {
        return None;
    };
    let trimmed = raw.trim_end_matches('/');
    Some(PathBuf::from(if trimmed.is_empty() {
        "/"
    } else {
        trimmed
    }))
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// 실행 인자에서 열 작업공간: 그냥 경로, 또는 Swift 앱 때의 `-workspace <경로>`.
pub fn paths_from_args(args: &[String]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut it = args.iter().peekable();
    while let Some(arg) = it.next() {
        if arg == "-workspace" {
            if let Some(value) = it.next() {
                out.push(PathBuf::from(value));
            }
        } else if arg.starts_with('/') || arg.starts_with('.') || arg.starts_with('~') {
            out.push(qakit_core::base::expand_user(arg));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recents_keep_ten_newest_without_duplicates() {
        let mut list = Vec::new();
        for i in 0..12 {
            add_recent(&mut list, &format!("/ws/{i}"));
        }
        assert_eq!(list.len(), MAX_RECENTS);
        assert_eq!(list.first().map(String::as_str), Some("/ws/11"));
        assert_eq!(list.last().map(String::as_str), Some("/ws/2"));

        add_recent(&mut list, "/ws/5");
        assert_eq!(list.len(), MAX_RECENTS);
        assert_eq!(list[0], "/ws/5");
        assert_eq!(list.iter().filter(|p| *p == "/ws/5").count(), 1);

        remove_recent(&mut list, "/ws/5");
        assert_eq!(list.len(), MAX_RECENTS - 1);
        assert!(!list.contains(&"/ws/5".to_string()));
    }

    #[test]
    fn registry_finds_window_by_any_spelling_of_the_path() {
        let dir = std::env::temp_dir().join(format!("qakit-shell-{}", std::process::id()));
        let ws = dir.join("QA");
        std::fs::create_dir_all(&ws).unwrap();
        let link = dir.join("link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(&ws, &link).unwrap();

        let mut reg = Registry::default();
        reg.insert(&ws, 1u32);
        reg.insert(Path::new("/nowhere/other"), 2u32);
        assert_eq!(reg.find(&ws), Some(1));
        assert_eq!(
            reg.find(&PathBuf::from(format!("{}/", ws.display()))),
            Some(1)
        );
        assert_eq!(reg.find(&dir.join("QA/../QA")), Some(1));
        assert_eq!(reg.find(&link), Some(1));
        assert_eq!(reg.find(Path::new("/nowhere/other/")), Some(2));
        assert_eq!(reg.find(&dir), None);

        // 같은 작업공간을 다시 넣으면 새 창으로 바뀌어요(창은 하나).
        reg.insert(&link, 3u32);
        assert_eq!(reg.find(&ws), Some(3));
        assert_eq!(reg.entries().len(), 2);

        assert_eq!(reg.remove(&3), Some(normalize(&ws)));
        assert_eq!(reg.find(&ws), None);
        assert_eq!(reg.remove(&3), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn titles_and_open_urls() {
        assert_eq!(workspace_title(Path::new("/a/my-app/QA")), "my-app / QA");
        assert_eq!(
            workspace_title(Path::new("/a/qa-workspace")),
            "qa-workspace"
        );
        let home = qakit_core::base::home_dir();
        assert_eq!(tilde(&home.join("x/y")), "~/x/y");
        assert_eq!(tilde(Path::new("/opt/x")), "/opt/x");

        assert_eq!(
            path_from_url("file:///Users/me/%ED%95%9C%EA%B8%80%20QA/"),
            Some(PathBuf::from("/Users/me/한글 QA"))
        );
        assert_eq!(path_from_url("/tmp/ws"), Some(PathBuf::from("/tmp/ws")));
        assert_eq!(path_from_url("https://example.com"), None);

        let args: Vec<String> = [
            "-workspace",
            "/a/b",
            "/c/d",
            "-NSDocumentRevisionsDebugMode",
            "YES",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            paths_from_args(&args),
            vec![PathBuf::from("/a/b"), PathBuf::from("/c/d")]
        );
    }
}
