#!/bin/sh
# qakit 바이너리의 소스 해시 (D-21). bin/qakit은 빌드할 때 이 값을 안에 넣고(crates/qakit-cli/build.rs),
# CI는 `QAKIT_SOURCE_HASH=print bin/qakit`이 지금 소스의 이 값과 같은지 봐요 — 소스만 고치고 bin/qakit을
# 다시 빌드하지 않으면(scripts/build-cli.sh) 실패해요. 바이너리 바이트가 아니라 소스를 비교해서 맥마다 빌드 결과가 달라도 같아요.
#
# 대상: qakit에 들어가는 qakit-core · qakit-cli 소스와 Cargo 설정 (앱 · 테스트 · 가짜 도구는 빼요).
set -eu
cd "$(dirname "$0")/.."
list=$(git ls-files -co --exclude-standard -- \
    Cargo.toml Cargo.lock rust-toolchain.toml .cargo/config.toml \
    crates/qakit-core/Cargo.toml crates/qakit-core/src \
    crates/qakit-cli/Cargo.toml crates/qakit-cli/build.rs crates/qakit-cli/src \
  | grep -v '^crates/qakit-cli/src/bin/' | LC_ALL=C sort -u \
  | while IFS= read -r f; do if [ -f "$f" ]; then printf '%s\n' "$f"; fi; done)
hashes=$(printf '%s\n' "$list" | git hash-object --stdin-paths)
printf '%s\n%s\n' "$list" "$hashes" | shasum -a 256 | cut -c1-16
