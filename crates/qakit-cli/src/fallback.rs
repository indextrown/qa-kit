//! 아직 옮기지 않은 명령을 파이썬 qakit에 넘겨요 (D-2). 10단계에서 이 파일을 지워요.
//!
//! 같은 인자 · 환경 · 작업 폴더로 `python3 <도구 폴더>/bin/qakit`을 `exec`해서, 출력 · 종료 코드 · 신호가
//! 파이썬을 직접 부른 것과 같아요. `bin/qakit` 첫 줄(`/usr/bin/env python3`)과 같은 python3를 PATH에서 찾아요.

use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::process::Command;

use qakit_core::base;

pub fn exec(args: &[OsString]) -> ! {
    let script = base::kit_dir().join("bin").join("qakit");
    let error = Command::new("python3").arg(&script).args(args).exec();
    base::Fail::new(format!("파이썬 qakit을 실행하지 못했습니다: {error}"))
        .hint(format!(
            "{}와 python3가 있는지 확인하세요",
            script.display()
        ))
        .report();
    std::process::exit(1);
}
