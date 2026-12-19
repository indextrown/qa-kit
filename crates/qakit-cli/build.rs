//! 소스 해시를 qakit 바이너리에 넣어요 (D-21, `scripts/source-hash.sh`).
//! `QAKIT_SOURCE_HASH=print qakit`이 이 값을 내고, CI가 지금 소스의 해시와 견줘 커밋한 `bin/qakit`이 낡았는지 봐요.

use std::path::Path;
use std::process::Command;

fn main() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../..");
    let script = root.join("scripts/source-hash.sh");
    let hash = Command::new("sh")
        .arg(&script)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=QAKIT_SOURCE_HASH={hash}");
    for rel in [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
        "scripts/source-hash.sh",
        "crates/qakit-core/Cargo.toml",
        "crates/qakit-core/src",
        "crates/qakit-cli/Cargo.toml",
        "crates/qakit-cli/build.rs",
        "crates/qakit-cli/src",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(rel).display());
    }
}
