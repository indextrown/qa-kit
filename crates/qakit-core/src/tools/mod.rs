//! 시나리오 언어 · ID 생성 · README 자동 표 (`Tools/scenario/*.py`, `Tools/gen-ids/gen_ids.py`).

pub mod gen_ids;
pub mod qa_readme;
pub mod scenario;

use std::path::{Component, Path, PathBuf};

/// 파이썬 `pathlib`이 경로를 적는 모양: 가운데 `.`과 겹친 `/`를 지워요(`Path(".") / "steps"` → `steps`).
pub fn pathlib(path: &Path) -> PathBuf {
    let parts: Vec<Component> = path
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect();
    if parts.is_empty() {
        return PathBuf::from(".");
    }
    parts.iter().collect()
}
