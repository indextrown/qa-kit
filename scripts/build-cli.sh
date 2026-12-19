#!/usr/bin/env bash
# qakit CLI를 인텔 · 애플 실리콘 universal로 빌드해 bin/qakit에 둬요 (D-21). bin/qakit은 커밋해요 —
# 저장소를 받아 `bin/qakit install-skill`만 하면 Rust 없이 바로 써요.
#
#   scripts/build-cli.sh            # bin/qakit 다시 만들기 (소스를 고쳤으면 커밋 전에)
#   scripts/build-cli.sh --check    # bin/qakit이 universal이고 지금 소스로 빌드됐는지만 봐요 (CI)
#
# 같은 소스라도 맥마다 바이트가 달라서, 바이너리가 아니라 안에 넣은 소스 해시(scripts/source-hash.sh)를 견줘요.
set -euo pipefail
cd "$(dirname "$0")/.."

OUT=bin/qakit

check() {
  local archs want got
  archs="$(lipo -archs "$OUT" 2>/dev/null || true)"
  [[ " $archs " == *" x86_64 "* && " $archs " == *" arm64 "* ]] \
    || { echo "❌ ${OUT}이 universal(x86_64 + arm64)이 아닙니다: ${archs:-Mach-O 아님}" >&2; return 1; }
  if [ "$(strings -a "$OUT" | grep -c '/Users/' || true)" != 0 ]; then
    echo "❌ ${OUT} 안에 /Users/ 경로가 남았습니다 (홈 폴더 · 사용자 이름) — scripts/build-cli.sh로 다시 빌드하세요" >&2
    return 1
  fi
  want="$(scripts/source-hash.sh)"
  got="$(QAKIT_SOURCE_HASH=print "$OUT" 2>/dev/null || true)"
  [ "$got" = "$want" ] \
    || { echo "❌ ${OUT}이 지금 소스로 빌드되지 않았습니다 (안: ${got:-없음}, 소스: $want) — scripts/build-cli.sh를 돌리고 커밋하세요" >&2; return 1; }
  echo "✅ $OUT ($archs, 소스 해시 $want)"
}

if [ "${1:-}" = "--check" ]; then
  check
  exit
fi

# 바이너리 안 소스 경로(패닉 위치)에 이 맥의 홈 폴더 · 사용자 이름이 남지 않게 바꿔 적어요. 여럿이 맞으면 뒤의 것이 이겨요.
CARGO_DIR="${CARGO_HOME:-$HOME/.cargo}"
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/home --remap-path-prefix=$CARGO_DIR=/cargo --remap-path-prefix=$PWD=/qakit"
for target in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --locked --profile dist -p qakit-cli --bin qakit --target "$target"
done
mkdir -p bin
lipo -create -output "$OUT.tmp" target/aarch64-apple-darwin/dist/qakit target/x86_64-apple-darwin/dist/qakit
# 링커가 넣은 ad-hoc 서명은 lipo 뒤에도 남지만, 한 번 더 서명해 두면 universal 전체가 검사를 통과해요.
codesign --force --sign - "$OUT.tmp" 2>/dev/null
mv -f "$OUT.tmp" "$OUT"
check
echo "   $(du -h "$OUT" | cut -f1)"
