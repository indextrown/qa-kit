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
| 5 | 저장 · do · MCP · AI · 업데이트 (R8, R9) | **진행 중** (아래) |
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
  - [ ] 검사 먼저: MCP initialize · tools/list · tools/call, `do save`, `update --check` 골든이 실패
  - [ ] JSON-RPC와 버전 협상, 도구 목록 수 확인
  - [ ] AI 자식 프로세스와 stream-json 읽기, 자기 하위 명령을 지금 바이너리로 띄우기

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

### 2. 구현 (일부)

| 파일 | 내용 | 골든 |
|---|---|---|
| `crates/qakit-core/src/save.rs` | save · restore · history · install-skill · serve · do(기록 · restore · steps · save) · `flow_text` · `build_scenario_text` · `touch_mark` | do-* · save* · history* · restore* · install-skill* · serve-* 통과 |
| `crates/qakit-core/src/update.rs` | `qakit update [--check]` | update-* 10개 통과 |
| `crates/qakit-core/src/build.rs` | `kit_version` 캐시를 버리는 `forget_kit_version()` (update가 받은 뒤 다시 읽음) | |
| `crates/qakit-core/src/base.rs` | `set_info_to_stderr()`: MCP 모드에서 안내 문구를 stderr로 | |
| `crates/qakit-core/src/mcp_text.rs` | 파이썬 고정 글(MCP_INSTRUCTIONS · MCP_GUIDE · 도구 목록 JSON · AI_CHAT_SYSTEM · AI_SOURCE_GUIDE · AI_SOURCE_DENY · FAILURE_CODES). `docs/rust-port/step5/gen_mcp_text.py`로 만들어요. **아직 `lib.rs`에 넣지 않았어요** | |
| `crates/qakit-cli/src/main.rs` | `run_command_step5`: save · restore · history · install-skill · serve · do · update 연결 | |

지금 `cargo test -p qakit-cli --test golden_mcp` 결과는 **31/84 다름**이에요. 다른 31개는 모두 아직 안 옮긴 MCP · AI · 함수 비교 케이스예요.

- mcp-*: protocol · tools-direct · release · device, install-* 7개
- fn-*: ai-command · ai-command-tools · ai-events · ai-prompts · ai-context(+android) · ai-sessions(+none) · ai-engines(+none, logged-out) · mcp-yaml · flow-text · gesture · find-element · screen-diff · failure-code · child-args(+slim) · scenario-text

기존 골든(base · device · run)과 `cargo test --workspace --lib`은 종료 코드 0이에요.

## 남은 일 (순서대로)

1. **`mcp.rs`** (`lib/qakit/85_mcp_ai.py`)
   - `mcp_text.rs`를 `lib.rs`에 넣어요.
   - 순수 함수: `mcp_scalar`, `mcp_yaml`, `tap_condition`, `gesture_step`, `mcp_tools(direct)`(direct면 tap 설명 · `via` 속성, long_press · drag 설명, `tap_point` 도구 추가), `DIRECT_TYPES`(results.rs의 `dump_type`을 pub으로), `_ancestors`, `_describe`, `covered_by`, `find_element`(인덱스를 돌려줌), `screen_rows`, `screen_diff`, `rows_same`, `failure_code`, `filter_rows`, `qakit_child_args`, `McpSession::center`
   - `FrameRing`(simscreen 장면 30초 보관 · `--encode`로 mp4 · `changed_since` · `wait_change`)
   - `McpSession`: udid 찾기, `session_dir`(meta.json), `now`, `log`, `qakit()`는 **`current_exe`로** 띄우고 stdout+stderr를 따로 모아 이어 붙여요(시간 넘으면 124). `serve_direct`, `dump_text`, `check_now`, `do`/`do_direct`, `read_rows`, `recent_rows`, `after_screen`, `field_check`, `screen`, `shot`, `parsed_screen`, 직접 터치(`direct_tap` · `direct_gesture` · `write_touch`), `call`(실패에 오류 코드 붙이기), `_call`(도구마다)
   - 인자가 빠지면 `인자가 빠짐: 'target'`이에요. 이때는 오류 코드를 붙이지 않아요(파이썬은 KeyError가 `call` 밖으로 나가요).
   - `cmd_mcp`: install이면 `mcp_install`. 아니면 `set_info_to_stderr(true)` → 세션 → `mcp_loop`(JSON-RPC: initialize · ping · tools/list · tools/call, 알림은 무시, parse error −32700, 없는 메서드 −32601, 예외 −32603) → 끝나면 ring 멈춤
   - `mcp_install`: 등록 경로는 `kit_dir()/bin/qakit`. codex 안내의 `command = …`는 `json.dumps` 기본값(ensure_ascii=True)이에요.
2. **`ai.rs`**: `ai_engines`, `ai_prompt`, `ai_scenario_prompt`, `ai_workspace_context`, `AI_MODELS` · `AI_EFFORTS`, `ai_command`(등록 경로는 `kit_dir()/bin/qakit`), `ai_cwd`, `ai_events`, `ai_session_info`(fromisoformat 차이 → seconds), `ai_session_context`, `ai_sessions`
   - **AiRun**(86_ui_server의 `ai_spawn` 읽기 부분): 자식 프로세스 띄우기, stream-json 줄을 가려서 agent.jsonl에 쓰기, `ai_events`로 사건 모으기, 끝나면 report.md와 meta.json(ended · code · cost · turns_used), 시간 한도로 멈추기. 파이썬에 따로 떼어 볼 함수가 없어서 Rust 테스트(가짜 claude가 stream-json 출력)로 확인해요. 채팅 큐 · pending은 7단계 UI에서 해요.
3. **`ui_data.rs`에 `ui_scenarios`** (`80_ui_data.py`, `ui_history` 포함). list_scenarios와 ai_workspace_context가 써요(D-28처럼 앞당겨 옮김).
4. **CLI · golden.rs 연결**: `cmd_mcp`를 `run_command_step5`에 넣어요. `golden.rs`의 call에 py_dump `call_mcp`와 같은 함수들을 더해요. 출력 모양은 py_dump의 `out()`(indent=1)과 같아요. 튜플은 리스트예요. `ai_command`는 임시 폴더(`<TMP>/tmp/…`)를 만들어 써요.
5. `cargo test --workspace --test golden_mcp` 종료 코드 0까지 맞춰요. 같은 검사가 두 번 넘게 실패하면 멈추고 원인을 다시 봐요.
6. 함께 돌려요.
   - 다른 골든, `cargo test --workspace`
   - `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all --check`
   - `python3 -m unittest discover -s tests`
   - `git status lib bin Tools`(바뀌면 안 돼요)
7. 완료 조건 2: rtk-sample 작업공간의 임시 사본에 `claude -p --mcp-config`(command는 `target/release/qakit`)를 연결해 `get_testing_guide`나 `list_scenarios`를 한 번 불러요.
8. CLI 크기를 재고, 커밋해요(ios-qa-kit 커밋에는 `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`).
9. 테크 스펙 최신화(second-brain)
   - 5단계 체크리스트에 근거를 적어요.
   - 결정을 더해요.
     - D-39: 하위 명령은 `current_exe`로 띄워요. 등록하는 명령(.mcp.json · AI mcp 설정 · install-skill 링크)은 `kit_dir/bin/qakit`이에요.
     - `ui_scenarios`를 앞당겨 옮겼어요.
     - AiRun core API를 둬요.
     - `show`는 7단계로 미뤄요.
     - 골든 장치 키를 더했어요.
     - mcp_text를 생성해 둬요.
   - 구현 기록의 그림 · 파일 표, 진행 기록, 버전 히스토리를 고쳐요.
   - build-all을 돌리고 아티팩트를 고쳐요(base `1797488560-2eed`).
10. 이 파일과 `docs/rust-port/step5/`를 정리해요(생성 스크립트를 남길지 정하기).

## 주의

- golden_mcp의 `kit`은 진짜 도구 폴더의 항목을 링크로 이어요. 임시 도구 폴더에 파일을 쓸 때는 링크가 아닌지 봐요. `.gitignore`가 링크였을 때 `kit_git`이 진짜 저장소 `.gitignore`를 덮어쓴 적이 있어요. 지금은 `.gitignore` · `NOTES.txt`를 링크에서 빼서 막았어요.
- `docs/01_rust-port/`(커밋 안 된 스펙 사본)는 이 PR에 넣지 않았어요.
- 파이썬 `lib/qakit`은 10단계까지 기준이라 고치지 않아요.
