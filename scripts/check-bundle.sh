#!/usr/bin/env bash
# 만든 앱 번들 · DMG 확인 (CI mac-app과 같은 검사, 로컬에서도 돌려요).
#
#   scripts/build-dmg.sh && scripts/check-bundle.sh
set -euo pipefail
cd "$(dirname "$0")/.."

APP="dist/QA Kit.app"
KIT="$APP/Contents/Resources/kit"
fail() { echo "❌ $*" >&2; exit 1; }

# 앱과 번들 안 qakit 모두 인텔 · 애플 실리콘 (D-13)
for bin in "$APP/Contents/MacOS/QAKit" "$KIT/bin/qakit"; do
  archs="$(lipo -archs "$bin" 2>/dev/null || true)"
  if [[ " $archs " == *" x86_64 "* && " $archs " == *" arm64 "* ]]; then
    echo "✓ universal: ${bin#"$APP/"} ($archs)"
  else
    fail "Mach-O universal이 아닙니다: $bin (${archs:-Mach-O 아님})"
  fi
done

# 바이너리에 만든 맥의 홈 폴더 · 사용자 이름이 남지 않음 (build-cli.sh · build-app.sh의 --remap-path-prefix)
for bin in "$APP/Contents/MacOS/QAKit" "$KIT/bin/qakit"; do
  [ "$(strings -a "$bin" | grep -c '/Users/' || true)" = 0 ] || fail "바이너리 안에 /Users/ 경로가 남았습니다: $bin"
done
echo "✓ 바이너리 안 /Users/ 경로 0개"

# 파이썬 · 웹 화면이 남아 있지 않음 (D-19)
py="$(find "$APP" -name '*.py' -o -name '__pycache__' | wc -l | tr -d ' ')"
[ "$py" = 0 ] || fail "번들 안 .py · __pycache__ ${py}개"
echo "✓ 번들 안 .py 0개"
[ ! -e "$KIT/ui/dist" ] || fail "번들 안에 웹 화면(ui/dist)이 남았습니다"
[ ! -e "$KIT/lib/qakit" ] || fail "번들 안에 파이썬 lib/qakit이 남았습니다"

plutil -lint "$APP/Contents/Info.plist" >/dev/null
test -f "$APP/Contents/Resources/AppIcon.icns" || fail "아이콘 없음"
test -f "$KIT/VERSION" || fail "kit/VERSION 없음"
"$KIT/bin/qakit" --version
# 안쪽(번들 안 qakit)부터 서명이 맞는지 (D-17)
codesign --verify --strict "$KIT/bin/qakit"
# (grep -q가 먼저 끝나면 pipefail에 걸려서, 출력을 먼저 받아 봐요)
sig="$(codesign -dv "$KIT/bin/qakit" 2>&1)"
[[ "$sig" == *"flags="*"runtime"* ]] || fail "번들 안 qakit에 hardened runtime이 없습니다"
codesign --verify --strict --deep "$APP"
echo "✓ 서명"
DMG="dist/QA-Kit-$(cat VERSION).dmg"
[ ! -e "$DMG" ] || { hdiutil verify -quiet "$DMG" && echo "✓ $DMG"; }
echo "✅ 번들 확인 끝"
