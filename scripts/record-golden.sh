#!/usr/bin/env bash
# 파이썬 qakit의 출력을 골든(tests/golden/<묶음>/)으로 다시 기록한다. Rust 이식 중에만 쓰고 10단계에서 지운다.
# 케이스는 tests/cases/<묶음>.json. 비교는 cargo test --workspace --test golden_base --test golden_device --test golden_run --test golden_mcp.
set -euo pipefail
cd "$(dirname "$0")/.."
QAKIT_GOLDEN_RECORD=1 cargo test -q -p qakit-cli --test golden_base --test golden_device --test golden_run --test golden_mcp -- --nocapture
