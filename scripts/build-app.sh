#!/usr/bin/env bash
# 맥 앱(QA Kit.app) 만들기: gpui 앱(crates/qakit-app) + 도구 폴더(Contents/Resources/kit). DMG는 scripts/build-dmg.sh.
#
#   scripts/build-app.sh            # dist/QA Kit.app
#   scripts/build-app.sh --open     # 만든 뒤 켜기
#
# 앱과 번들 안 qakit은 인텔 · 애플 실리콘 universal이에요(D-13). 번들 안 qakit은 커밋한 bin/qakit을 쓰고, 지금 소스와
# 다르면(scripts/build-cli.sh --check) 먼저 다시 빌드해요.
# 도구 폴더에는 git이 다루는 파일 중 실행에 필요한 것만 넣어요(테스트 · 문서 · 빌드 결과 제외). 앱 안 도구 폴더는 읽기 전용으로
# 쓰이고 빌드 결과는 ~/Library/Application Support/qakit에 쌓여요(D1).
# 개발 중에는 앱을 다시 만들지 않고 저장소를 바로 쓰게 할 수 있어요: QAKIT_KIT=$PWD "dist/QA Kit.app/Contents/MacOS/QAKit"
set -euo pipefail
cd "$(dirname "$0")/.."

OPEN=0
[ "${1:-}" = "--open" ] && OPEN=1
VERSION="$(cat VERSION)"
APP="dist/QA Kit.app"
BIN="$APP/Contents/MacOS/QAKit"
KIT="$APP/Contents/Resources/kit"

scripts/build-cli.sh --check >/dev/null 2>&1 || scripts/build-cli.sh >/dev/null

# 바이너리 안 소스 경로(패닉 위치)에 이 맥의 홈 폴더 · 사용자 이름이 남지 않게 바꿔 적어요. 여럿이 맞으면 뒤의 것이 이겨요.
CARGO_DIR="${CARGO_HOME:-$HOME/.cargo}"
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/home --remap-path-prefix=$CARGO_DIR=/cargo --remap-path-prefix=$PWD=/qakit"
# gpui가 Metal 셰이더를 빌드할 때 빌드 폴더 경로(OUT_DIR)가 바이너리에 남아서, 앱은 홈 밖 빌드 폴더에서 빌드해요.
DIST_TARGET="${QAKIT_DIST_TARGET:-/tmp/qakit-dist-target}"
for target in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --locked --quiet --profile dist -p qakit-app --bin qakit-app --target "$target" --target-dir "$DIST_TARGET"
done

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$KIT"
lipo -create -output "$BIN" "$DIST_TARGET/aarch64-apple-darwin/dist/qakit-app" "$DIST_TARGET/x86_64-apple-darwin/dist/qakit-app"

sed "s/__VERSION__/$VERSION/g" App/Info.plist > "$APP/Contents/Info.plist"
cp App/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
printf 'APPL????' > "$APP/Contents/PkgInfo"

# git에 있거나 새로 만든(무시되지 않는) 파일 중 지금 있는 것
git ls-files -z -co --exclude-standard -- bin ScenarioRunner AndroidRunner AutoID Sources Tools skills templates \
    scripts/build-autoid.sh VERSION Package.swift \
  | while IFS= read -r -d '' f; do [ -f "$f" ] && printf '%s\0' "$f"; done \
  | rsync -a --from0 --files-from=- . "$KIT/"

# 서명은 안쪽부터(D-17): 번들 안 qakit을 hardened runtime으로 먼저 서명하고 앱을 서명해요. 앱 서명은 안쪽 실행 파일을
# 다시 서명하지 않아서(--deep 없이), 공증이 보는 안쪽 qakit의 runtime 플래그가 그대로 남아요.
# QAKIT_SIGN_ID(예: "Developer ID Application: 이름 (팀ID)")가 있으면 그것으로 + 시각 도장(공증 조건),
# 없으면 ad-hoc (받은 사람이 처음 열 때 한 번 허용해야 해요 — docs/web-ui.md "맥 앱", 11단계에서 문서 정리)
if [ -n "${QAKIT_SIGN_ID:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$QAKIT_SIGN_ID" "$KIT/bin/qakit"
  codesign --force --options runtime --timestamp --sign "$QAKIT_SIGN_ID" "$APP"
else
  codesign --force --options runtime --sign - "$KIT/bin/qakit" 2>/dev/null
  codesign --force --sign - "$APP" 2>/dev/null
fi
codesign --verify --strict "$KIT/bin/qakit"
codesign --verify --strict --deep "$APP"
echo "✅ $APP ($VERSION, $(du -sh "$APP" | cut -f1))"
[ "$OPEN" = 1 ] && open "$APP"
exit 0
