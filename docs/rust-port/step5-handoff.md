# qakit Rust 이식: 5단계 이어 하기

5단계(저장 · do · MCP · AI · 업데이트)를 하다 멈춘 자리예요. 이 파일과 `docs/rust-port/step5/`는 이어서 작업하려고 둔 메모예요. PR을 머지하기 전에 지워요.

- 브랜치: `feature/rust-port` (PR 하나로 develop에 올려요)
- 테크 스펙: `~/second-brain/work/personal/projects/ios-qa-kit/01_brief/01_rust-port/tech-spec.md` (4단계까지 반영됨)
- 아티팩트: https://claude.ai/artifact/MkNdbNegMVdAKpNCbFaN3L (지금 버전 `1797488560-2eed`)

## 단계별 상태

| 단계 | 내용 | 상태 |
|---|---|---|
| 1 | 툴체인과 gpui 위험 확인 | 완료 (`f7b8fe6`) |
| 2 | CLI 기반과 비교 장치 | 완료 (`208ebc3`) |
| 3 | 도구 모듈 · 기기 · 안드로이드 · 슬림 | 완료 (`adfa0b2`) |
| 4 | 빌드 · 설정 · 결과 · 실행 · 벤치 | 완료 (`02bb1e2` · `3622175` · `88dd422`). 실기기 USB(usbmuxd) 항목만 확인 전 |
| 5 | 저장 · do · MCP · AI · 업데이트 (R8, R9) | **구현 · 검사 끝남**. 테크 스펙 최신화 · 정리만 남음 (아래) |
| 6 | 화면용 core API | 시작 전 |
| 7 | gpui 앱 셸 | 시작 전 |
| 8 | 시나리오 · 편집기 · 결과 · 커버리지 화면 | 시작 전 |
| 9 | 실시간 · AI 화면 | 시작 전 |
| 10 | 전환과 삭제 | 시작 전 |
| 11 | 문서와 통합 확인 | 시작 전 |

## 5단계 완료 조건 (스펙 원문)

- `cargo test --workspace --test golden_mcp` 종료 코드 0
- Claude Code에서 `qakit mcp serve`로 도구 하나 호출 성공
- 체크리스트
  - [x] 검사 먼저: MCP initialize · tools/list · tools/call, `do save`, `update --check` 골든이 실패 (구현 전 84/84 다름, 종료 코드 101)
  - [x] JSON-RPC와 버전 협상, 도구 목록 수 확인 (mcp-protocol · mcp-tools-direct · mcp-release 골든)
  - [x] AI 자식 프로세스와 stream-json 읽기 (`AiRun` 단위 테스트 4개), 자기 하위 명령을 지금 바이너리로 띄우기 (mcp-device 골든의 `kit`)

## 한 것

### 1. 검사 먼저 (끝남)

- `tests/cases/mcp.json`: 케이스 84개. `docs/rust-port/step5/gen_mcp_cases.py`로 만들어요(`python3 docs/rust-port/step5/gen_mcp_cases.py tests/cases/mcp.json`).
- `crates/qakit-cli/tests/golden_mcp.rs`: 골든 비교 장치예요. golden_run에 없던 키를 받아요.
  - `stdin`, `more`(같은 임시 폴더에서 이어 돌리기), `env`의 `{TMP}`
  - `kit`: 임시 도구 폴더예요. 파이썬은 `bin/qakit` 사본을, Rust는 `bin/qakit-rs` 사본만 둬요. Rust가 하위 명령을 지금 바이너리로 띄우는지 이걸로 봐요(D-16, R9).
  - `kit_git`: 진짜 git으로 원격과의 관계를 만들어요. 커밋 시각은 고정해요.
  - `links`, `list_dir`, `list_links`, `fake_tools`(가짜 claude · codex), `path_first`
- `tests/golden/py_dump.py`: `call_mcp`(MCP · AI · do 함수 비교용)를 더했어요.
- `scripts/record-golden.sh`: `--test golden_mcp`를 더했어요.
- 파이썬으로 골든 84개를 기록했어요(`tests/golden/mcp/`).
- 구현 전에 Rust로 돌리면 84/84 다름, 종료 코드 101이었어요. 체크리스트 1번의 실패 근거예요.

### 2. 구현 (끝남)

| 파일 | 내용 |
|---|---|
| `crates/qakit-core/src/save.rs` | save · restore · history · install-skill · serve · do · `flow_text` · `build_scenario_text` · `touch_mark` |
| `crates/qakit-core/src/update.rs` | `qakit update [--check]` |
| `crates/qakit-core/src/mcp.rs` | 순수 함수(`mcp_yaml` · `find_element` · `screen_rows` · `screen_diff` · `failure_code` · `qakit_child_args` …), `FrameRing`, `McpSession`(하위 명령은 `current_exe`), `mcp_loop`, `cmd_mcp`, `mcp_install` |
| `crates/qakit-core/src/ai.rs` | `ai_engines` · `ai_prompt` · `ai_scenario_prompt` · `ai_workspace_context` · `ai_command` · `ai_cwd` · `ai_events` · `ai_session_info` · `ai_session_context` · `ai_sessions`, **`AiRun`**(자식 프로세스 · stream-json · report.md/chat.md · meta.json · 시간 한도, 끝날 때 `on_end`) |
| `crates/qakit-core/src/ui_data.rs` | `ui_history` · `ui_scenarios` (앞당겨 옮김) |
| `crates/qakit-core/src/mcp_text.rs` | 파이썬 고정 글. `lib.rs`에 넣었고 `cargo fmt`가 `AI_SOURCE_DENY`를 여러 줄로 바꿨어요. 다시 만들면 `cargo fmt`를 함께 돌려요 |
| `crates/qakit-cli/src/main.rs` · `golden.rs` | `cmd_mcp` 연결, py_dump `call_mcp` 함수들 |
| `crates/qakit-cli/tests/golden_mcp.rs` | 맥마다 다른 임시 폴더 앞부분(`/var/folders/…/T/`)을 `<SYSTMP>/`로 바꾸는 규칙. 300자에서 잘린 요약 속 경로는 `<TMP>`로 못 바꿔서, 다른 맥에서 mcp-device가 달랐어요. 골든도 같은 규칙으로 고쳤어요 |

### 3. 검사 결과 (이 맥, rustup 1.100.1)

- `cargo test -p qakit-core -p qakit-cli`: 골든 base · device · run · mcp(84/84)와 단위 테스트 모두 종료 코드 0
- `cargo clippy -p qakit-core -p qakit-cli --all-targets -- -D warnings`, `cargo fmt --all --check`: 통과
- `python3 -m unittest discover -s tests`: 146개 통과. `git status lib bin Tools`: 바뀐 것 없음
- `qakit-app`(gpui)은 qakit-core에 의존하지 않아 이번 변경과 무관해서 `--workspace`로 빌드하지 않았어요 (디스크가 거의 차 있었음)
- 완료 조건 2: ios-run 테스트 작업공간 임시 사본에 `claude -p --mcp-config`(command `target/release/qakit`, `QAKIT_FALLBACK_FORBID=1`)로 연결 → qakit `connected`, `list_scenarios` 호출 · 결과 받음 (rtk-sample은 이 맥에 없었어요)
- 릴리스 CLI 크기: 5.9MB (`target/release/qakit`, 6,194,176바이트)

## 남은 일 (순서대로)

1. 테크 스펙 최신화 (second-brain — 이 맥에 없어서 못 했어요)
   - 5단계 체크리스트에 위 근거를 적어요.
   - 결정을 더해요.
     - D-39: 하위 명령은 `current_exe`로 띄워요. 등록하는 명령(.mcp.json · AI mcp 설정 · install-skill 링크)은 `kit_dir/bin/qakit`이에요.
     - `ui_scenarios`를 앞당겨 옮겼어요.
     - AiRun core API를 둬요 (채팅 큐 · pending은 7단계 UI).
     - `show`는 7단계로 미뤄요.
     - 골든 장치 키를 더했어요 (+ `<SYSTMP>` 규칙).
     - mcp_text를 생성해 둬요.
   - 구현 기록의 그림 · 파일 표, 진행 기록, 버전 히스토리를 고쳐요.
   - build-all을 돌리고 아티팩트를 고쳐요(base `1797488560-2eed`).
2. PR #131 설명의 진행 표를 고쳐요 (5단계 완료).
3. 이 파일과 `docs/rust-port/step5/`를 정리해요(생성 스크립트를 남길지 정하기).
4. 6단계(화면용 core API)로 가요.

## 주의

- golden_mcp의 `kit`은 진짜 도구 폴더의 항목을 링크로 이어요. 임시 도구 폴더에 파일을 쓸 때는 링크가 아닌지 봐요. `.gitignore`가 링크였을 때 `kit_git`이 진짜 저장소 `.gitignore`를 덮어쓴 적이 있어요. 지금은 `.gitignore` · `NOTES.txt`를 링크에서 빼서 막았어요.
- `docs/01_rust-port/`(커밋 안 된 스펙 사본)는 이 PR에 넣지 않았어요.
- 파이썬 `lib/qakit`은 10단계까지 기준이라 고치지 않아요.
