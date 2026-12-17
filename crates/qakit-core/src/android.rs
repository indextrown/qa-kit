//! 안드로이드 SDK · 에뮬레이터 (`lib/qakit/15_android.py`). 2단계에는 작업공간 기본값이 쓰는 상수만 있어요.

use std::sync::OnceLock;

pub const ANDROID_API: &str = "35";

/// 기본 AVD 이름. `qakit.yml`에 `emulator:`가 없을 때 써요.
pub const ANDROID_AVD: &str = "qakit";

/// 이 맥의 CPU에 맞는 ABI. 파이썬처럼 실행 중인 CPU(`uname -m`)로 정해서 Rosetta에서는 x86_64예요.
pub fn android_abi() -> &'static str {
    if machine() == "arm64" {
        "arm64-v8a"
    } else {
        "x86_64"
    }
}

/// `android setup`의 기본 시스템 이미지.
pub fn android_image() -> &'static str {
    static IMAGE: OnceLock<String> = OnceLock::new();
    IMAGE.get_or_init(|| {
        format!(
            "system-images;android-{ANDROID_API};google_apis;{}",
            android_abi()
        )
    })
}

fn machine() -> String {
    // SAFETY: uname은 넘긴 구조체만 채워요.
    unsafe {
        let mut name: libc::utsname = std::mem::zeroed();
        if libc::uname(&mut name) != 0 {
            return String::new();
        }
        std::ffi::CStr::from_ptr(name.machine.as_ptr())
            .to_string_lossy()
            .into_owned()
    }
}
