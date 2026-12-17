#!/usr/bin/env bash
# 골든(tests/golden/<묶음>/)을 지금 qakit 출력으로 다시 기록해요. 골든은 처음에 파이썬 qakit으로 기록했고(D-3),
# 10단계에서 파이썬을 지운 뒤로는 Rust가 기준이에요. 출력을 일부러 바꿨을 때만 쓰고, 바뀐 골든은 git diff로 하나씩 봐요.
#
#   scripts/record-golden.sh                      # 다섯 묶음 모두
#   QAKIT_GOLDEN_ONLY=help-run scripts/record-golden.sh   # 이름에 이 글자가 든 케이스만
#
# 케이스는 tests/cases/<묶음>.json. 비교는 cargo test --workspace.
set -euo pipefail
cd "$(dirname "$0")/.."
QAKIT_GOLDEN_RECORD=1 cargo test -q -p qakit-cli \
  --test golden_base --test golden_device --test golden_run --test golden_mcp --test ui_api -- --nocapture
git status --short tests/golden
