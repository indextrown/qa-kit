# qakit Rust 이식: 이어 하기

11단계까지 모두 끝났고, 지금은 손으로 눌러 보는 확인과 사용자 요청 몇 가지가 남은 상태예요. 이 파일은 이어서 작업할 사람이 볼 것만 남긴 메모예요. **PR을 머지하기 전에 지워요.**

- 브랜치: `feature/rust-port` → develop, PR #131 (draft)
- 테크 스펙: 아티팩트 https://claude.ai/artifact/MkNdbNegMVdAKpNCbFaN3L (지금 버전 `1797607787-7665`). 단계별 구현 기록 · 결정(D-39~D-62) · 확인 근거 · 진행 기록은 모두 여기에 있어요.
  - second-brain의 `~/second-brain/work/personal/projects/ios-qa-kit/01_brief/01_rust-port/tech-spec.md` · `tech-spec.html` 사본은 아직 옛 내용이에요(4단계까지). 그 맥에서 아티팩트 기준으로 맞추고 build-all을 돌려요.
- 단계별 긴 기록이 담긴 예전 이 파일: `git show 810bc9d:docs/rust-port/handoff.md`

## 단계

| 단계 | 내용 | 커밋 | 남은 것 |
|---|---|---|---|
| 1 | 툴체인과 gpui 위험 확인 | `f7b8fe6` | — |
| 2 | CLI 기반과 비교 장치 | `208ebc3` | — |
| 3 | 도구 모듈 · 기기 · 안드로이드 · 슬림 | `adfa0b2` | — |
| 4 | 빌드 · 설정 · 결과 · 실행 · 벤치 | `02bb1e2` · `3622175` · `88dd422` | 실기기 USB(usbmuxd) |
| 5 | 저장 · do · MCP · AI · 업데이트 | `af7a926` | — |
| 6 | 화면용 core API | `1353499` | — |
| 7 | gpui 앱 셸 | `8a06715` 외 | 눈 확인 (아래) |
| 8 | 시나리오 · 편집기 · 결과 · 커버리지 화면 | `6dda8f0` | 영상 · 스크린샷 열기만 (아래) |
| 9 | 실시간 · AI 화면 | `548496f` 외 | 눌러 보는 확인 (아래). 안드로이드 에뮬레이터 H.264는 `810bc9d`에서 확인 |
| 10 | 전환과 삭제 | `30101fc` | — (CI는 그 뒤 푸시마다 두 작업 모두 통과) |
| 11 | 문서와 통합 확인 + 앱 구조(시나리오 중심) | `30101fc` 뒤 | 시범 앱 · 다른 맥 · DMG 앱 · release dry-run (아래) |

11단계 뒤에 사용자 요청으로 한 것: 단계 문법 검사, 대화 · 맡기기 직접 터치 끄기, 손 조작 · 직접 터치(HID 먼저 + 기기 로그로 닿았는지), 요소 골라 AI 대화에 붙이기, 상태 색과 말 통일, 사이드바 시나리오 묶음, AutoID가 누른 요소 적기, iOS 실행기 속도(`hide-keyboard` · `type` · `tap`), 실행 경고 두 개와 커서 튐, 에뮬레이터 H.264. 내용은 테크 스펙 구현 기록에 있어요.

## 남은 확인

마우스로 눌러 봐야 하는 것이 대부분이에요. 사용자가 다른 작업 중이면 창을 앞으로 올리지 않았어서 못 본 것들이에요.

1. **11단계**
   - 시범 앱에서 `qakit run` (대신 만든 작은 UIKit 앱에서는 0)
   - 다른 맥에서 clone 뒤 `bin/qakit --version` (이 맥의 새 clone에서만 봄)
   - DMG로 설치한 앱에서 화면 8개 열기 (디버그 앱으로 `QAKIT_APP_PAGE` 화면별 시작만 봄). 최적화 빌드는 `QAKIT_APP_PAGE` · `QAKIT_APP_POKE`를 읽지 않아서(`cfg(debug_assertions)`) 마우스로 눌러야 해요. `.app`의 첫 화면 · `check-bundle.sh`는 2026-12-19에 봄
   - 머지 뒤 develop에서 `scripts/release.sh patch --dry-run`
2. **7단계 앱 셸**: QA 브랜치 창(worktree 작업공간에서), DMG 업데이트 실설치. 실제 `.app`(작업 폴더에 둔 `dist/QA Kit.app` 복사본) 안의 `qakit ui`는 2026-12-19에 봄 — 그 번들이 새로 떠서 작업공간 창을 열어요. 설정 일반 · 명령줄 · 스킬 탭과 연결 · 연결 풀기는 2026-12-19에 시험 HOME으로 눌러 봄
3. **8단계 화면**: 영상 · 스크린샷 열기 (다른 앱 창이 떠서 하지 않았어요). 실행 → 로그 · 멈추기, ⌘S 저장 · 충돌(다시 열기 · 덮어쓰기), ID 눌러 넣기, 커버리지 펼치기는 2026-12-19에 `QAKIT_APP_POKE`로 눌러 봄
4. **9단계 · 손 조작**
   - 녹화 · 사진 · 시나리오 실행 · 저장 → 재생 확인 → 게시 (탭 · 끌기 · 입력칸은 CGEvent로 봄)
   - 맥 앱에서 마우스로 꾹 누르는 길게 누르기: 누르는 동안의 고리, 손떨림이 끌기 기준(0.02)을 넘지 않는지. 줄기 · 기록 · 재생은 확인함
   - 가로 화면 손 조작 (이벤트 합성은 세로만)
   - 기기 카드의 켜기 · 바꾸기 단추, 작업 중 닫기 확인 대화상자
   - (2026-12-19에 봄: 사이드바 묶음 접기 · 펼치기, 행 눌러 이동, 실행 중 행, 실행 중 알약)
5. **AI** (Claude Code 계정 사용량이 들어서 하지 않았어요. 돌리기 전에 사용자에게 물어요)
   - 실행기 커서 · AI 대화가 이벤트를 받는 대로 쌓이는 것
   - 요소를 붙여 보낸 뒤 답 받기, 보낸 말풍선의 칩
   - 직접 터치를 끄고 맡기기 돌리기
   - AI 대화에서 "앱에 닿음 / 닿지 않음" 문구가 쓰이는지
6. **AutoID · 실행기**
   - 누른 요소 적기를 맥 앱 손으로 기록에서 마우스로, 그리고 상주 실행기(XCUITest)가 켠 앱에서 같은지
   - iOS 실행기 속도를 AutoID 없는 앱 · 시범 앱에서
   - 손 조작을 시범 앱에서

## 알려진 문제

- 창 제목 줄은 시스템 모양을 따라가서 앱 테마를 밝게 해도 어두울 수 있어요.
- 고친 것 (2026-12-19)
  - 켜진 에뮬레이터를 못 찾고 같은 AVD를 하나 더 켜려던 것: 에뮬레이터 콘솔은 HOME의 `.emulator_console_auth_token`으로 인증해서, 띄운 사용자와 HOME이 다르면 `adb emu avd name`이 빈 값이었어요. 빈 값이면 `getprop ro.boot.qemu.avd_name`(옛 이미지는 `ro.kernel.qemu.avd_name`)으로 다시 물어요. 골든 `android-screen-avd-no-console`.
  - 시나리오를 돌리면 실행기 커서가 늦게 뜨고 화면이 버벅이던 것: 도는 원(컴포넌트 Spinner)이 실행 내내 창 전체를 120Hz로 다시 그렸어요. 손으로 기록의 "화면 읽는 중"은 실행 중 내내 떠 있었어요. 라이브 화면 CPU는 최적화 빌드 32% → 6%, 개발 빌드는 쉴 때 126% → 8%, 실행 중 65% → 30%. 탭 기록을 50ms마다 읽을 때 새 탭이 없으면 다시 그리지 않아요. 커서는 탭 기록 뒤 약 50ms에 대상 위에 뜨고 실제 누름(약 360ms 뒤)보다 먼저 가요.
  - 기기가 없는데 손으로 기록 상태 칸이 초록 "실시간 0 fps"이던 것: 회색 "기기 없음" · "기기 준비 중", 첫 장 전에는 "화면 여는 중"(`feed_state`). 폰 안 안내 문구가 한 줄로 잘리던 것도 줄을 바꿔요.

## 이어 할 때 알아둘 것

- **바이너리**: qakit-core · qakit-cli 소스를 고쳤으면 커밋 전에 `scripts/build-cli.sh`로 `bin/qakit`을 다시 만들고 `scripts/build-cli.sh --check`(universal · 소스 해시 · 바이너리 안 `/Users/` 0개)를 봐요. CI가 소스 해시로 막아요.
- **골든**: 이제 Rust 결과가 기준이에요(D-42). 출력을 일부러 바꿀 때만 `QAKIT_GOLDEN_RECORD=1`로 다시 기록하고 `git diff tests/golden`을 하나씩 봐요. 하나만 기록하려면 `QAKIT_GOLDEN_ONLY=<케이스 이름 일부>`예요(쉼표로 여러 개는 안 돼요).
- **golden_mcp의 `kit`**은 진짜 도구 폴더 항목을 링크로 이어요. 임시 도구 폴더에 파일을 쓸 때는 링크가 아닌지 봐요(`.gitignore` 링크로 진짜 저장소 파일을 덮어쓴 적이 있어 지금은 뺐어요).
- **simtouch**: HID가 막힌 부팅을 흉내 낼 때 바이너리를 같은 자리에 덮어쓰지 말아요. 서명이 깨진 파일로 보여 새로 띄운 simtouch가 바로 죽어요. 지우고 새로 복사해요(`docs/private-apis.md` 4-2).
- **시뮬레이터 하나에는 상주 실행기 하나만.** 새 실행기를 띄울 때 같은 시뮬레이터의 다른 실행기(HOME이 다른 qakit · 상태 파일을 잃은 것)를 먼저 멈춰요(`run.rs` `stop_other_runners`). 그래서 HOME이 다른 둘이 같은 시뮬레이터를 번갈아 쓰면 실행기를 서로 껐다 켜요(약 3초씩) — 사용자 앱이 쓰는 시뮬레이터에서 시험하지 말거나 같은 HOME을 써요.
- **앱에서 띄우는 자식은 `children::fresh`로.** gpui 백그라운드 스레드(GCD)는 모든 신호를 막아 두고, 그 막힘이 exec 뒤에도 자식에게 남아요(앱 멈추기가 안 먹던 원인). 새로 띄우는 곳에는 `children::fresh(&mut cmd)` / `.fresh_signals()`를 붙여요. CLI는 `main`에서 `children::unblock()`을 불러요.
- **도는 원은 `status::mark(State::Running)`으로만.** 컴포넌트 `Spinner` · 버튼 `.loading(true)`는 도는 동안 매 프레임(120Hz) 창 전체를 다시 배치 · 그려요. 실행 중 사이드바 · 알약에 하나만 있어도 최적화 빌드 CPU 30%, 개발 빌드는 한 코어 넘게 써서 실행기 커서 · 실시간 화면이 버벅였어요. `status::spinning`은 한 번 그린 아이콘을 GPU가 돌려요(`svg().with_timed_transformation`, 초당 30장). `.loading()`은 누른 직후 잠깐 도는 곳에만 써요.
- **개발 빌드도 빠르게**: 루트 `Cargo.toml`이 개발 빌드에서도 의존 크레이트는 opt-level 2, qakit-app은 1로 묶어요(JPEG 풀기 같은 제네릭은 우리 크레이트에서 만들어져서 앱 크레이트도 최적화해야 해요). 앱 크레이트 다시 빌드는 1초대 그대로예요. 그래도 실행 중 CPU는 개발 빌드 약 30% · 최적화 빌드 약 7%라 느낌을 볼 때는 `scripts/build-app.sh` 결과로 봐요.
- **셸에서 `&`로 앱을 띄우지 말아요.** zsh는 백그라운드 작업을 nice +5로 돌려서(`BG_NICE`) 앱과 앱이 띄우는 화면 스트림 · 터치 · 실행기까지 느려져요. `python3 -c "subprocess.Popen(..., start_new_session=True)"`처럼 띄워요.
- **실행기는 요청을 보낸 쪽이 끊기면 하던 시나리오를 그만둬요** (`QACancel`, 기다리는 곳과 단계 시작에서 봄). 멈춘 뒤 다음 명령이 34초 기다리던 것이 약 3초. 앱이 라이브 화면을 보는 동안 명령줄 `qakit run`을 돌려도 화면 구조 읽기와 겹쳐 느려져요.
- **앱 · CLI를 같이 돌릴 때**는 같은 HOME으로 띄워요. 다른 HOME으로 띄워도 에뮬레이터는 이제 찾아요. HOME이 다르면 상주 실행기가 둘 떠서 서로 끊어요(`RemoteDisconnected`).
- **개발 빌드 전용 환경 변수** (눈 확인용)
  - `QAKIT_APP_PAGE=live | ai | ai:task | ai:chat | ai-session:<dir> | scenarios | coverage | edit:<kind>:<name> | runs | run:<dir>`: 처음 화면
  - `QAKIT_APP_RUN=<시나리오>`: 열자마자 그것 하나 실행
  - `QAKIT_APP_DUMP=<파일>`: `qakit do dump` 대신 그 파일로 요소 상자
  - `QAKIT_APP_QUIT_AFTER=<초>`: ⌘Q와 같은 길로 끄기
  - `QAKIT_APP_POKE=<파일>`: 파일에 `click x y` · `move x y` · `key cmd-s` · `win <제목>` 줄을 쓰면 창 안에서 그 이벤트를 일으켜요(좌표는 창 내용 기준 점, 제목 줄 아래가 0). 바깥에서 보내는 이벤트(`CGEventPostToPid`)는 gpui 창에 누르기가 닿지 않고, 진짜 마우스는 사용자 커서를 움직여서 만들었어요. 창이 뒤에 있어도 돼요. 창 사진(`screencapture -l`)의 y에서 제목 줄 높이(약 32점, 설정 창도 같음)를 빼서 좌표를 잡아요 — 28로 빼면 작은 단추를 빗나가요
  - `QAKIT_HID=auto | off | on` (core, 개발 빌드 아니어도 읽음): 직접 터치에서 HID를 먼저 쓸지
- **이 맥의 시험 기기**: 안드로이드 AVD `qakit-test`(Android 15 arm64, pixel_7, 이미지 약 1.5GB)가 있어요. `emulator -avd qakit-test -no-window`로 켜요. xcodegen 2.49.1도 설치돼 있어요.
- `docs/01_rust-port/`(커밋 안 된 스펙 사본)는 이 PR에 넣지 않아요.
