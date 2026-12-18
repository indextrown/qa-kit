# qakit Rust 이식: 이어 하기

11단계(문서와 통합 확인)까지 한 자리예요. 이 파일은 이어서 작업하려고 둔 메모예요. PR을 머지하기 전에 지워요. (`step5/` · `step6/`의 생성 스크립트는 파이썬이라 10단계에서 지웠어요.)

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
| 5 | 저장 · do · MCP · AI · 업데이트 (R8, R9) | 완료 (`af7a926`). 테크 스펙 최신화만 남음 (아래) |
| 6 | 화면용 core API | 완료 (`1353499`). 실기 라이브 화면 확인 · 테크 스펙만 남음 (아래) |
| 7 | gpui 앱 셸 | 완료 (`8a06715` 외). 설정 세 탭 눈 확인 · 실제 `.app` 확인만 남음 (아래) |
| 8 | 시나리오 · 편집기 · 결과 · 커버리지 화면 | 완료 (`6dda8f0`). 실행 · 멈춤 · 저장 충돌을 손으로 눌러 보는 확인만 남음 (아래) |
| 9 | 실시간 · AI 화면 | 완료 (`548496f` · 사이드바 `bf4ff09`). 누르는 동작 눈 확인만 남음 (아래) |
| 10 | 전환과 삭제 | 완료 (`30101fc`). CI는 push 뒤 처음 돌아요 (아래) |
| 11 | 문서와 통합 확인 (+ 앱 구조: 시나리오 중심) | 완료 (이 커밋). 시범 앱 `qakit run` · 다른 맥 clone · DMG 앱 눈 확인 · release dry-run은 남음 (아래) |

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
- `qakit-app`(gpui)은 그때 qakit-core에 의존하지 않아 `--workspace`로 빌드하지 않았어요 (디스크가 거의 차 있었음)
- 완료 조건 2: ios-run 테스트 작업공간 임시 사본에 `claude -p --mcp-config`(command `target/release/qakit`, `QAKIT_FALLBACK_FORBID=1`)로 연결 → qakit `connected`, `list_scenarios` 호출 · 결과 받음 (rtk-sample은 이 맥에 없었어요)
- 릴리스 CLI 크기: 5.9MB (`target/release/qakit`, 6,194,176바이트)

## 6단계 (화면용 core API)

### 완료 조건 (스펙 원문)

- `cargo test -p qakit-core --test ui_api` 종료 코드 0 → **0**
- 같은 작업공간에서 Rust 함수 결과 = 지금 `/api/*` JSON → 골든 9개 케이스(요청 104개) 모두 같음
- 체크리스트
  - [x] 검사 먼저: `/api/runs` · `/api/scenarios` · `/api/coverage` · `/api/src/check` 등 골든을 기록하고 Rust 비교가 실패 (구현 전 9/9 다름, 종료 코드 101)
  - [x] `jobs`: 실행 · do 자식과 상태 채널, 창 닫기 · 앱 신호 시 자식 정리(D-24)
  - [x] `live`: simscreen 줄기, `screenrecord` H.264 줄기(3단계 `h264_nals`), 보는 쪽 없이 30초면 멈춤 — 가짜 프로세스 단위 테스트. **실제 시뮬레이터 · 에뮬레이터로는 아직 확인 안 함** (켜진 기기가 없었어요)
  - [x] masker와 저장 충돌 해시 (`src-save-hash` · `steps-and-drafts` 골든, jobs 테스트의 가림)

### 검사 장치

- `tests/golden/py_ui.py`: 가짜 도구 · 임시 HOME으로 파이썬 `qakit ui --no-open`을 띄워 토큰 URL로 요청을 다시 보내고 `[{status, body}]`를 남겨요.
- `docs/rust-port/step6/gen_ui_cases.py` → `tests/cases/ui_api.json` (케이스 9개). 골든은 `tests/golden/ui_api/`.
- `crates/qakit-core/tests/ui_api.rs` + `ui_api/adapter.rs`: 같은 요청을 프로세스 안에서 Rust 함수로 돌려요. 경로 → 함수 표는 **테스트에만** 있어요(D-8, 앱은 함수를 바로 불러요).
- 기록: `QAKIT_GOLDEN_RECORD=1 cargo test -p qakit-core --test ui_api` (`QAKIT_GOLDEN_ONLY=<케이스>`로 하나만).
- YAML 오류 케이스는 `title: "열림`(따옴표 안 닫힘)을 써요. `title: [`은 파이썬이 `string index out of range`를 내서 Rust 문구(D-32)와 달라 바꿨어요.

### 구현

| 파일 | 내용 |
|---|---|
| `src/ui_data.rs` | runs · run 상세 · 파일 · info · src 목록/읽기/검사/저장(충돌 해시) · ids · do-steps 편집/되돌리기 · taps · ai latest · 작업공간 목록/등록/열기 검사 · worktree 설정 · 초안 만들기/저장 |
| `src/jobs.rs` | `Jobs`: 시나리오 실행(프로세스 그룹, 줄 가림 · 5000줄, `JobEvent` 채널), 멈춤(SIGINT → 10초 뒤 SIGTERM), `qakit do`, 직접 터치, 초안 재생 · 게시, worktree 최신화, AI 시작 · 채팅(줄 5개 · 끼어들기 · 보고서 pending) · 멈춤 · 새 대화, `busy`, `shutdown`/`Drop`. `ui_udid` |
| `src/touch.rs` | 직접 터치 요청 읽기(`run_touch`의 좌표 · 시간 자르기) |
| `src/record.rs` | 녹화: iOS `simctl io recordVideo`(“Recording started” 8초 기다림), 안드로이드 `screenrecord` → pull |
| `src/live.rs` | `Live`(JPEG 줄기, 2% 바뀜 · fps · 실패 뒤 30초 쉼), `H264`(SPS · PPS · 마지막 IDR부터, 쉬면 기기 쪽 정리), `android_live_runner` · `android_h264_cmd` (D-33) |
| `src/base.rs` | `children::track_group`: 음수 pid로 올려 `kill_all`이 손자까지 끝내요 |
| `src/ai.rs` | `AiRun::push_event`, `parse_iso`를 crate 공개로 |

### 파이썬에서 찾은 버그

- `86_ui_server.py` `ai_start`의 대화 밖 경로는 `direct`를 정하기 전에 meta.json에 `"touch": "direct" if direct else …`를 써서 `UnboundLocalError`로 끝나요. Rust는 `direct`를 먼저 정해요. 파이썬은 기준이라 고치지 않았어요.

### 검사 결과 (이 맥)

- `cargo test --workspace`: 종료 코드 0 (골든 base · device · run · mcp · ui_api, jobs 3개, children_group 1개, 단위 38개)
- `children_group`은 `track_group` 대신 `track`으로 바꾸면 실패(손자 남음)하는 것을 확인했어요.
- clippy `-D warnings` · `cargo fmt --all --check` 통과, 파이썬 단위 테스트 146개 통과, `git status lib bin Tools` 바뀐 것 없음

## 7단계 (gpui 앱 셸)

### 완료 조건 (스펙 원문)

- `cargo test --workspace -p qakit-app shell` 종료 코드 0 → **0**
- 눈 확인: 런처에서 작업공간을 열면 사이드바가 있는 창, 메뉴 막대 · 설정 네 탭 · 업데이트 확인 동작, `qakit ui`로 앱 창 → 일부 확인 (아래)
- 체크리스트
  - [x] 검사 먼저: 최근 작업공간 10개 유지, 작업공간 경로로 창 찾기 단위 테스트가 실패 (구현 전 3/3 `todo!` 패닉, 종료 코드 101)
  - [x] 런처 · 최근 목록 · 작업공간 창 · 테마 · 앱 메뉴 · 로그인 셸 PATH
  - [x] 창 안 작업공간 바꾸기 · QA 브랜치 최신화와 설정
  - [x] 메뉴 막대(트레이 아이콘 유지) · 설정(화면 크기 · 환경 점검 · 명령줄 · 스킬)
  - [x] 업데이트와 `qakit ui` (앱 없으면 설치 안내, 종료 코드 1)

### 구현

| 파일 | 내용 |
|---|---|
| `qakit-app/src/main.rs` | 시작(로그인 PATH → 아이콘 자산 → gpui-component), 앱 메뉴 · 단축키 · 액션, `on_open_urls`(받은 대로 채널 → 120ms마다 열기), `on_reopen`, 창 닫힘 처리, ⌘Q 확인, `on_app_quit`(jobs 정리 · 받아 둔 업데이트 바꾸기), 테마 · 화면 크기(Theme `font_size` = 16 × 배율), 켤 때 환경 점검 |
| `shell.rs` | 순수 로직: 경로 정규화, 최근 10개, 창 목록(`Registry`), 창 제목, `file://` URL · 인자 경로 |
| `state.rs` | `~/.qakit/app.json` 설정(처음이면 Swift `recentWorkspaces`를 가져와요), 화면 크기 단계, 환경 점검 결과, `AppModel` 전역, 실행 중 문구 |
| `kit.rs` | 도구 폴더 · qakit · 버전 · 앱 번들, 로그인 셸 PATH(5초, Homebrew · `~/.local/bin` 더함), 자식 `qakit` 돌리기 |
| `launcher.rs` | 처음 화면: 최근 목록(Finder에서 보기 · 빼기), 폴더 열기, 새 버전 · 환경 점검 알림 |
| `workspace.rs` | 작업공간 창: 백그라운드로 읽기 → `ui_udid` → `Jobs`, 사이드바 3묶음 6화면(본문은 8 · 9단계 자리), 머리 줄(위치 · 실행 중 · 테마 · 문서), 작업공간 바꾸기 메뉴, QA 브랜치 창(기준 · 자동 방식 · 가져올 커밋 · 최신화), 닫기 확인(빨간 단추 · ⌘W) |
| `settings_view.rs` | 일반(화면 크기 · 테마 · 업데이트 · 메뉴 막대 · 닫기 확인 · 정보) · 명령줄 · 스킬(링크 상태, `install-skill`, 이 앱 연결 풀기) · 환경 점검(`doctor --system --json`) |
| `tray.rs` | `tray-icon` 제목 "QA" / "QA 실행 중", 열린 작업공간 · 실행 중 · 업데이트 · 열기 · 목록 · 설정 · 종료 |
| `updater.rs` | GitHub latest(curl) → DMG 받기 → hdiutil · ditto · 번들 ID · 버전 · codesign · 팀 확인 → 끝날 때 바꾸고 다시 켜기 |
| `spike.rs` | 1단계 실험. `qakit-app --synthetic` · `--spike <UDID>`로 띄워요 (Intel · macOS 13 확인용) |
| `qakit-core/src/app_open.rs` | `qakit ui`: 앱 찾기(`QAKIT_APP` · 도구 폴더를 품은 앱 · `dist` · /Applications · ~/Applications), 전역 옵션을 요청 파일(`~/.qakit/app-open/<sha1>.json`, 120초)로 넘기고 `open -a` |
| `qakit-core/src/base.rs` | `kit_dir`이 앱 번들 안 `Resources/kit`도 찾아요, `local_time` |
| `qakit-cli/tests/ui_cmd.rs` | 앱 없음 → 안내 · 1, 가짜 `open`으로 요청 파일 · 인자 확인 |

### 결정

- 실행 중인 앱에는 `open --args`가 안 가서 전역 옵션은 요청 파일로 넘겨요. 이미 열린 창이면 옵션을 버려요(처음 연 것 유지).
- gpui는 Dock 종료를 막을 수 없어요(applicationShouldTerminate 없음). ⌘Q · 메뉴 막대 종료만 물어요. Dock 종료는 `on_app_quit`에서 정리만 해요.
- `QuitMode::Explicit`: 마지막 작업공간 창을 닫으면 런처, 아무 창도 없고 메뉴 막대 아이콘도 끄면 앱을 꺼요.
- 화면 본문은 "이 화면은 N단계에서 옮깁니다" 자리만 둬요.

### 검사 결과 (이 맥)

- `cargo test --workspace -p qakit-app shell`: 0. `cargo test --workspace`: 0 (qakit-app 단위 10개 포함)
- clippy `--workspace --all-targets -D warnings` · `cargo fmt --all --check` 통과, 파이썬 단위 테스트 146개 통과
- 눈 확인 (임시 HOME, 창별 스크린샷):
  - 작업공간 창: 사이드바 3묶음 6화면, 고른 화면 강조와 위치 줄이 따라 바뀜, 아래쪽 기기(iPhone 17) · 브랜치 · 버전, 밝게 · 어둡게 테마
  - 런처(밝게): 최근 목록, 필수 도구 알림, 폴더 열기
  - 설정 환경 점검 탭: 켤 때 xcodegen이 없어 저절로 열리고 `doctor` 결과를 보임
  - 앱 메뉴(파일 · 편집 · 보기 · 윈도우 · 도움말)와 메뉴 막대 "QA"
  - 작업공간 경로로 켜면 요청 파일(`--no-slim`)을 읽어 지우고 최근 목록 · `workspaces.json`에 등록. 새 버전 확인 뒤 `updateLastChecked` 저장
  - 고친 것: 아래쪽 브랜치 단추 글자가 가운데로 쏠림, 런처 알림과 "최근 작업공간" 사이 간격
- **아직**: 설정 일반 · 명령줄 · 스킬 탭과 QA 브랜치 창(worktree 작업공간에서), 실제 `.app`에서 `qakit ui`, DMG 업데이트 실설치 (번들 만드는 스크립트는 10단계). 창 제목 줄은 시스템 모양을 따라가서 앱 테마를 밝게 해도 어두울 수 있어요

## 8단계 (시나리오 · 편집기 · 결과 · 커버리지 화면, R15 · R16 · R17)

### 완료 조건 (스펙 원문)

- `cargo test --workspace -p qakit-app screens` 종료 코드 0 → **0** (5개)
- 눈 확인: 웹 기능 목록의 시나리오 · 편집기 · 실행 기록 · 결과 상세 · 커버리지 항목이 시험 작업공간에서 동작 → 화면은 모두 확인, 누르는 동작은 일부 (아래)
- 체크리스트
  - [x] 검사 먼저: 시나리오 필터 · 불안정 판정 · 실행 필터 상태 단위 테스트가 실패 (구현 전 5/5 실패, 종료 코드 101)
  - [x] 시나리오 목록 · 실행 · 멈춤 · AI로 만들기
  - [x] 편집기: 문법 강조 · 검사 · ⌘S · 충돌 알림 · ID 찾기
  - [x] 실행 기록 · 결과 상세(영상은 기본 플레이어) · 커버리지와 AI QA로 보내기

### 구현

| 파일 | 내용 |
|---|---|
| `qakit-app/src/screens/model.rs` | 순수 로직(테스트 5개): 시나리오 줄 · 검색 · 묶음(첫 `-` 앞) · 태그 · 최근 결과 색 · 묶음 요약 · 종료 코드 문구, 실행 + AI 세션 합치기 · 필터 · 이름 검색, 단계별 시간, 새 시나리오 글 · `tags:` 읽기/쓰기, 커버리지 · 화면 거르기 · AI로 넘길 글 |
| `screens/mod.rs` | 화면 사이 이동 `Nav`, 공통 모양(머리 · 칸 · 배지 · 결과 배지 · 막대 · 고정폭 글), `lucide()` 아이콘, `follow_jobs`(`Jobs::subscribe` 채널을 백그라운드에서 받아 화면에 알림) |
| `screens/scenarios.rs` | 목록 · 검색 · 보이는 것 모두/해제 · 태그로 고르기, 옵션(앱 재사용 · 실패하면 · 사전 확인 · 라이브로 — `app.json`에 남김), 실행 · 멈춤 · 이것만 실행, 실행 칸(인자 · 로그 · 걸린 초 · 끝 문구), 묶음 접기 · 묶음 체크, 불안정 배지, 최근 10번 막대, 마지막 결과 → 결과 상세, 편집으로 |
| `screens/editor.rs` | 파일 목록(찾기 · 새로 만들기), `EditorState` YAML 강조, 0.8초 뒤 `check_src`, ⌘S(`scenario_editor::SaveFile`) · 저장 단추 → `save_src(base_hash)` (밖에서 바뀌면 덮어쓰지 않고 빨간 문구), 되돌리기, 실행(저장 안 됐으면 막음), 태그 칸, 0.25초 뒤 `ids_search` · 눌러 커서에 넣기 |
| `screens/runs.rs` | `ui_runs` + `ai_sessions` 합친 표, 전체 · 실패 · 통과, 이름 검색, 새로고침 |
| `screens/run_detail.rs` | 요약 · 단계별 시간 막대(앱 줄은 경고색, 끼어드는 화면) · 로그 끝 400줄 · 영상 열기(`open_with_system`, Q7) · 스크린샷(PNG 머리로 높이) · 화면 구조 파일(`ui_file`, 비밀값 가림) |
| `screens/coverage.rs` | 비율 · 닿은 화면 · 직접 붙인 ID 칸, 검색, 빈 곳 있는 화면만, 펼치면 ID별 시나리오(편집으로), AI로 시나리오 · AI QA로 넘기기 |
| `workspace.rs` | 작업공간을 읽으면 네 화면을 만들고 `Jobs`가 준비되면 넘겨요. `Nav` 받기, 사이드바로 다시 고르면 새로 읽기. AI 화면 자리에 넘겨받은 글을 보여요(9단계가 받음). 개발 빌드만 `QAKIT_APP_PAGE`로 처음 화면 고르기(눈 확인용) |
| `main.rs` | 기본 아이콘 + 화면이 쓰는 Lucide 아이콘 8개(`icon_assets!`), ⌘S 묶기 |
| `state.rs` | 실행 옵션 4개(`runReuse` · `runStop` · `runPrecheck` · `runGoLive`) |

### 결정

- 화면은 작업공간 창이 처음 한 번 만들고 계속 들고 있어요. 고른 것 · 접은 묶음 · 편집 중인 글은 화면을 옮겨도 남아요. 목록은 사이드바로 다시 들어오면 새로 읽어요(웹이 화면에 들어갈 때마다 읽은 것과 같게).
- 실행 상태는 `Jobs::subscribe` 채널로 받아 바로 고쳐요(R15). 도는 동안만 1초마다 걸린 초를 다시 그려요.
- AI QA 세션 행 · "AI로 만들기" · 커버리지의 AI 단추는 `Nav::Ai`로 넘기고, 받는 화면은 9단계예요. 지금은 알림 · 넘겨받은 글만 보여요.
- `gpui-kit-assets`의 `Assets`는 기본 아이콘 100여 개만 담아요. 전체(`AllAssets`)는 크니 쓰는 것만 `icon_assets!`로 더해요.
- gpui `img`에 너비만 주면 원래 높이로 잡히고 `Contain`이 가운데에 그려 그림이 칸 밖으로 나가요. PNG 머리에서 비율을 읽어 높이를 줘요.

### 검사 결과 (이 맥)

- `cargo test --workspace -p qakit-app screens`: 0 (5개). `cargo test --workspace`: 0
- clippy `--workspace --all-targets -D warnings` · `cargo fmt --all --check` 통과, 파이썬 단위 테스트 146개 통과
- 눈 확인 (임시 HOME, `tests/cases/workspaces/ios-run` 사본에 `history.jsonl` · `results/` 몇 개를 더함, 창별 스크린샷):
  - 시나리오: 묶음 3개, 불안정 배지, 최근 막대(환경 실패 회색), 마지막 결과 · 시간, 묶음 "모두 통과" · "실패 1", 태그 단추, 옵션 줄
  - 실행 기록: 표 · 필터 개수 · 기기 배지 · 스크린샷 아이콘
  - 결과 상세: 요약 · 단계별 시간 막대 · 로그에서 비밀값 `•••` · 영상 칸 · 스크린샷 · 파일 목록, branch@commit, 어둡게 테마
  - 편집: 파일 목록, YAML 강조, 검사 통과 문구, 태그 칸, 앱 ID 8개 찾기
  - 커버리지: 75% (6/8), 화면 2/3, 빈 곳 있는 화면 2개 · AI 단추
  - 고친 것: 아이콘 8개가 안 보임(자산에 없음), 실행 기록 종류 · 시작 칸 줄바꿈, 스크린샷이 검은 칸, 커버리지 칸 높이
- **아직** (마우스를 쓰지 않아서 손으로 누르는 것은 못 봤어요): 실행 → 실행 칸 로그 · 멈춤(기기가 켜져야 해요), ⌘S 저장과 밖에서 바꾼 뒤 저장 → 충돌 문구, ID 눌러 넣기, 영상 열기 · 스크린샷 눌러 열기, 커버리지 펼치기. 저장 충돌 판정 자체는 core 골든(`save_src`)이 확인해요

## 9단계 (실시간 · AI 화면, R18 · R19 · R20 · R24 · R31)

### 완료 조건 (스펙 원문)

- `cargo test --workspace -p qakit-app live` 종료 코드 0 → **0** (앱 11개 + core `live` 4개)
- 눈 확인: iOS 시뮬레이터와 안드로이드 에뮬레이터 실시간 화면에서 탭 · 길게 누르기 · 끌기 · 요소 상자 · 녹화 · 실행기 커서가 보이고, AI 대화가 이벤트를 받는 대로 쌓여요 → iOS 화면 · 요소 상자 · AI 화면 · 세션 상세는 확인, 누르는 동작 · 안드로이드는 못 봤어요 (아래)
- 체크리스트
  - [x] 검사 먼저: H.264 VideoToolbox 첫 프레임 크기 테스트 (구현 전 `todo!`로 실패, 종료 코드 101)
  - [x] iOS 실시간 화면 · 기록 단계 · 사진 · 녹화, 시나리오 실행, 초안 저장 → 재생 확인 → 게시, 비활성 창 프레임 제한 끄기 (D-23)
  - [x] 안드로이드 VideoToolbox와 JPEG로 바꾸기
  - [x] AI 채팅 세 모드 · 모델 선택 · 세션 목록과 상세 · MCP 도구 기록
  - [x] 작업 중 닫기 확인과 자식 정리

### 구현

| 파일 | 내용 |
|---|---|
| `qakit-app/src/live/h264.rs` | CoreMedia · VideoToolbox · CoreVideo 직접 FFI. Annex-B → NAL(`h264_nals`), SPS/PPS가 바뀌면 세션을 새로, 그림 NAL은 AVCC로 묶어(`first_mb_in_slice==0` · AUD로 새 프레임) 동기 디코드 → BGRA. 테스트 2개(ffmpeg로 만든 360x780 6장, 매개변수 전 프레임 건너뛰기) |
| `live/frame.rs` | JPEG → BGRA `RenderImage`, 디코드 프레임 → `RenderImage` (D-10: 마지막 한 장만, 앞 장은 `drop_image`) |
| `live/select.rs` | `Live.tsx` 로직: 셀렉터(ID 우선 → 라벨, 안드로이드 행), 누른 자리 요소 고르기(버튼류 · 작은 것 · 깊은 것), 끌기 → swipe 단계 |
| `live/feed.rs` | `DeviceFeed`: 화면이 보일 때만 일꾼 스레드. iOS는 simscreen JPEG(`Live`), 안 되면 스크린샷(D-10). 안드로이드는 `H264` + 디코더, 디코더 · 줄기 오류나 다시 띄우기 3번 넘으면 `qakit android frames` JPEG로(D-11). 줄기가 끝나면 남은 장까지 그려요 |
| `screens/device.rs` | 폰 테두리 · 요소 상자 · 도구 막대 · 실행기 커서(`Robot`: 처음엔 최근 3초 탭만, 120ms 간격, 최근 6개) |
| `screens/panels.rs` | `JobWatch`(Jobs 이벤트), 단계 목록(고치기 · 되돌리기 · 다시 실행), 시나리오 실행 칸, 저장 칸(초안 → 재생 확인 → 게시, R31) |
| `screens/live.rs` | 라이브 화면: 16ms 틱 · 0.6초 상태 · 화면이 바뀌면 0.8초 뒤 구조 다시 읽기, 고르기 · 누르기 · 길게 · 끌기 · 입력, 사진 · 녹화(→ ~/Downloads), 탭 0.15초마다 → 커서, 오른쪽 탭(조작 · 시나리오 실행 · 저장), AI가 돌면 잠금 · AI 활동 칸 |
| `screens/ai_activity.rs` | 도는 AI QA 한 줄 요약 · 도구 줄 · 문제 (`ai_latest`) |
| `screens/ai.rs` | AI 채팅(대화 · 맡기기 · 시나리오로), 모델 · 추론 고르기(`app.json`), 이벤트가 오는 대로 쌓기(`ai_state(since)` + Jobs 이벤트), 다른 화면이 넘긴 글 받기, 기기 화면(라이브와 줄기를 같이 써요), 지난 세션 목록 |
| `screens/ai_session.rs` | 지난 AI QA: 보고서 · 진행/도구 기록(MCP) · 문제(사진 · 영상) · 통과 단계 · 저장 칸, "이 결과로 시나리오 만들기" |
| `workspace.rs` | 기기가 준비되면 `DeviceFeed` · `Recorder`를 만들어 두 화면에 넘기고, 보이는 화면만 줄기를 받게(`sync_visible`). 녹화 중이면 바쁨. 창을 닫으면 줄기 · 녹화 · 작업을 끝내요 |
| `main.rs` | 작업공간 창 `inactive_frame_interval: None`(D-23), ⌘Q 때 모든 창의 줄기 · 녹화를 먼저 끝내요(D-24). 개발 빌드만 `QAKIT_APP_QUIT_AFTER=<초>`(⌘Q와 같은 길) |
| `state.rs` | AI 설정 5개(`aiModel` · `aiEffort` · `aiMinutes` · `aiSave` · `aiReadSource`) |

### 결정

- 라이브 화면과 AI 화면은 같은 `DeviceFeed`를 써요. 보이는 화면만 `configure(active)`하고, 둘 다 가려지면 보는 이가 없어 simscreen이 30초 뒤 멈춰요(R18).
- 기기 줄기 · 녹화는 앱 모델(`devices`)에도 올려요. ⌘Q는 창 닫기를 거치지 않아서 `on_app_quit`에서 직접 끝내요(녹화 파일을 닫을 때까지 기다려요).
- 개발 빌드만 `QAKIT_APP_DUMP=<파일>`이면 `qakit do dump` 대신 그 파일을 읽어요(앱 없이 요소 상자를 보려고). `QAKIT_APP_PAGE`에 `live` · `ai-session:<dir>`를 더했어요.
- 채팅 입력은 한 줄 `InputState`(Enter 보내기)예요.

### 고친 것

- 실행기 커서의 "최근 3초" 판정이 유닉스 시각을 `f32`로 읽어 128초 단위로 뭉개졌어요(테스트가 가끔 실패). `f64`로 읽어요.
- 라이브 · AI 화면이 기기를 받을 때 보이지 않아도 줄기를 맞춰, 나중에 받은 화면이 먼저 받은 화면의 줄기를 꺼 버렸어요(0 fps). 보일 때만 맞춰요.
- 상태 칸이 폰 옆에 있어 오른쪽 칸이 아래로 밀렸어요. 오른쪽 칸 위로 옮겼어요.
- 세션 상세를 작업 준비 전에 열면 "시나리오 만들기"가 꺼져 있었어요. 나중에 `set_watch`로 받아요.

### 검사 결과 (이 맥)

- `cargo test --workspace -p qakit-app live`: 0. `cargo test --workspace`: 0
- clippy `--workspace --all-targets -D warnings` · `cargo fmt --all --check` 통과, 파이썬 단위 테스트 146개 통과
- 눈 확인 (임시 HOME, iPhone 16 Pro Max · iOS 26.0 시뮬레이터, 창별 스크린샷):
  - 라이브: simscreen 프레임, 예시 덤프의 요소 상자 21개, 도구 막대, 상태 · 조작 칸
  - AI: 같은 줄기의 기기 화면, 대화 · 맡기기 · 시나리오로, 모델 · 추론 고르기, 소스 체크, 예시 질문 (임시 HOME이라 Claude 로그인 필요 문구)
  - AI 세션 상세(예시 세션): 보고서, 진행 4 · 도구 기록 7, 문제 2(사진 포함), 통과 단계 4 · 저장 칸, 메타 줄(시간 · 도구 실패 1 · 응답 · 비용)
  - 정리: 라이브 화면에서 simscreen이 앱의 자식으로 돌다가 ⌘Q 길(`QAKIT_APP_QUIT_AFTER`) 뒤에 함께 꺼짐. 시나리오 화면에서는 simscreen을 띄우지 않음
- **아직**
  - 마우스를 쓰지 않아서 탭 · 길게 · 끌기 · 녹화 · 사진 · 실행 · 저장 → 재생 확인 → 게시를 손으로 못 봤어요
  - 실행기 커서와 AI 대화가 쌓이는 것은 실제 앱 · Claude 로그인이 필요해 못 봤어요(커서 로직은 테스트)
  - 이 맥에 안드로이드 AVD가 없어 에뮬레이터 실시간 화면을 못 봤어요. VideoToolbox 디코드는 테스트 파일로 확인
  - 작업 중 닫기 확인 대화상자는 7단계 그대로예요(바쁨에 녹화를 더함)

### 9단계 뒤: 사이드바 다시 짜기 (사용자 결정)

핵심 목적은 두 가지예요: **AI 없이 시나리오 재현**, **AI를 이용한 AI 시나리오**. 사이드바를 이 두 흐름으로 다시 짰어요 (웹과 메뉴 구조가 달라요).

| 전 (웹과 같음) | 후 |
|---|---|
| QA: 라이브 세션 · AI | 재현 (AI 없이): 시나리오 · 손으로 기록(= 라이브 세션) · 재현 결과 |
| 시나리오: 시나리오 · 커버리지 · 편집 | AI: AI 시나리오 · AI 기록 |
| 결과: 실행 기록 (실행 + AI 세션) | 분석: 커버리지 |

- 편집은 메뉴에서 뺐어요. 시나리오 머리의 "파일 편집" · 행의 연필로 들어가고, 그동안 사이드바는 시나리오가 밝아요.
- 실행 기록을 나눴어요: 재현 결과(`runs.rs`)는 시나리오 실행만, AI 기록(`screens/ai_log.rs`)은 AI 세션만 (전체 · 문제 있음 · 시나리오 저장 필터, 목표 · 모드 검색). AI 화면 아래 "지난 대화·작업"은 AI 기록으로 옮겼어요. 세션 상세의 뒤로는 AI 기록이에요.
- 기기 카드(`device_card.rs`)를 사이드바 위로: 이름 · 상태 점(5초마다 simctl · adb · devicectl), 꺼졌으면 "시뮬레이터/에뮬레이터 켜기"(`ensure_booted` 뒤 작업공간 다시 읽기), iOS는 시뮬레이터 ↔ 연결된 실기기 바꾸기(`Overrides.device`, 도는 작업이 있으면 먼저 물음).
- 메뉴 옆 표시: 시나리오 실행 중 · AI 작업 중(돌아가는 아이콘), 녹화 중(빨간 점), 재현 결과에 마지막 실행이 실패한 시나리오 수.
- 아래: 브랜치(없으면 "브랜치 정보 없음") · 워크트리면 최신화 단추, 설정 단추(⌘,), 버전.
- 처음 화면은 시나리오예요 (전에는 라이브 세션).
- 함께 고친 것: 폰 화면 그림이 둥근 모서리 밖으로 삐져나옴(gpui `overflow_hidden`은 네모로만 잘라서 그림에 `rounded`), 창이 낮으면 폰 아래가 잘림(창 높이에 맞춰 줄임).
- 눈 확인: 새 사이드바 · 기기 카드 켜짐/꺼짐(켜기 단추) · 실패 1 배지 · AI 기록 · 손으로 기록. **아직**: 켜기 · 바꾸기 단추를 눌러 보지는 못했어요 (마우스를 쓰지 않음).

## 10단계 (전환과 삭제, R1 · R25 · R26 · R27)

### 완료 조건 (스펙 원문)

- `cargo test --workspace` 종료 코드 0 → **0**
- `git ls-files '*.py' web ui App/Sources | wc -l` → **0**
- `scripts/build-dmg.sh` 종료 코드 0 → **0**
- 번들 확인: `lipo -archs` 두 개, `codesign --verify --strict` 0 → **`scripts/check-bundle.sh` 0** (앱 · 번들 안 qakit 모두 `x86_64 arm64`)
- 체크리스트
  - [x] 검사 먼저: CI 번들 확인에 "번들 안 qakit이 Mach-O universal" · "`.py` 0개" 줄을 더하고 실패 보기 (`scripts/check-bundle.sh` → "Mach-O universal이 아닙니다: …kit/bin/qakit (Mach-O 아님)", 번들 안 `.py` 16개)
  - [x] fallback 제거, universal `bin/qakit` 커밋, 소스 해시 확인 (D-21)
  - [x] argparse와 같은 오류 출력(`usage:` 줄 + `qakit: error:` 줄)을 Rust로, 세 입력(inf/NaN, `-`로 시작하고 공백 든 위치 인자, `=` 든 짧은 옵션 묶음) 받기 (Q13)
  - [x] 가짜 도구를 Rust 테스트 도구로, `--grep`은 fancy-regex (Q14 · D-29 · D-31)
  - [x] 앱 번들(Info.plist · 아이콘 · kit), 안쪽 서명 먼저(D-17), DMG
  - [x] 파이썬 · 웹 · Swift 앱 지우기, CI · release.sh를 cargo로
  - [x] `macho-tools.py` → `macho-tools.swift` (Q8). 옛 계획 `docs/01_rust-port/`는 이미 이 맥에 없었어요 (Q11)

### 구현

| 파일 | 내용 |
|---|---|
| `qakit-cli/src/argparse.rs` | 파이썬 3.9 `argparse`를 그대로 옮겼어요 (D-40): `parse_known_args` · 옵션 모양(`O`/`A`/`-`) · nargs 패턴 · 하위 명령 이름공간 합치기 · 모르는 인자 순서 · 오류 문구 · `HelpFormatter` 줄바꿈 · `textwrap`(fancy-regex). 너비는 `COLUMNS` → 터미널(`TIOCGWINSZ`) → 80, 빼기 2. inf · nan은 이름공간에 글자로 두고 `float_value`로 읽어요 |
| `qakit-cli/src/spec.rs` | 파이썬 argparse 정의를 덤프해 만든 명령 트리 (도움말 · metavar · 옵션 순서 그대로). `ui` 도움말만 앱 기준으로 바꿨어요 |
| `qakit-cli/src/bin/qakit-fake-tool.rs` | 가짜 도구 (xcrun · xcodebuild 상주 실행기 HTTP · simslim · xcodegen · sysctl · gradlew · adb). `tests/fake-bin/fake_tool`(sh)이 `QAKIT_FAKE_NAME`을 붙여 불러요. calls.log는 한 줄을 한 번에 써요(녹화처럼 동시에 도는 가짜의 줄이 섞이지 않게) |
| `qakit-cli/build.rs` · `scripts/source-hash.sh` | 소스 해시(qakit-core · qakit-cli 소스 + Cargo 설정의 git blob 해시)를 바이너리에 넣어요. `QAKIT_SOURCE_HASH=print bin/qakit` |
| `scripts/build-cli.sh` | `--profile dist`(fat LTO · strip, 6.5 → 4.3MB/아키텍처)로 두 타깃 → lipo → `bin/qakit` (8.8MB). `--check`: universal · 소스 해시 · `/Users/` 경로 0개 |
| `scripts/build-app.sh` | gpui 앱을 두 타깃으로(빌드 폴더는 `/tmp/qakit-dist-target` — gpui 셰이더가 OUT_DIR 경로를 넣어서) → lipo. kit은 `lib` · `ui/dist` 없이. 번들 안 qakit을 hardened runtime으로 먼저, 그다음 앱 서명 |
| `scripts/check-bundle.sh` | universal 둘 · 바이너리 안 `/Users/` 0개 · `.py` 0개 · `ui/dist` · `lib/qakit` 없음 · plist · 아이콘 · `--version` · 안쪽 runtime 플래그 · 서명 · DMG |
| `scripts/macho-tools.swift` | `fields` · `symbols` · `disasm` · `calls`. 파이썬판과 8가지 입력(오류 · 없는 심볼 · universal 포함)에서 출력 · 종료 코드가 같았어요 |
| `.github/workflows/ci.yml` | rust(fmt · clippy `-D warnings` · test · `build-cli.sh --check` · 파이썬 0개), mac-app(Swift 도구 컴파일 · DMG · 번들 확인) |
| `qakit-core` | `app_open::cmd_show`(옮기지 않았던 `show`), `base::py_sleep`(NaN · 음수 · 너무 큰 값을 파이썬 오류 문구로), `py::re_any`(`regex`가 못 읽으면 fancy-regex) |

- 지운 것: `lib/qakit` · `Tools/gen-ids/gen_ids.py` · `Tools/scenario/*.py` · `tests/*.py`(22개) · `tests/golden/py_dump.py` · `py_ui.py` · `tests/fake-bin/fake_tool.py` · `docs/rust-port/step5|6` · `scripts/macho-tools.py` · `web/` · `ui/` · `App/Sources` · `crates/qakit-cli/src/args.rs`(clap) · `fallback.rs`
- 골든 기록(`QAKIT_GOLDEN_RECORD=1`, `scripts/record-golden.sh`)은 이제 Rust 결과로 써요. `ui_api` 테스트는 qakit-cli로 옮겼어요(가짜 도구 바이너리를 같은 패키지에서 쓰려고).
- 테스트 임시 폴더 이름의 프로세스 번호를 10자리로 고정했어요. 경로 길이가 바뀌면 300자로 자르는 MCP 기록 요약이 달라졌어요(mcp-device가 실행마다 흔들림).

### 결정

- D-40: 인자 읽기는 clap 대신 파이썬 argparse를 그대로 옮겨요. 오류 · 도움말 출력이 바이트까지 같아야 하고(Q13), clap으로는 `-x=1` 묶음 · `-`로 시작하는 위치 인자 · 줄바꿈이 달랐어요. clap 의존성을 뺐어요.
- D-41: `bin/qakit`은 universal 바이너리로 커밋하고, 바이트가 아니라 소스 해시로 낡았는지 봐요(맥마다 빌드 결과가 달라서). 커밋하는 바이너리 · 앱은 `--remap-path-prefix`로 홈 경로를 지워요(만든 사람의 사용자 이름이 남지 않게).
- D-42: 골든은 파이썬으로 기록한 것을 그대로 두고, 이제 Rust가 기준이에요. 출력을 일부러 바꿀 때만 다시 기록해요.
- D-32 범위(파이썬 traceback → Rust 오류)로 남긴 차이: 유니코드 숫자(`٣`)를 정수로 읽지 않음, `-h=`가 traceback 대신 "ignored explicit argument ''"(종료 코드 2).

### 검사 결과 (이 맥)

- 차등 퍼징(파이썬 argparse 덤프 vs Rust `QAKIT_GOLDEN_DUMP=parse`, 코드 · stdout · stderr): 2,060개 + 3,560개, 위 D-32 차이 말고 0개 다름
- 골든: base(+71: 도움말 35개 · 너비 6개 · 오류 22개 · Q13 8개) · device(+2: lookbehind · 역참조 grep) · run · mcp · ui_api 모두 같음. 가짜 도구가 Rust라 golden_device가 21초 → 5초
- `cargo fmt --check` 0, `cargo clippy --workspace --all-targets -- -D warnings` 0, `cargo test --workspace` 0
- `scripts/build-cli.sh --check` 0, `scripts/build-dmg.sh` 0, `scripts/check-bundle.sh` 0 (DMG 26MB)
- **아직**: CI는 push 뒤 처음 돌아요(`rustup toolchain install`이 rust-toolchain.toml을 읽는지, macos-latest에서 gpui Metal 셰이더 빌드가 되는지 봐야 해요).

## 11단계 (문서와 통합 확인, R28 · R29) + 앱 구조 다시 짜기

### 앱 구조: 시나리오 중심 (사용자 결정, 9단계 뒤 사이드바를 다시 바꿈)

사용자: "재현이랑 AI를 구분할 필요가 없고, 시나리오 안에서 태그 같은 걸로 손으로 · AI로 · 코드로 기록할 수 있게". 9단계 뒤 "재현 / AI" 두 축을 접었어요.

| 전 (9단계 뒤) | 후 |
|---|---|
| 재현: 시나리오 · 손으로 기록 · 재현 결과 / AI: AI 시나리오 · AI 기록 / 분석: 커버리지 | QA: **시나리오 · 결과** / 분석: 커버리지 |

- 시나리오 머리의 **새 시나리오** 메뉴: 손으로 기록(`Nav::Live`) · AI로 기록(`Nav::Ai`, 시나리오로 모드) · 코드로 쓰기(`Nav::NewScenario` → 편집기 `start_new`). 들어간 동안 사이드바는 시나리오가 밝고, 위 경로는 "시나리오 › 손으로 기록"처럼 보여요.
- 만든 방법 = 태그 (`screens/model.rs`: `TAG_HAND`=`손` · `TAG_AI`=`ai` · `TAG_CODE`=`코드`). 저장 패널이 태그 칸에 미리 넣고(손으로 기록 · AI 세션 → 시나리오), AI 시나리오로 시작 body에 `tags: ["ai"]`, 새 파일 틀은 `tags: [코드]`. 목록 제목 옆 배지와 "만든 방법" 필터(표시 없음 포함). 보통 태그라 지워도 되고 `qakit run --tag ai`로도 써요.
- AI로 기록 화면: 모드 순서를 시나리오로 · 대화 · 맡기기로, 처음 모드는 시나리오로.
- **결과** 한 화면(`screens/results.rs`): 위에서 "시나리오 실행 · AI 세션"을 고르고 아래는 `RunsView` · `AiLogView`를 그대로(`embedded`면 머리를 그리지 않음). 실행 상세 · AI 세션 상세의 뒤로는 결과예요. 실패 배지는 결과 옆.
- 사이드바 표시: 시나리오 옆에 도는 중(실행 · AI) · 녹화 중.
- 함께 고친 것(사용자 스크린샷): 손으로 기록 · AI로 기록에서 창이 좁으면 오른쪽 칸이 폰 아래로 내려가던 것 — `flex_wrap`을 빼고 폰 칸은 줄지 않게, 오른쪽 칸은 `flex_1` + 최소 · 최대 폭.
- 눈 확인 (창별 스크린샷): 시나리오(새 시나리오 · 만든 방법 필터 · 손으로 / AI로 배지), 결과(종류 고르기 · 실패 배지), AI로 기록(시나리오 › AI로 기록 경로, 시나리오로 모드 먼저, 폰 옆 대화 칸). **아직**: 새 시나리오 메뉴를 눌러 펼치는 것은 마우스를 쓰지 않아 못 봤어요.

- 해 보다 찾은 것 (파이썬 때부터 같음): `qakit check`가 단계 이름과 조건 모양을 보지 않았어요. → 고쳤어요 (아래 "11단계 뒤: 단계 문법 검사").

### 11단계 뒤: 단계 문법 검사 (사용자 요청)

- `scenario::check_steps`: 실행기(iOS `runStep` · 안드로이드 `Scenario.runStep`, 둘 다 같은 25개)가 모르는 단계, `{ … }`가 필요한 단계의 다른 값(`swipe: up`), 조건 모양(키 하나 · 아는 15개 조건, `not` · `all` · `any` 안까지), `interrupts`가 `if`/`unless`가 아닌 것, `repeat`에 `until`이 없는 것. `use:` 묶음 · `then`/`else` · `repeat` 안과 `start:`까지 봐요. 비슷한 이름을 알려 줘요(`launch` → `relaunch`).
- `load_checked_scenario`(`check` · `run` · 벤치 · 저장): strict면 실패(`check` 1 · `run` 2 — 없는 ID와 같음), 아니면 경고(`--no-check`, 저장). 편집기 `check_src`: 첫 문제를 `problem`에(나머지는 "외 N개"), 단계 수 · 없는 ID는 그대로.
- 테스트 작업공간의 `steps/open-app` · `precheck`가 `launch: fresh`(실행기가 모르는 단계)를 쓰고 있었어요(이식 때 만든 것, 가짜 실행기는 아무거나 받음) → `relaunch: true`로. 골든 19개를 다시 기록하고 값으로 견줬어요: 그 글자 바뀜 · 그 파일 해시 · `check` 줄 문구 · 편집기 `problem` 말고 다른 차이 0개. 새 골든 `check-bad-steps` · `run-bad-steps`.
- `ui_api` 케이스의 `- launch`(값 없는 단계) · `when/do` 끼어들기 · `until` 없는 `repeat`은 ID · 단계 수를 보려는 글이라 그대로 두고, 편집기 결과에 문제가 함께 나오게 했어요.

### 11단계 뒤: 대화 · 맡기기 직접 터치 끄기 (사용자 요청)

- AI로 기록 → 대화 · 맡기기 옵션에 "직접 터치" 체크(기본 켜짐, 두 모드가 같은 `app.json`의 `aiDirectTouch`). 끄면 `/api/ai/start` · `/api/ai/chat` 본문에 `directTouch: false`.
- core: 대화 안 맡기기(`inChat`, 앱이 쓰는 길)가 `directTouch`를 보지 않고 늘 직접 터치였어요(파이썬도 같음) → `wants_direct_touch`를 두 길이 같이 써요. 대화(`ai_chat`)도 늘 직접 터치였는데 같은 함수를 따르게 했어요. 말마다 claude를 새로 띄우므로 바꾼 설정은 다음에 보내는 말부터 적용돼요(`meta.json`의 `touch`는 대화를 처음 만들 때 값).
- 확인: 단위 테스트(`direct_touch_defaults_on_for_qa_and_chat`, `ai_start_bodies`, 설정 왕복), 창별 스크린샷(맡기기 옵션 줄). 실제 맡기기를 꺼서 돌려 보는 것은 Claude 사용량이 들어 하지 않았어요.

### 11단계 뒤: 손 조작 · 직접 터치 (사용자 요청, tapflow · Orca/Tern 참고)

- 터치가 앱에 닿았는지: `landing.rs`가 기기 안 `log stream`(`Sending UIEvent type: 0; subtype: 0; to window:`)을 기기마다 하나 띄워 줄을 세요(tapflow `touchLanding.ts`). `DirectTouch`(`.watching()` — 앱 · MCP만)는 첫 누름을 HID(simtouch, 약 86ms)로 보내 1.5초 안에 줄이 오면 그 부팅 동안 HID, 안 오면 같은 손짓을 이벤트 합성으로 다시 보내고 그 부팅 동안 이벤트 합성. 안 닿은 터치는 아무 프로세스도 받지 않았으니 두 번 눌리지 않아요. `QAKIT_HID=off|on`. `qakit touch`(CLI)는 예전 순서 그대로.
- 손 조작 줄기: simtouch에 답 없는 `sdown` · `smove` · `sup`(`TouchHelper::send_silent`). `Jobs::hand`(일꾼 스레드, 밀린 이동은 마지막 것만) · `warm_touch` · `touch_way`. 뗄 때 `touch_inner(gesture, false)`로 기록 · 다시 누르기.
- AI: 탭마다 `DirectTouch::landed`(HID · 이벤트 합성 모두)를 적고, 화면 구조가 그대로일 때 "앱에 닿음 — 원래 안 바뀌는 자리일 수 있음" / "닿지 않음 — via: xcuitest"로 풀어 말해요 (`after_screen`, 줄기를 못 보면 예전 문구).
- 찾아 고친 것: 실행기 `/touch`(`QASynth.perform`)가 XCTRunner의 320×480 호환 화면 크기로 좌표를 바꿔 엉뚱한 곳을 눌렀어요 → SpringBoard 크기.
- 앱 손으로 기록(`screens/live.rs` · 새 `screens/hand.rs`): "기록 모드" · "직접 터치 (실험)" 토글 → **누르기 / 고르기**. 누르는 순간 기기에 들어가고, 흰 원 · 누르면 작아짐 · 떼면 퍼지는 고리 · 끌기 선(tapflow 값), 마우스 아래 요소 상자 + 이름표, 기록 칩(기록 중 · 화면 읽는 중 · 기록 멈춤), 폰 아래 키 안내 + 터치 길(HID · 이벤트 합성), 입력칸을 누르면 폰 아래 입력 줄. 머리글을 빼고 `device::fit_box`로 창에 맞춰 폰을 키웠어요. "마우스 아래" 카드는 이름표로 옮겨 오른쪽 칸이 흔들리지 않게 했어요.
- 화면 구조는 누른 뒤 "오래됨"이 되고, 화면이 0.5초 멈추면 다시 읽어요(오래됐을 땐 150ms마다 봄). 그 사이 누른 것은 기기엔 들어가지만 단계로 남기지 않아요 — 틀린 요소로 남지 않게.
- 확인 (Xcode 26.6, iPhone 17 Pro iOS 26.5 슬림 시뮬레이터, XcodeGen으로 만든 작은 UIKit 앱): `Jobs::hand`로 탭 · 끌기 `via: hid`, 터치를 버리는 simtouch 사본으로 첫 탭 1.8초 `retried: true` 뒤 0.33초 `via: synth`, `DirectTouch::tap` `landed: true`(HID 86ms · 이벤트 합성 0.34초). 맥 앱에서는 CGEvent로 마우스를 보내 새 시나리오 메뉴 → 손으로 기록 → 마우스 올리기 · 탭(스위치 5번 → 5번 들어감, 화면 읽는 중 2번은 기록 안 함) · 입력칸(입력 줄 열림) · 끌기(`swipe:` 기록)를 창별 사진으로 봤어요.
- **아직**: 길게 누르기를 맥 앱에서 마우스로 꾹 눌러 보기(줄기 · 기록 · 재생은 아래 "길게 누르기 확인"에서 함), 가로 화면(이벤트 합성은 세로만), 시범 앱, AI 대화에서 "닿음/안 닿음" 문구가 실제로 쓰이는지.

### 요소 골라 AI 대화에 붙이기 (사용자 요청, Orca Design Mode 참고)

- AI로 기록 화면: 입력칸 왼쪽 **요소 고르기**(또는 기기 칸 레이어)를 켜고 폰 위 상자를 누르면 그 요소가 다음 말에 붙어요(5개까지, 다시 누르거나 칩 ×로 뺌). 폰에 번호, 입력칸 위에 "같이 보낼 요소" 칩(마우스를 올리면 AI에게 갈 글).
- 보낼 때 `screens/pick.rs`의 `compose`가 말 뒤에 `[고른 요소 — …]` 덩어리를 붙여요: 요소마다 `screen` 도구 줄과 같은 꼴 + 도구 `target`에 그대로 쓰는 대상(`select::selector_for`) + 기대는 것(ID / 라벨 / 순서) + 안 글자 · 이름 있는 위 요소. 말풍선 · 대기열은 `split`으로 덩어리를 떼어 칩으로 그려요. 글 꼴을 바꾸면 `split`도 같이 바꿔요.
- 화면 구조(`parse_dump`)는 이름 없는 묶음을 빼서 깊이만으로는 위 · 안을 잘못 잡아요(빠진 부모 앞의 형제가 부모처럼 보임 — 시범 앱에서 스위치의 위가 비밀번호 칸으로 나왔음). 테두리가 감싸는지도 같이 봐요(`pick::contains`, 단위 테스트 `inside_and_path_ignore_dropped_parent`).
- 사진은 붙이지 않아요: 대화의 Claude Code는 qakit 도구만 쓰거나(`--tools ""`) 앱 소스만 읽어서(작업공간은 막힘) 사진 파일을 넘길 길이 마땅치 않고, 눈으로 볼 게 있으면 `screenshot` 도구로 지금 화면을 봐요. 코어 · MCP는 바꾸지 않았어요(말이 글일 뿐이라 대화 · 대기열 · 맡기기 · 시나리오로 모두 같은 길). 길이는 대화 4000자 · 맡기기/시나리오로 2000자라 넘으면 보내기 전에 알려요.
- 확인: 단위 테스트 5개, 시범 앱(XcodeGen UIKit, iOS 26.5 슬림)에서 CGEvent로 요소 고르기 → 스위치 · 로그인 · 이메일 칸 고르기(번호 · 칩), 칩에 올린 글(AI에게 갈 글 — 위 요소 버그를 찾아 고침), × 빼기, 고르면 입력칸에 커서. **실제로 AI에게 보내 답을 받는 것은 하지 않았어요**(Claude Code 계정 사용량).

### 상태 색과 말 통일 (사용자 요청, Tern · Orca 참고)

- `screens/status.rs` 한 곳에서 다섯 상태의 색 · 표시 · 말을 정해요: 실행 중(파랑 `t.blue` · 도는 원 `Spinner`) · 사람 필요(노랑 · 느낌표 원) · 통과(초록 · 체크 원) · 실패(빨강 · X 원) · 쉼(회색 · 빈 원). `mark` · `dot` · `line` · `pill`로 그리고, `State::of_exit`(0 통과 · 1 실패 · 2 사람 필요 · 멈춤 쉼) · `of_result` · `of_job`으로 골라요. `status_badge`도 이것으로 그려요.
- 바꾼 곳: 사이드바(도는 표시 · 녹화 점 · 실패 N), 위쪽 줄 도는 작업(초록 점 → 파랑 알약), 시나리오 실행 카드(실행 중이 노랑이었음) · 묶음 · 최근 막대(환경 실패 회색 → 노랑), 실행 칸 `job_log`(종료 코드 2는 노랑 "실행 환경·설정 문제"), 손으로 기록(기록 중 빨간 점 → 파란 점, 화면 읽는 중 노랑 → 도는 원, 녹화 빨강 → 파랑, 조작 잠김 노랑 → 실행 중), AI(실행 줄 "실행 중 · 맡긴 일/시나리오로 남기기/대화", 모드 꼬리표 · 꼬리표 말풍선의 초록 · 노랑 → 회색, Claude Code 준비 안 됨 → 사람 필요), AI 활동(조작 중 · 연결됨 → 실행 중), 도구 결과 아이콘.
- 실행 환경 문제는 앱 실패로 세지 않아요: 사이드바 "실패 N"은 원래 빼고 셌는데 묶음 · 줄은 실패로 그려 숫자가 어긋났어요. `ScenarioRow::last_env` · `GroupSummary.env`로 묶음은 "환경 문제 N", 줄은 노랑 "환경 문제"로 따로.
- 버튼은 상태 말을 쓰지 않아요: "멈춤" → **멈추기** (시나리오 · 실행 칸 · AI).
- 그대로 둔 것: 기기 켜짐 · 실시간 · HID의 초록(잘 됨), 커버리지 비율 색, 문제 심각도(높음 빨강 · 중간 노랑), 멈추기 같은 위험 버튼 모양.
- 확인: `status` 단위 테스트 2개 · 묶음 셈 테스트, 없는 시뮬레이터 이름의 시험 작업공간(가짜 history.jsonl)에서 창을 찍어 봄 — 시나리오 목록(통과 · 실패 · 환경 문제 · 불안정, 어두운 · 밝은 테마), 실행 ▷ → 종료 코드 2가 실행 카드 · 실행 칸에 노랑 "실행 환경·설정 문제", 손으로 기록의 화면 읽는 중 · 기록 중, AI 화면 회색 꼬리표. **실행 중 알약은 실행이 1초 안에 끝나 찍지 못했어요**(같은 `status::mark`로 그리는 화면 읽는 중은 봄).
- 남은 것: 기기가 없는데 손으로 기록 상태 칸이 초록 "실시간 0 fps"로 나와요(이번에 바꾸지 않은 원래 동작).

### 사이드바 시나리오 묶음 · 두 줄 행 (사용자 요청, Tern · Orca 참고)

- 메뉴 아래 "시나리오 N개": 묶음(이름의 첫 `-` 앞) 머리에 접기 · 이름 · 개수 · `실행 N` `실패 N` `환경 문제 N`, 행은 두 줄(1줄 상태 표시 + 이름 + 지난 시간, 2줄 `통과 · 12초 · 불안정`). 손볼 것이 있는 묶음만 처음에 펼치고, `first-` 묶음은 맨 위. 행을 누르면 마지막 결과(`Nav::Run`), 기록이 없으면 편집기.
- `screens/side.rs`: 순수 로직(`side_groups` · `row_state` · `row_meta` · `age` · `running_names`)과 그리기(`SideTree`). gpui-component `Sidebar`는 한 종류의 항목만 받아서 `workspace.rs`의 `SideItem`(메뉴 묶음 | 시나리오 칸)으로 묶어 `SidebarItem` · `Collapsible`을 구현했어요. 사이드바 목록은 보이는 항목을 매번 다시 재서 펼치고 접어도 높이가 맞아요.
- 데이터: 5초마다(기기 상태와 같이) `ui_scenarios`를 다시 읽고(전에는 30초마다 실패 수만), 실행이 끝나면(`runArgs`의 이름이 줄면) 바로 다시 읽어요. 사이드바 "실패 N"은 같은 목록에서 세요(`device_card::failing_scenarios`는 지움). 도는 시나리오는 `jobs.busy()`의 `runArgs`에서 이름을 골라요(태그로 돌리면 행에는 표시 없음).
- 2줄은 Tern처럼 모노로 했다가 한글이 고정폭 글꼴에서 벌어져 보여서 보통 글꼴로 바꿨어요.
- 확인: 단위 테스트 4개, 가짜 `history.jsonl` 작업공간에서 창을 뒤에 띄워 찍기만 함(누르지 않음) — first · login 펼침, home · settings 접힘, 두 줄 행 · 지난 시간 · 색. **묶음 접기/펼치기 · 행 눌러 이동 · 실행 중 행은 눌러 보지 못했어요**(사용자가 다른 작업 중이라 창을 앞으로 올리지 않음).

### AutoID가 누른 요소 적기 (사용자 요청, tapflow app-observer 참고)

- AutoID(`AutoID.swift` "누른 요소 적기"): 시뮬레이터(`SIMULATOR_UDID`)에서 `UIApplication.sendEvent:`를 바꿔 끼워요.
  - 손가락이 닿으면(두 개까지) 넘기기 전에 UIKit이 고른 뷰(`UITouch.view`)를 잡아요. 넘긴 뒤 다음 차례에 그 뷰에서 위로 가장 가까운 요소(ID · 접근성 요소 · `UIControl` · 셀)를 `/tmp/qakit-touch-<udid>/touch-<pid>-<n>.json`(0600, 다 쓴 뒤 이름 바꿈)으로 적어요.
  - 적는 것: `at` · `x` · `y`(세로 화면 대비 0~1) · `frame`(점) · `cls` · `id` · `same`(같은 창 같은 ID 수) · `label`(입력칸은 뺌).
  - 폴더가 내 것인 0700 진짜 폴더이고 `on` 파일이 있을 때만 적어요.
- core `touched.rs`: `enable`(폴더 0700 · `on`, 30초 지난 보고 지움) · `disable` · `wait`(누른 때 뒤, 0.06 안 자리) · `choose` · `step_for`.
  - `Jobs`는 `warm_touch` · `hand_down` · `touch_inner`에서 켜고 `shutdown`에서 꺼요.
  - 뗀 뒤 `record_touch_step`이 본문의 `record`가 참이면 보고를 기다려요. 받은 적이 있으면 250ms, 없으면 60ms예요(AutoID가 없을 때 손 조작이 늦지 않게).
  - 앱이 보낸 `cands`(누른 자리 아래 화면 구조 요소와 그 단계 대상, `select::under`)에서 고르는 순서: ID가 같은 것 → 라벨이 같은 것. 같은 것이 여럿이면 테두리가 가까운 것.
  - 후보가 없으면(화면 구조를 다시 읽기 전) ID가 하나뿐일 때만 그 ID로 남겨요. 못 고르면 앱의 짐작(`step`)이에요.
  - 답에 `step` · `by`(`app` · `screen`)를 붙이고, 앱은 결과 줄에 "단계 기록 (앱이 받은 요소)"와 실제 단계를 보여 줘요. `yq`는 core `yaml::yq`로 옮겼어요(앱은 다시 내보냄).
- 접근성이 꺼진 앱(XCUITest 없이 `simctl launch`)은 `UIButton.isAccessibilityElement`가 거짓이라 처음엔 ID 없는 단추를 못 잡았어요 → 컨트롤 · 셀에서도 멈추고, 라벨이 비면 단추 제목을 써요.
  - 뷰 순서는 화면 순서가 아니라서(목록 셀이 뒤섞임) 같은 ID 안의 차례는 적지 않아요. 순서 번호는 화면 구조가 붙여요.
- 확인 (iPhone 17 Pro iOS 26.5 시험 시뮬레이터, 화면 없이 켬 — 사용자 시뮬레이터는 건드리지 않음; swiftc로 만든 작은 UIKit 앱에 새 dylib 주입, simtouch HID 탭):
  - 단추 → `LoginViewController.loginButton`. 구매 단추를 덮은 팝업 → `CoverView.closeButton`(화면 구조로 짐작했다면 더 작은 구매 단추). 입력칸 → ID만(`input`). ID 없는 단추 → 라벨 "확인". 셀 → `ShipCell`(`same` 4).
  - 작은 Rust 프로그램으로 core `wait` · `choose`를 실제 보고에 돌림: 팝업 → `tap: CoverView.closeButton`, 셀 → `tap: { id: ShipCell, index: 1 }`, 화면 구조 없이 로그인 → 기록, 화면 구조 없이 셀 → 기록 안 함, 보고는 0ms 안에 있었음.
  - `on`이 없을 때는 아무것도 적지 않음. 끈 뒤 폴더가 빔. 실기기용 dylib도 빌드됨.
  - 단위 테스트 5개(`touched` 4, `select::under` 1).
  - **맥 앱 손으로 기록에서 마우스로 눌러 보는 것은 하지 않았어요**(사용자가 다른 작업 중이라 창을 앞으로 올리지 않음). 상주 실행기(XCUITest)가 켠 앱에서 같은 결과인지도 아직이에요.

### 길게 누르기 확인 (사용자 요청)

- 사용자가 다른 작업 중이라 맥 앱 창은 앞으로 올리지 않고, 앱 손으로 기록이 쓰는 것과 같은 core 줄기를 시험 프로그램으로 돌렸어요.
  - 시험 프로그램은 `Jobs::new` → `warm_touch` → `hand(Down)` → 기다림 → `hand(Up{kind: press, record, cands})`이고, 앱 `lift()`와 같은 본문을 보내요.
  - 대상: XcodeGen으로 만든 작은 UIKit 앱. 단추에 `UILongPressGestureRecognizer`(0.5초)가 있어 길게 누르면 "길게 눌림 N", 탭이면 "탭 N"으로 바뀌어요.
  - 시험 시뮬레이터 iPhone 17 Pro · iOS 26.5, `--no-slim`, 화면 없이 켬. `qakit init --in-project` → `build-app` → `do launch`(상주 실행기, AutoID 주입)로 준비했어요.
- 결과 (모두 `via: hid`):
  - 손 조작 줄기 1.2초 → 기기 "길게 눌림 1", 단계 `long-press: { on: HoldViewController.holdButton, seconds: 1.2 }`(`by: app`).
  - 같은 자리 0.1초 → "탭 1", `tap: HoldViewController.holdButton`.
  - 한 번에 보내는 `press x y 1.0`(`Jobs::touch`, 줄기를 못 열 때의 길) → "길게 눌림 2". 화면 구조 없이(후보 없음) 0.8초 → "길게 눌림 3", 단계는 AutoID 보고로 남음.
  - `qakit do save`로 만든 초안에 화면 글 `expect`를 더해 `qakit run`으로 재생했어요(XCUITest `press(forDuration:)`). 통과, 8.0초.
- 남은 것: 맥 앱에서 마우스로 꾹 누르기. 누르는 동안의 고리 표시, 손떨림이 끌기 기준(0.02)을 넘지 않는지를 봐야 해요. 판정(`hand::classify`)은 단위 테스트에 있어요.

### 문서 (R29)

- `docs/web-ui.md` → `docs/app.md` (맥 앱 기준으로 새로 씀). README · commands · getting-started · development · gitflow · ai · android · live-screen · private-apis · reverse-engineering, `skills/qa-kit/references/cli.md` · `troubleshooting.md`에서 파이썬 · 웹 화면 · 브라우저 · 라이브 세션을 Rust · gpui 앱 기준으로. 남긴 것은 "예전 웹 화면" 측정 기록과 `--port` · `--no-open`을 받기만 한다는 안내예요.
- 문서를 쓰다 찾은 것: `QAKIT_KIT`은 Rust 앱이 읽지 않아요(실행 파일 위쪽의 `VERSION`으로 도구 폴더를 찾음) → 문서 · `build-app.sh` 주석에서 뺐어요. 맥 앱 맡기기의 "직접 터치" 끄는 체크가 없었어요(마지막 웹에도 없었음) → 11단계 뒤에 더했어요(아래).
- `scripts/release.sh`의 노트 링크와 `build-app.sh` 주석을 `docs/app.md`로.
- `docs/PLAN.md`: 단계 표에 "13. Rust 이식" 줄, 새 절 "Rust 이식 (2026-12) — 앞 결정을 바꾼 것"(언어 · 시작 캐시 · WKWebView · D1 Python · 웹 메뉴 → 시나리오 중심, D-40 · D-41 · D-42, R28 측정, 크기). 앞 결정 본문은 고치지 않았어요 (D-18).

### 검사 결과 (이 맥)

- R28 (`bin/qakit`, arm64, 20번 중앙값): `--version` 0.016초 · `--help` 0.003초 — 파이썬 0.05~0.09초 · 0.04~0.05초보다 짧아요
- 크기: `bin/qakit` 9.2MB (x86_64 4.9MB · arm64 4.3MB), `QA Kit.app` 55MB (실행 파일 47MB, kit 9.3MB), DMG 27MB
- 새 clone(이 맥의 저장소에서 `git clone --branch feature/rust-port`): `bin/qakit --version` arm64 0 · `arch -x86_64` 0, 소스 해시 `fef7525284e94cba` = `scripts/source-hash.sh`
- `cargo fmt --all --check` 0, `cargo clippy --workspace --all-targets -- -D warnings` 0, `cargo test --workspace` 0 (테스트 바이너리 14개, 88개 통과 · 0 실패 · 1 무시 — 앱 32개에 `screens_made_by_tags` · 바뀐 `ai_start_bodies` 포함)
- **아직**
  - 시범 앱 `qakit run`: 이 맥에 시범 앱이 없어요(4단계와 같음). 대신 사용자 승인으로 xcodegen 2.49.1을 설치하고, 작은 UIKit 앱(로그인 → 홈, XcodeGen 프로젝트)을 임시 폴더에 만들어 `qakit init --in-project` → `doctor` → `build-app` 0 → `check` 0 → `run login-01 --no-slim` **0** (iPhone 16 Pro Max · iOS 26.0, 7.3초). 시범 앱에서는 아직이에요.
  - 다른 맥에서 clone: 이 맥에서 새로 clone한 것만 봤어요.
  - DMG로 설치한 앱에서 화면 8개 열기: 마우스를 쓰지 않아 디버그 앱으로 화면별 시작(`QAKIT_APP_PAGE`)만 봤어요.
  - `scripts/release.sh patch --dry-run`: develop에서만 돌아서 PR 머지 뒤에.

## 남은 일 (순서대로)

1. ~~테크 스펙 최신화~~ (2026-12-18, 아티팩트를 직접 고침 — 버전 `1797600530-d79c`). 머리 · 상태(11/11, PR #131), 결정 D-39~D-62, 5~11단계 체크리스트 근거(눈 확인처럼 남은 항목은 열어 둠), 근거 1 · 구현 기록 5~11단계 · 진행 기록 · 버전 히스토리를 더했어요. second-brain 쪽 `tech-spec.md` · `tech-spec.html` 사본과 build-all은 이 맥에 없어서 아직 옛 내용이에요(그 맥에서 아티팩트 기준으로 맞춰요).
2. ~~에뮬레이터로 `H264` 실시간 화면~~ (2026-12-19, Android 15 arm64 AVD `qakit-test`). 처음엔 화면이 안 나왔어요 — 고친 것 셋:
   - 가만히 있는 화면: `screenrecord`는 화면이 안 바뀌면 첫 IDR 뒤로 아무것도 보내지 않는데, 마지막 NAL은 다음 시작 코드가 와야 넘겨서 첫 장조차 안 나왔어요(10초 뒤 "첫 프레임이 오지 않음" → JPEG로). core 읽는 쪽이 0.3초 쉬면 들고 있던 NAL을 넘기고(`held_nal`), 앱 디코더도 0.5초 쉬면 `finish()`로 그 장을 그려요.
   - 화면 바뀜 감지용 JPEG 줄기(`qakit android frames`)를 H.264보다 먼저 열어 기다렸는데, 그게 안드로이드 실행기(처음이면 Gradle 빌드 몇 분)를 띄워서 그동안 H.264도 시작하지 못했어요 → 따로 스레드에서 열어요.
   - 기기 준비 실패가 `Failed(Fail { msg: … })`처럼 디버그 문자열로 보였어요 → 메시지 + 힌트로.
   - 확인: 설정 앱 화면이 처음부터 "실시간 (H.264)"로 나오고, 쓸어 넘기면 에뮬레이터 화면(adb screencap)과 같아짐(21 fps, 요소 51개). 따로 쓰는 HOME으로 띄운 앱은 `adb emu avd name`이 빈 값이라 켜진 에뮬레이터를 못 찾아 `ANDROID_SERIAL`로 지정했어요(진짜 HOME에서는 해당 없음).
3. 이 파일을 정리해요 (`step5/` · `step6/` 생성 스크립트는 10단계에서 파이썬과 함께 지웠어요).
4. 7단계 눈 확인을 마저 해요 (위 "아직"). 테크 스펙에 7단계 근거 · 결정을 더해요.
5. 8단계 눈 확인을 마저 해요 (위 "아직" — 실행 · 멈춤 · ⌘S 충돌). 테크 스펙에 8단계 근거 · 결정을 더해요.
6. 9단계 눈 확인을 마저 해요 (위 "아직" — 누르는 동작 · 녹화 · 저장 흐름 · AI 대화 · 안드로이드). 테크 스펙에 9단계 근거 · 결정을 더해요.
7. push 뒤 CI 두 작업(rust · mac-app)이 도는지 봐요.
8. 11단계에서 남은 확인: 시범 앱 `qakit run`(대신 만든 앱에서는 0), 다른 맥 clone `--version`, DMG 앱 화면 8개, 머지 뒤 `release.sh patch --dry-run`.
9. 손 조작에서 남은 것 (위 "손 조작 · 직접 터치"): 길게 누르기 · 가로 화면 · 시범 앱 확인. 요소를 골라 AI 대화에 붙이기는 위 "요소 골라 AI 대화에 붙이기"에서 했어요(실제로 AI에게 보내 답을 받는 것은 확인 전). 화면 전체의 상태 색 · 말 통일은 위 "상태 색과 말 통일", 사이드바 두 줄 행은 위 "사이드바 시나리오 묶음 · 두 줄 행", AutoID가 누른 요소를 직접 적기는 위 "AutoID가 누른 요소 적기"에서 했어요. 길게 누르기는 맥 앱에서 마우스로 꾹 누르는 것만 남았어요(위 "길게 누르기 확인"). 이 항목에서 남은 것은 그것과 가로 화면 · 시범 앱 확인이에요.

## 주의

- golden_mcp의 `kit`은 진짜 도구 폴더의 항목을 링크로 이어요. 임시 도구 폴더에 파일을 쓸 때는 링크가 아닌지 봐요. `.gitignore`가 링크였을 때 `kit_git`이 진짜 저장소 `.gitignore`를 덮어쓴 적이 있어요. 지금은 `.gitignore` · `NOTES.txt`를 링크에서 빼서 막았어요.
- `docs/01_rust-port/`(커밋 안 된 스펙 사본)는 이 PR에 넣지 않았어요.
- 파이썬은 10단계에서 지웠어요. 골든이 기준이에요(D-42). 출력을 바꾸면 `scripts/record-golden.sh` 뒤 `git diff tests/golden`을 하나씩 봐요.
- 소스를 고쳤으면 커밋 전에 `scripts/build-cli.sh`로 `bin/qakit`을 다시 만들어요. CI가 소스 해시로 막아요.
- HID가 막힌 부팅을 흉내 낼 때 simtouch 바이너리를 같은 자리에 덮어쓰지 말아요. 서명이 깨진 파일로 보여 새로 띄운 simtouch가 바로 죽어요. 지우고 새로 복사해요 (`docs/private-apis.md` 4-2).
