# qakit 슬림 시뮬레이터 옵션 (`--slim`)

- 프로젝트: ios-qa-kit (qakit CLI)
- 브랜치: `feature/sim-slim` (develop `fe914ac`에서 땀)
- 상태: 구현 완료 (단계 4/4, `8a44b94`, 2026-12-08)
- 작성일: 2026-12-08
- 출처: 사용자 요청(2026-12-08) "명령실행할 떄 옵션으로 명령 추가시 slim slim인가 그걸로 시뮬레이터에서 필요없는 프로세스 죽일수있고 안쓰면 기본적인 시뮬레이터쓰게하고싶어", "simslim 먼저 파이썬에 넣는 스펙으로 고쳐줘 기존 기획은 유지하고, 새로 기획 만들어줘"
- 같은 내용: `tech-spec.html` · [아티팩트](https://claude.ai/artifact/D9UR7BcgggP9bo8CKCyPzZ)

지금 파이썬 qakit에 전역 옵션 `--slim`을 더해요. 이 옵션을 주면 SimSlim으로 백그라운드 서비스를 끈 슬림 전용 시뮬레이터에서 실행하고, 주지 않으면 지금처럼 기본 시뮬레이터를 써요.

## 한눈에 보기: 목표 · 동작 · 지나가는 길 · 멈추는 경우

develop `fe914ac` 기준이에요.

### ① `--slim`을 주면 백그라운드 서비스를 끈 슬림 시뮬레이터에서 돌아요

![① --slim을 주면 백그라운드 서비스를 끈 슬림 시뮬레이터에서 돌아요](images/overview-1.svg)

```text
시뮬레이터 한 대 (SimSlim README 보고치)
기본 시뮬레이터  프로세스 258개 · 메모리 4.0GB  ──simslim on──▶  슬림 시뮬레이터  프로세스 70개 · 메모리 0.9GB
기대 효과: 같은 맥에서 시뮬레이터 메모리 · 발열이 줄어요. qakit 명령 자체의 속도는 그대로예요
옵션을 안 주면 지금처럼 기본 시뮬레이터를 써요
```

- 수치는 SimSlim README가 M1 Pro 16GB에서 잰 값이에요. 이 맥의 iPad Pro 11-inch (M5) · iOS 26.5에서는 프로세스 268 → 81개, 메모리 4.42 → 1.32GB였어요(근거 3).
- 이 기능은 Rust 이식과 상관없이 지금 파이썬 qakit에 먼저 들어가요.

### ② 처음 한 번만 만들고 적용하고, 그다음부터는 그대로 다시 써요

![② 처음 한 번만 만들고 적용하고, 그다음부터는 그대로 다시 써요](images/overview-2.svg)

```text
qakit run 시나리오             ──▶ iPhone 17 · 지금 그대로
qakit --slim run … (처음 1~2분) ──▶ simctl create → simslim on · iPhone 17 (qakit slim) 만들기
qakit --slim run … (두 번째부터) ──▶ iPhone 17 (qakit slim) 다시 씀
기본 시뮬레이터는 끄거나 바꾸지 않아요
슬림 시뮬레이터에는 앱 로그인을 한 번 다시 해요
```

- 슬림 시뮬레이터는 새로 만든 기기라서 앱이 없고 로그인 상태도 없어요. 첫 실행은 앱 설치와 로그인부터 시작해요.
- 첫 적용 시간은 README 기준 iOS 26.5에서 33초~2분 14초예요.

### ③ 옵션 하나가 시뮬레이터 이름을 바꿔서 기존 경로가 그대로 따라와요

![③ 옵션 하나가 시뮬레이터 이름을 바꿔서 기존 경로가 그대로 따라와요](images/overview-3.svg)

```text
find_workspace (simulator → … (qakit slim) · 설치 기록 이름 + -slim) ──▶ ensure_booted (없으면 만들고 적용 · 있으면 부팅만)
그대로 따라오는 명령: run · test · build-app · dump-ui · do · serve · bench · ui · mcp · doctor
하위 명령에 --slim을 넘겨요: ui가 띄우는 run · do, MCP가 부르는 명령, .mcp.json 인자
```

- 작업공간의 시뮬레이터 이름만 바꾸면 이름으로 기기를 찾는 기존 코드가 모두 슬림 시뮬레이터를 찾아요.
- ui에서 다른 작업공간으로 바꿀 때는 `--slim`을 넘기지 않아요. 그 작업공간은 기본 시뮬레이터로 열려요.

### ④ 조건이 안 맞으면 시뮬레이터를 바꾸지 않고 이유를 알리며 멈춰요

![④ 조건이 안 맞으면 시뮬레이터를 바꾸지 않고 이유를 알리며 멈춰요](images/overview-4.svg)

```text
멈추는 경우 (종료 코드 1, run은 2) — --slim과 함께
  simslim 없음 → brew install mobai-app/tap/simslim 안내
  iOS 18.5 미만 · --device 함께 · 안드로이드 작업공간
  simslim on 실패 → 방금 만든 시뮬레이터를 지워요
바꾸지 않는 것: 기본 시뮬레이터 · doctor --system JSON · 맥 앱 · Rust 이식 스펙(docs/01_rust-port)
simslim은 자동으로 설치하지 않아요 · 만드는 중 끊기면 임시 이름이라 다시 안 써요
```

- iOS 18.5보다 낮은 런타임은 재부팅하면 슬림 설정이 풀려서 막아요.
- `--device`와 함께 주면 실기기 목록을 띄우기 전에 멈춰요.

## 요약

SimSlim은 시뮬레이터 안에서 쓰지 않는 백그라운드 서비스를 꺼서 시뮬레이터 한 대의 메모리를 크게 줄이는 도구예요. 이번 작업은 지금 파이썬 qakit에 `--slim` 옵션을 더해, 이 옵션을 준 명령만 슬림 전용 시뮬레이터에서 돌게 해요. 옵션을 주지 않으면 지금과 똑같이 `qakit.yml`의 시뮬레이터를 쓰고 `simslim`을 부르지 않아요.

처음 `--slim`을 주면 qakit이 기본 시뮬레이터와 같은 기기 종류 · iOS 런타임으로 `<기본 이름> (qakit slim)`을 만들고 SimSlim을 적용해요. 두 번째부터는 그 시뮬레이터를 그대로 써요. `qakit ui --slim`을 열면 화면, 실행, 조작, AI 조작이 모두 슬림 시뮬레이터를 써요.

주요 예외와 실패 처리는 이래요.

- `simslim`이 설치되어 있지 않으면 설치 명령을 알리고 멈춰요. qakit이 대신 설치하지 않아요.
- iOS 런타임이 18.5보다 낮거나, `--device`와 함께 주거나, 안드로이드 작업공간이면 이유를 알리고 멈춰요.
- `simslim on`이 실패하면 방금 만든 시뮬레이터를 지우고 멈춰요. 만드는 도중 Ctrl-C로 끊기면 임시 이름의 시뮬레이터가 남고, 다음 `--slim` 때 지운 뒤 다시 만들어요.
- 슬림 시뮬레이터에는 앱과 로그인 상태가 없어요. 작업공간의 `sync`가 `off`나 `warn`이면 첫 `run`이 "설치되어 있지 않습니다"로 실패하니 `qakit --slim build-app`을 먼저 돌려요.

### 범위

- 한다: 전역 옵션 `--slim`, 슬림 시뮬레이터 만들기 · 다시 쓰기, 실패 때 멈추기, 슬림 시뮬레이터의 앱 설치 기록 분리를 넣어요.
- 한다: `qakit ui` · MCP가 띄우는 하위 명령과 `.mcp.json`에 `--slim`을 넘기고, `qakit doctor --slim`에 SimSlim 점검 줄을 더해요.
- 한다: `docs/commands.md`와 `skills/qa-kit` 안내에 옵션, 설치 명령, 첫 실행 로그인 안내를 더해요.
- 안 한다: 맥 앱 토글(Q2 추천), 안드로이드 에뮬레이터 슬림, 실기기, `qakit.yml` 기본값, SimSlim 자동 설치, 결과 폴더와 실행 기록에서 슬림 실행을 따로 구분하기예요.
- 안 한다: Rust 이식 스펙(`docs/01_rust-port`)을 고치는 일이에요. 그 스펙의 9단계는 이 기능과 같은 동작을 다루므로, 이식을 시작할 때 이 구현을 옮기는 일로 그 스펙을 최신화해요.

### 남은 결정

- Q1 SimSlim 기본 설정(모든 범주 끄기)을 그대로 쓰기를 추천해요. 끄면 푸시 알림과 유니버설 링크가 동작하지 않으니, 그런 시나리오는 `--slim` 없이 돌려요.
- Q2 맥 앱에는 이번에 슬림 토글을 두지 않기를 추천해요. 두기로 하면 앱 설정 화면과 앱이 qakit을 부르는 인자가 함께 바뀌어요.

### 확인 못 한 것

- 끈 범주 때문에 앱 기능이 달라지는지: 이 맥에서는 앱이 켜지고 첫 화면을 확인하는 시나리오만 돌렸어요. 푸시 알림 · 유니버설 링크 · 사진 선택기를 쓰는 시나리오는 슬림 시뮬레이터에서 실패할 수 있고, 그런 시나리오는 `--slim` 없이 돌려요(Q1).
- 장비 시뮬레이터가 필요한 확인용 작업공간 시나리오 세 개는 슬림 시뮬레이터에서 돌리지 않았어요. 앱 저장소의 `make run`이 켜져 있어야 해서 이번 확인 범위에서 뺐어요.

## 개념 정리

이 기능에서 계속 나오는 말이에요.

| 개념 | 한 줄 뜻 | 이 기능에서 왜 필요한가 | 자세한 곳 |
| --- | --- | --- | --- |
| SimSlim | MIT 라이선스의 Go 도구예요. 시뮬레이터 안 launchd에 서비스 끄기 설정을 남기고 재부팅해요. 맥 자체는 건드리지 않아요 | `--slim`이 이 도구의 `simslim on`으로 시뮬레이터를 가볍게 만들어요 | 근거 2 |
| 슬림 시뮬레이터 | 기본 시뮬레이터와 같은 기기 종류 · 런타임으로 따로 만든 `<기본 이름> (qakit slim)`이에요 | 기본 시뮬레이터를 바꾸지 않고 슬림과 기본을 재부팅 없이 오가요 | 아래 코드 · D-2 |
| 기본 시뮬레이터 | `qakit.yml`의 `simulator` 이름으로 찾은 기기예요. 같은 이름이 여럿이면 가장 최신 iOS를 골라요 | 슬림 시뮬레이터의 기기 종류 · 런타임 · 이름을 여기서 가져와요 | 근거 1 |
| 설치 기록 | 작업공간 상태 폴더의 `installed.json` · `installed-release.json`이에요. 앱을 다시 설치할지 이 기록으로 정해요 | 슬림 시뮬레이터는 `-slim`을 붙인 기록을 따로 써서 기본 시뮬레이터 기록과 섞이지 않아요 | 근거 1 |
| 임시 이름 | 만드는 중에만 쓰는 `<기본 이름> (qakit slim 만드는 중)`이에요 | 만들다 끊긴 시뮬레이터를 슬림 시뮬레이터로 잘못 쓰지 않아요 | D-9 |

### 코드로 보는 개념

#### 슬림 시뮬레이터

`--slim`을 처음 줄 때 qakit이 부르는 명령이에요(구현안).

```bash
# 기본 시뮬레이터의 기기 종류와 런타임으로 임시 이름의 시뮬레이터를 만들어요
xcrun simctl create "iPhone 17 (qakit slim 만드는 중)" com.apple.CoreSimulator.SimDeviceType.iPhone-17 com.apple.CoreSimulator.SimRuntime.iOS-26-5
# 끌 서비스를 적고 재부팅해요 (README: 끝나면 켜진 상태)
simslim on <udid>
# 성공하면 진짜 이름으로 바꿔요. 실패하면 xcrun simctl delete <udid>
xcrun simctl rename <udid> "iPhone 17 (qakit slim)"
```

- 기기 종류와 런타임 id는 `xcrun simctl list devices available -j`의 `deviceTypeIdentifier`와 런타임 키에서 읽어요. 위 값은 예시예요.
- 이 세 명령은 `~/.qakit/locks/slim-create.lock` 파일 잠금 안에서 돌아서, 두 실행이 동시에 만들지 않아요.

## 요구사항과 동작

옵션을 줄 때만 동작이 달라지고, 옵션을 주지 않으면 지금과 같아요.

| 번호 | 조건 | 결과 | 예외 · 비고 | 결정 |
| --- | --- | --- | --- | --- |
| R1 | iOS 작업공간에서 시뮬레이터를 쓰는 명령에 `--slim`을 줄 때(명령 앞뒤 어디든) | `<기본 이름> (qakit slim)`에서 실행해요. 출력과 종료 코드 규칙은 지금과 같고 시뮬레이터 이름만 달라요 | `qakit.yml`의 `simulator`가 udid여도 기본 시뮬레이터의 이름을 써요. `init` · `update` · `install-skill` · `doctor --system`처럼 작업공간 시뮬레이터를 쓰지 않는 명령에서는 아무 일도 하지 않아요 | D-2 · D-7 |
| R2 | 슬림 시뮬레이터가 없을 때 | 기본과 같은 기기 종류 · 런타임으로 임시 이름의 시뮬레이터를 만들고 `simslim on` 뒤 진짜 이름으로 바꿔요. 진행 줄을 보여 주고 상태를 다시 읽어 부팅을 기다려요 | 기본 시뮬레이터는 부팅 · 종료 · 변경하지 않아요. 동시에 두 실행이 와도 하나만 만들어요. 남아 있는 임시 이름 시뮬레이터는 먼저 지워요 | D-1 · D-9 |
| R3 | 슬림 시뮬레이터가 이미 있을 때 | 만들거나 다시 적용하지 않고 그대로 써요 | 슬림이 풀렸다고 의심되면 그 시뮬레이터를 지우면 다음 `--slim` 때 다시 만들어요 | D-8 |
| R4 | `--slim`을 주지 않을 때 | 지금과 같아요. `simslim`을 부르지 않고 기존 테스트가 그대로 통과해요 | — | D-3 |
| R5 | `--slim`과 함께 `simslim`이 없거나, 기본 시뮬레이터의 런타임이 iOS 18.5 미만이거나, `--device`를 주거나, 안드로이드 작업공간이거나, `simslim on`이 실패할 때 | 이유와 다음 할 일을 stderr에 쓰고 종료 코드 1(`run`은 2)로 끝나요. 슬림 시뮬레이터가 남지 않아요 | `--device` · 안드로이드 확인은 실기기 목록을 띄우기 전에 해요 | D-4 · D-5 |
| R6 | `qakit ui --slim`을 열 때 | 실시간 화면 · 실행 · 조작 · AI 조작이 슬림 시뮬레이터를 써요. ui가 띄우는 `run` · `do`와 MCP가 부르는 명령, `.mcp.json` 인자에 `--slim`이 붙어요 | `ui --slim`은 시작할 때 슬림 시뮬레이터를 준비해 부팅까지 해요(일반 ui는 찾기만 해요). 다른 작업공간으로 바꿀 때는 넘기지 않아요. MCP는 시작할 때 준비하지 않고, 못 찾으면 다음 호출에서 다시 찾아요 | D-10 · D-11 |
| R7 | 슬림 시뮬레이터의 앱 설치 상태를 정할 때 | 설치 기록 이름에 `-slim`을 붙여 기본 시뮬레이터 기록과 나눠요. 슬림 시뮬레이터를 새로 만들면 `-slim` 기록을 지워요 | `sync`가 `off` · `warn`이면 자동 설치하지 않아서 첫 `run`이 "설치되어 있지 않습니다"로 실패해요. 이때는 `qakit --slim build-app`을 먼저 돌려요. 기본 시뮬레이터 이름이 같은 작업공간끼리는 슬림 시뮬레이터를 같이 쓰고, 새로 만들 때는 만든 작업공간의 기록만 지워요 | D-7 · D-12 |
| R8 | `qakit doctor --slim`을 돌릴 때 | `simslim` 설치 여부와 슬림 시뮬레이터 상태를 줄마다 보여 줘요. 아직 없으면 "첫 `--slim` 실행 때 만들어요"로 알리고, 런타임이 기본 시뮬레이터와 다르면 지우고 다시 만들라고 안내해요 | `doctor --system` JSON은 바뀌지 않아요 | D-4 |
| R9 | 사용자가 문서나 AI 스킬로 옵션을 찾을 때 | `--slim`, 설치 명령, 첫 실행에 앱 설치와 로그인이 다시 필요하다는 안내가 있어요 | — | — |

## 구현 설계

![qakit --slim 아키텍처 변경 (안)](images/sim-slim-arch-plan.svg)

```text
범례 (안): + 추가   ~ 변경   - 삭제   (그대로) 바꾸지 않고 씀   지운 멤버는 [-…-]

맥 앱 App/Sources                     바뀌지 않음
CLI 입구 lib/qakit/90_update_main.py  ~ main()  전역 옵션 --slim · 하위 명령 뒤에서도 · SLIM_ARG 대입
작업공간 lib/qakit/00_base.py         ~ find_workspace  --device · 안드로이드면 먼저 멈춤 · simulator → <기본 이름> (qakit slim) · state_name + -slim
시뮬레이터 lib/qakit/10_device.py     ~ _ensure_booted  없고 slim이면 만들기로 · 만든 뒤 상태 다시 읽기
                                      + ensure_slim_simulator  임시 이름으로 create → simslim on → rename · 실패하면 delete · 설치 기록 지움 · 파일 잠금
서버 · AI 86_ui_server · 85_mcp_ai    ~ cmd_ui  시작 때 슬림 준비 · run · do에 --slim · 작업공간 바꾸기에는 안 넘김
                                      ~ MCP  시작 때 준비 안 함 · 못 찾으면 다음에 다시 · qakit 명령 · .mcp.json에 --slim
점검 30_setup.py                      ~ cmd_doctor  simslim · 슬림 시뮬레이터 · 런타임 차이 줄
바깥 도구 Homebrew · Xcode            + simslim  brew install mobai-app/tap/simslim
                                      (그대로) xcrun simctl  list · create · rename · boot · delete
테스트 tests                          + test_slim.py  옵션 · 만들기 · 멈춤
                                      + test_slim_ui.py  ui · MCP · doctor 전달
문서 · 스킬                           ~ commands.md · cli.md · SKILL.md  --slim · 설치 · 로그인 안내
실행기 ScenarioRunner · AutoID        바뀌지 않음

흐름: main() → find_workspace(SLIM_ARG), _ensure_booted → ensure_slim_simulator(없을 때), ensure_slim_simulator → simslim(on), cmd_ui → _ensure_booted(시작)
```

`--slim`은 `--device`와 같은 방식으로 받아요. 최상위에서는 `store_true`, 하위 명령 뒤에서는 `default=argparse.SUPPRESS`로 받아 최상위 값을 덮지 않아요. `find_workspace`가 작업공간의 시뮬레이터 이름을 슬림 이름으로 바꾸면 이름으로 기기를 찾는 기존 코드(bench, show, touch, do, sync, test, serve)가 그대로 슬림 시뮬레이터를 따라와요. 실제로 만드는 일은 `find_workspace`가 아니라 처음 부팅할 때 해서, 결과 보기처럼 시뮬레이터가 필요 없는 명령은 시뮬레이터를 만들지 않아요.

<details>
<summary>레이어별로 둘 것 보기</summary>

기준 커밋은 `fe914ac`예요. 새 이름은 모두 구현안이에요.

| 레이어 | 추가 | 변경 | 그대로 씀 |
| --- | --- | --- | --- |
| CLI 입구 | 전역 변수 `SLIM_ARG` | `lib/qakit/90_update_main.py:133-141` 전역 옵션, `:362-368` 하위 명령 루프, `:372-376` 전역 변수 대입 | 다른 옵션 |
| 작업공간 | `ws.slim` | `lib/qakit/00_base.py:325-341` `find_workspace`: `choose_device` 전에 조건 확인, 이름 · `state_name` 바꾸기 | `00_base.py:123-132` `fail()` |
| 시뮬레이터 | `ensure_slim_simulator`, 기본 시뮬레이터 정보(udid · 이름 · 기기 종류 · 런타임) 도우미 | `lib/qakit/10_device.py:37-47` `_ensure_booted`: 없고 슬림이면 만들기, 만든 뒤 상태 다시 읽기 | `10_device.py:5-19` `simulator_udid`, `:50-75` `sim_lock` |
| 서버 · AI | — | `lib/qakit/86_ui_server.py:95` 시작 때 준비, `:107` 하위 명령 인자에 `--slim`. `lib/qakit/85_mcp_ai.py:470-481` 못 찾으면 다음에 다시, `:513-514` · `:1156-1157` · `:1365-1366`에 `--slim` | `86_ui_server.py:40-49` 작업공간 바꾸기(넘기지 않음), `:948` `worktree-update` |
| 점검 | doctor의 SimSlim 줄 | `lib/qakit/30_setup.py:368-375` 시뮬레이터 점검 | `doctor --system` JSON |
| 상태 | — | — | `lib/qakit/40_results_sync.py:331-339` `load_state` · `save_state`(이름만 `-slim`) |
| 테스트 | `tests/test_slim.py`, `tests/test_slim_ui.py` | — | `tests/helpers.py`의 `load_qakit` · `make_workspace` |
| 문서 · 스킬 | — | `docs/commands.md:79-87` 전역 옵션 표, `skills/qa-kit/references/cli.md`, `skills/qa-kit/SKILL.md` | — |

</details>

<details>
<summary>되돌리기 어려운 선택의 대안 비교 보기</summary>

- SimSlim 의존 방식(D-1, 사용자 답)
  - `simslim` 명령 부르기(채택): 코드가 작고, iOS 버전마다 바뀌는 서비스 목록을 SimSlim이 관리해요. 사용자가 Homebrew 탭을 한 번 설치해야 해요.
  - 파이썬으로 직접 옮기기: 설치할 것이 없어요. 약 170개 서비스 목록과 문서에 없는 설정 형식을 따라가야 해요.
  - Go 바이너리를 저장소에 넣기: 설치할 것이 없어요. 서명과 버전 갱신을 우리가 해야 해요.
- 슬림과 기본 나누기(D-2, 사용자 답)
  - 슬림 전용 시뮬레이터(채택): 기본 시뮬레이터가 그대로이고 오갈 때 재부팅이 없어요. 디스크를 더 쓰고 로그인을 한 번 더 해요.
  - 같은 시뮬레이터에 켜고 끄기: 로그인이 그대로예요. 바꿀 때마다 재부팅이 들어가고, 실패하면 기본 시뮬레이터가 슬림으로 남아요.
- 반쯤 만든 시뮬레이터 막기(D-9)
  - 임시 이름으로 만들고 성공하면 이름 바꾸기(추천): 끊겨도 진짜 이름이 생기지 않아요. 남은 임시 이름은 다음에 지워요.
  - 실패할 때만 지우기: Ctrl-C나 강제 종료로 끊기면 슬림이 아닌 시뮬레이터가 진짜 이름으로 남아 계속 쓰여요.
  - 쓸 때마다 `simslim verify`로 확인: 출력 형식을 확인하지 못했고 매 실행에 호출이 하나 늘어요.

</details>

## 결정과 질문

### 결정

| 번호 | 결정 | 이유 |
| --- | --- | --- |
| D-1 | SimSlim은 Homebrew로 설치한 `simslim` 명령을 qakit이 불러요 | Go 도구라 라이브러리로 넣을 수 없고, 서비스 목록을 SimSlim이 관리해요. 사용자가 2026-12-08에 정했어요 |
| D-2 | 슬림 전용 시뮬레이터를 따로 만들어요 | `--slim`을 빼면 기본 시뮬레이터가 그대로예요. 사용자가 2026-12-08에 정했어요 |
| D-3 | `--slim` 옵션으로만 켜고 `qakit.yml` 기본값은 두지 않아요 | 안 쓰면 늘 기본 시뮬레이터라는 규칙이 단순해요. 사용자가 2026-12-08에 정했어요 |
| D-4 | `simslim`을 자동으로 설치하지 않고, `doctor --system` 항목도 더하지 않아요 | 바깥 탭 설치는 사용자가 정하고, 맥 앱이 읽는 JSON 형식을 그대로 둬요 |
| D-5 | iOS 시뮬레이터만 다뤄요 | SimSlim은 안드로이드 에뮬레이터와 실기기를 다루지 않아요 |
| D-6 | Rust 이식보다 먼저 지금 파이썬 qakit에 넣고, Rust 이식 스펙은 이번에 고치지 않아요 | 사용자가 2026-12-08에 정했어요. 메모리 · 발열 효과를 이식을 기다리지 않고 얻어요 |
| D-7 | 작업공간의 시뮬레이터 이름과 설치 기록 이름을 바꿔 기존 경로가 따라오게 해요 | 이름으로 찾는 호출 지점을 하나하나 고치지 않아도 돼요 |
| D-8 | 다시 쓸 때는 슬림 적용 여부를 확인하지 않아요 | 만들 때만 적용하고 실패하면 지우므로, 정상 경로에서는 늘 적용된 시뮬레이터만 남아요 |
| D-9 | 임시 이름으로 만들고 `simslim on`이 성공하면 진짜 이름으로 바꿔요 | 만드는 중 끊겨도 슬림이 아닌 시뮬레이터를 슬림으로 쓰지 않아요 |
| D-10 | ui에서 다른 작업공간으로 바꿀 때는 `--slim`을 넘기지 않아요 | 대상이 안드로이드일 수 있고, 이미 떠 있는 일반 ui를 작업공간 경로만으로 다시 쓰기 때문이에요 |
| D-11 | MCP는 시작할 때 슬림 시뮬레이터를 준비하지 않고, 못 찾으면 다음 호출에서 다시 찾아요 | 처음 만들 때 1~2분 동안 MCP가 응답하지 않으면 안 되고, 만들기는 `--slim`을 받은 하위 명령이 해요 |
| D-12 | 기본 시뮬레이터 이름이 같은 작업공간끼리 슬림 시뮬레이터 하나를 같이 쓰고, 새로 만들 때는 그 작업공간의 `-slim` 설치 기록만 지워요 | 기본 시뮬레이터도 지금 이름이 같으면 같이 써요. 다른 작업공간의 기록까지 찾아 지우려면 작업공간 목록이 필요해요. 그 작업공간에서 "설치되어 있지 않습니다"가 나오면 `qakit --slim build-app`으로 풀려요 |
| D-13 | `qakit ui --slim`이 시작할 때 슬림 시뮬레이터를 준비하는 부분은 단위 테스트 없이 4단계에서 눈으로 확인해요 | 그 부분은 `cmd_ui` 안에서 서버 전체와 함께 돌아서 따로 떼어 부를 수 없어요. 하위 명령 인자는 `qakit_child_args`로 빼서 테스트해요 |

### 질문

| 번호 | 질문 | 추천과 이유 | 답 |
| --- | --- | --- | --- |
| Q1 | SimSlim 기본 설정(모든 범주 끄기)을 쓸까요, 푸시 · 유니버설 링크 범주는 남길까요? | 기본 설정을 써요. 메모리가 가장 많이 줄어요. 푸시 알림이나 유니버설 링크를 확인하는 시나리오는 `--slim` 없이 돌려요. 남기기로 하면 `simslim on`에 `--except store,web`을 붙이고 메모리 감소가 줄어요 | — |
| Q2 | 맥 앱에도 슬림 토글을 둘까요? | 이번에는 두지 않아요. CLI와 ui에서 먼저 써 보고 필요하면 따로 기획해요. 두기로 하면 앱 설정 화면과 앱이 qakit을 부르는 인자가 바뀌어요 | — |

## 개발 체크리스트

<details>
<summary>구현 단계와 검증 명령 보기</summary>

검증 명령: `python3 -m unittest discover -s tests`(`.github/workflows/ci.yml:29`). 한 파일만 돌릴 때는 `python3 -m unittest discover -s tests -p '<파일>' -v`예요. 테스트는 `from helpers import …`로 불러와서 `tests.<모듈>` 형식으로는 돌지 않아요.

되돌릴 때는 마지막 단계부터 거꾸로 되돌려요. 2단계가 1단계의 `ws.slim`과 기본 시뮬레이터 도우미를 쓰기 때문이에요.

### 1. 옵션과 슬림 시뮬레이터 준비 (R1, R2, R3, R4, R5, R7)

대상: `lib/qakit/90_update_main.py`, `lib/qakit/00_base.py`, `lib/qakit/10_device.py`, `tests/test_slim.py`

건드리지 않을 것: `lib/qakit/86_ui_server.py`, `lib/qakit/85_mcp_ai.py`, `lib/qakit/30_setup.py`, `lib/qakit/40_results_sync.py`, 맥 앱, 실행기

완료 조건: `python3 -m unittest discover -s tests -p 'test_slim.py' -v` 종료 코드 0, 그리고 `python3 -m unittest discover -s tests` 종료 코드 0

- [x] 검사 먼저: `tests/test_slim.py`를 추가해요. `run`과 `shutil.which`를 가짜로 바꿔 시뮬레이터 없이 돌려요. 케이스는 `--slim` 앞뒤 위치, 이름과 설치 기록 이름, 없을 때 create → `simslim on` → rename 순서, 있을 때 다시 만들지 않기, 남은 임시 이름 지우기, `simslim` 없음 · iOS 18.3 · `--device` · 안드로이드에서 종료 코드 1과 create 안 부르기, `simslim on` 실패 때 delete, `--slim` 없을 때 `simslim` 안 부르기예요. 테스트마다 `SLIM_ARG`를 되돌려 다른 테스트에 번지지 않게 해요. 지금은 실패해야 해요. — 확인: 실패 `python3 -m unittest discover -s tests -p 'test_slim.py'` 종료 코드 1(`SLIM_ARG` 없음, 17개 오류) → 통과 종료 코드 0(17개) (`99bd3e5`)
- [x] `90_update_main.py`: 최상위 `--slim`(`store_true`)과 하위 명령 루프의 `--slim`(`default=argparse.SUPPRESS`)을 더하고 `SLIM_ARG`에 넣어요. — 확인: `python3 -m unittest discover -s tests -p 'test_slim.py' -v` 종료 코드 0(`Option` 3개), `bin/qakit run --help`에 `[--slim]` 표시 (`99bd3e5`)
- [x] `00_base.py`: `find_workspace`에서 `choose_device` 전에 `--device` · 안드로이드를 확인해 멈추고, `ws.slim`, 슬림 이름, `state_name + "-slim"`을 정해요. — 확인: `python3 -m unittest discover -s tests -p 'test_slim.py' -v` 종료 코드 0(`Workspace` 5개), 안드로이드 작업공간에서 `bin/qakit history --slim` 종료 코드 1 (`99bd3e5`)
- [x] `10_device.py`: 기본 시뮬레이터 정보 도우미와 `ensure_slim_simulator`(설치 확인, 18.5 확인, 파일 잠금, 임시 이름 정리, create · on · rename, 실패하면 delete, `-slim` 설치 기록 지우기)를 만들고 `_ensure_booted`가 만든 뒤 상태를 다시 읽게 해요. — 확인: `python3 -m unittest discover -s tests -p 'test_slim.py' -v` 종료 코드 0(`Create` 7개 · `Stock` 2개), `python3 -m unittest discover -s tests` 종료 코드 0(114개) (`99bd3e5`)

### 2. ui · MCP · doctor 전달 (R6, R8)

대상: `lib/qakit/86_ui_server.py`, `lib/qakit/85_mcp_ai.py`, `lib/qakit/30_setup.py`, `tests/test_slim_ui.py`

건드리지 않을 것: 1단계 파일(`90_update_main.py`, `00_base.py`, `10_device.py`), `86_ui_server.py:40-49` 작업공간 바꾸기, `doctor --system` JSON

완료 조건: `python3 -m unittest discover -s tests -p 'test_slim_ui.py' -v` 종료 코드 0, 그리고 `python3 -m unittest discover -s tests` 종료 코드 0

- [x] 검사 먼저: `tests/test_slim_ui.py`를 추가해요. 케이스는 ui 하위 명령 인자에 `--slim`, 작업공간 바꾸기 인자에 없음, MCP 명령 인자와 `.mcp.json` 인자에 `--slim`, 슬림일 때 MCP가 못 찾으면 다음 호출에서 다시 찾기, `doctor --slim`의 SimSlim 줄과 `doctor --system` JSON이 그대로인지예요. 지금은 실패해야 해요. — 확인: 실패 `python3 -m unittest discover -s tests -p 'test_slim_ui.py'` 종료 코드 1(13개 중 11개 실패) → 통과 종료 코드 0(13개) (`1fd21d5`)
- [x] `86_ui_server.py`: `ws.slim`이면 시작할 때 `ensure_booted`로 준비하고, `run` · `do` 하위 명령 인자에 `--slim`을 붙여요. — 확인: `python3 -m unittest discover -s tests -p 'test_slim_ui.py' -v` 종료 코드 0(`ChildArgs` 5개). 시작할 때 준비하는 부분은 4단계에서 `qakit ui --slim`으로 봐요(D-13) (`1fd21d5`)
- [x] `85_mcp_ai.py`: 하위 명령과 `.mcp.json` 인자에 `--slim`을 붙이고, 슬림일 때는 못 찾은 결과를 기억하지 않아요. — 확인: `python3 -m unittest discover -s tests -p 'test_slim_ui.py' -v` 종료 코드 0(`ChildArgs` · `McpUdid`) (`1fd21d5`)
- [x] `30_setup.py`: `doctor --slim`에 `simslim` 설치 여부, 슬림 시뮬레이터 상태, 런타임 차이 줄을 더해요. — 확인: `python3 -m unittest discover -s tests -p 'test_slim_ui.py' -v` 종료 코드 0(`Doctor` 6개), 실제 iOS 작업공간에서 `bin/qakit doctor --slim` 종료 코드 1(SimSlim 없음 줄과 "아직 없습니다" 줄), `doctor --system --json`의 키가 `--slim` 유무와 같음 (`1fd21d5`)

### 3. 문서 · 스킬 안내 (R9)

대상: `docs/commands.md`, `skills/qa-kit/references/cli.md`, `skills/qa-kit/SKILL.md`

건드리지 않을 것: `lib/`, `tests/`, `docs/01_rust-port/`

완료 조건: `grep -q -e '--slim' docs/commands.md && grep -q -e '--slim' skills/qa-kit/references/cli.md && grep -q -e '--slim' skills/qa-kit/SKILL.md && grep -q 'brew install mobai-app/tap/simslim' docs/commands.md` 종료 코드 0

- [x] 검사 먼저: 완료 조건 명령을 돌려 종료 코드 1을 봐요. — 확인: 실패 `grep -q -e '--slim' docs/commands.md && grep -q -e '--slim' skills/qa-kit/references/cli.md && grep -q -e '--slim' skills/qa-kit/SKILL.md && grep -q 'brew install mobai-app/tap/simslim' docs/commands.md` 종료 코드 1 → 통과 종료 코드 0 (`f0db3b8`)
- [x] `docs/commands.md` 전역 옵션 표에 `--slim`과 설치 명령, 첫 실행에 앱 설치와 로그인이 다시 필요하다는 안내를 더해요. — 확인: `grep -q -e '--slim' docs/commands.md && grep -q -e '--slim' skills/qa-kit/references/cli.md && grep -q -e '--slim' skills/qa-kit/SKILL.md && grep -q 'brew install mobai-app/tap/simslim' docs/commands.md` 종료 코드 0, 하고 싶은 것별 표에도 한 줄 더함 (`f0db3b8`)
- [x] `skills/qa-kit/references/cli.md`와 `SKILL.md`에 AI가 언제 `--slim`을 쓰는지(메모리를 아낄 때, 푸시 · 유니버설 링크 시나리오에는 쓰지 않기)를 적어요. — 확인: `grep -q -e '--slim' docs/commands.md && grep -q -e '--slim' skills/qa-kit/references/cli.md && grep -q -e '--slim' skills/qa-kit/SKILL.md && grep -q 'brew install mobai-app/tap/simslim' docs/commands.md` 종료 코드 0, `python3 -m unittest discover -s tests` 종료 코드 0(127개) (`f0db3b8`)

### 4. 실제 맥에서 통합 확인 (R1, R2, R3, R4)

대상: 코드 변경 없음. 이 맥의 Homebrew와 시뮬레이터

건드리지 않을 것: 저장소 파일 전부, 기본 시뮬레이터의 앱 데이터

완료 조건: `python3 -m unittest discover -s tests` 종료 코드 0, 그리고 시범 작업공간에서 `qakit --slim run <로그인이 필요 없는 시나리오>` 종료 코드 0

눈 확인: 첫 `--slim` 실행에 "슬림 시뮬레이터 만드는 중" 줄이 보이고, 두 번째 실행에는 보이지 않아야 해요. 이어서 옵션 없이 `qakit run <같은 시나리오>`가 기본 시뮬레이터에서 돌아야 해요. 공유 계정으로 로그인하면 다른 기기가 로그아웃될 수 있어서, 로그인이 필요한 시나리오는 사용자에게 먼저 물어요.

- [x] `brew install mobai-app/tap/simslim`으로 설치하고 `simslim --help`로 `on` · `measure`가 있는지 봐요. — 확인: `brew install mobai-app/tap/simslim` 종료 코드 0(simslim 0.15.0), 인자 없는 `simslim`의 사용법에 `on` · `off` · `measure` · `status`가 있음. `simslim on --help`는 지원하지 않아요(근거 3)
- [x] 완료 조건의 두 명령을 돌리고, 첫 실행 시간과 XCUITest가 도는지 기록해요. — 확인: `python3 -m unittest discover -s tests` 종료 코드 0(127개). 확인용 작업공간에서 `qakit --slim run <확인 시나리오>` 첫 실행 종료 코드 0(71초, 만들기 · 앱 빌드 · 설치 · XCUITest 포함, "만드는 중" 줄 있음), 두 번째 `run … --slim` 종료 코드 0(7.3초, 그 줄 없음), 옵션 없는 `run` 종료 코드 0(기본 시뮬레이터 부팅). `simslim status`가 기본 `0/173 … (stock)`, 슬림 `173/173 … (slim)`. 확인 시나리오는 작업공간 시나리오가 장비 시뮬레이터를 요구해서 첫 화면만 보는 한 단계짜리 임시 파일로 돌렸어요(`8a44b94`)
- [x] `qakit ui --slim`을 열어 실시간 화면과 실행이 슬림 시뮬레이터인지 눈으로 봐요(D-13). — 확인: `qakit ui --slim --no-open`을 띄우고 `curl … /api/info` 종료 코드 0, simulator 값 `iPad Pro 11-inch (M5) (qakit slim)`. `curl -X POST … /api/do`(`dump`) 종료 코드 0, 응답 code 0에 첫 화면 글자 `NO FIX`가 있음. 이번에 새로 생긴 `~/.qakit/serve/` 파일은 슬림 udid 것뿐이에요. `qakit --slim serve --stop` 종료 코드 0. 브라우저 화면은 열지 않고 API로 봤어요(`8a44b94`)
- [x] `simslim measure`로 슬림 시뮬레이터와 기본 시뮬레이터의 메모리를 재서 진행 기록에 남겨요. 기대값은 없고 기록만 해요. — 확인: `simslim measure <udid>` 종료 코드 0. 시나리오를 한 번 돌린 직후에는 기본 268개 · 4.42GB, 슬림 81개 · 1.32GB였어요. 켜기만 하고 앱을 돌리지 않았을 때는 기본 198개 · 2.83GB, 슬림 62개 · 792MB였어요(`8a44b94`)

</details>

## 근거 1. 이 저장소 코드 (`fe914ac`, 2026-12-08)

메인이 코드를 읽고 gp-review(opus · high)가 `파일:줄` 26개를 다시 대조했어요.

<details>
<summary>코드 근거 보기</summary>

| 항목 | 내용 | 근거 |
| --- | --- | --- |
| 시뮬레이터 이름 | `qakit.yml`의 `simulator`, 기본 "iPhone 17" | `lib/qakit/00_base.py:194` |
| 기기 찾기 | iOS 런타임 중 이름이나 udid가 같은 기기, 같은 이름이 여럿이면 가장 최신 런타임 | `lib/qakit/10_device.py:5-19` |
| 부팅 | 꺼져 있으면 `simctl boot`와 `bootstatus -b` | `lib/qakit/10_device.py:37-47` |
| 작업공간 | `DEVICE_ARG`면 `choose_device` 후 `state_name += "-device-<udid>"` | `lib/qakit/00_base.py:325-341` |
| 설치 기록 | `state_name` 기본 `installed` · `installed-release`, 상태 폴더의 `<이름>.json` | `lib/qakit/00_base.py:227-240`, `lib/qakit/40_results_sync.py:331-339` |
| 자동 설치 | 설치 기록 비교로 다시 설치할지 정하고, `sync: off` · `warn`이면 설치하지 않아요. 앱이 없으면 run이 "설치되어 있지 않습니다"로 실패 | `lib/qakit/40_results_sync.py:362-371`, `:569-573`, `lib/qakit/50_run_serve.py:589-591` |
| 전역 옵션 | 최상위 옵션, 하위 명령 루프의 `SUPPRESS`, 전역 변수 대입 | `lib/qakit/90_update_main.py:133-141`, `:362-368`, `:372-376` |
| ui | 시작 때 udid만 찾고 부팅하지 않음, 하위 명령 `build_args`, 작업공간 바꾸기는 경로로 기존 서버를 다시 씀 | `lib/qakit/86_ui_server.py:95`, `:107`, `:40-49` |
| MCP | 사진 찍을 때 처음 찾고 못 찾으면 `None`을 기억, 하위 명령과 `.mcp.json` 인자 | `lib/qakit/85_mcp_ai.py:458`, `:470-481`, `:513-514`, `:1156-1157`, `:1365-1366` |
| doctor | 시뮬레이터 이름으로 찾아 한 줄 점검 | `lib/qakit/30_setup.py:368-375` |
| 실패 | `fail()` 종료 코드 1, `run`은 2 | `lib/qakit/00_base.py:123-132` |
| 테스트 | `load_qakit()`이 모듈 하나를 함께 씀, `make_workspace()`, `mock.patch.object` 관례 | `tests/helpers.py:13-35`, `tests/test_direct.py:100-101` |
| CI 파이썬 | 맥 기본 python3 3.9로도 돌아서 3.10 이상 문법을 쓰지 않아요 | `.github/workflows/ci.yml:16`, `:29` |
| 이 맥 | iOS 26.5(23F77)만 설치, `simslim` 없음, `deviceTypeIdentifier` 필드 있음 | `xcrun simctl list runtimes`, `which simslim`, `xcrun simctl list devices available -j` |

</details>

## 근거 2. 웹 (2026-12-08)

메인이 web-fetch로 README와 pkg.go.dev를 읽었어요.

<details>
<summary>웹 조사 결과 보기</summary>

| 항목 | 내용 | 근거 |
| --- | --- | --- |
| 동작 | `simslim on`이 시뮬레이터 자기 launchd 데이터베이스에 서비스 끄기 설정을 쓰고 재부팅해요. 맥은 건드리지 않고 `off`로 되돌려요 | https://github.com/MobAI-App/simslim |
| 조건 | 재부팅 뒤에도 유지되는 런타임은 iOS 18.5부터예요. 지우기 · 다시 만들기 · 새 런타임은 기본 상태로 돌아가요 | https://github.com/MobAI-App/simslim |
| 효과 | M1 Pro 16GB 한 대 기준 프로세스 258 → 70, 메모리 4.0 → 0.9GB, 첫 적용 iOS 26.5에서 33초~2분 14초. README 보고치예요 | https://github.com/MobAI-App/simslim |
| 배포 | MIT, Go. `brew install mobai-app/tap/simslim` 또는 `go install` | https://github.com/MobAI-App/simslim |
| 버전 | v0.15.0(2026-11-17), v0.6.1(2026-08-03). v0.6.1에는 `--no-reboot` · `--preserve-boot-state` · `watch`가 없어요 | https://pkg.go.dev/github.com/mobai-app/simslim@v0.6.1 |
| 주의 | 끈 범주에 따라 Spotlight, 푸시(`apsd`), StoreKit, 유니버설 링크(`swcd`), 사진 · 연락처 선택기가 안 될 수 있어요. `--except`로 범주를 뺄 수 있어요 | https://github.com/MobAI-App/simslim |

</details>

## 근거 3. 이 맥에서 실제로 돌린 것 (2026-12-08)

메인이 확인용 앱 작업공간(iPad Pro 11-inch (M5), iOS 26.5)에서 직접 돌렸어요.

<details>
<summary>명령과 출력 보기</summary>

| 항목 | 내용 | 근거 |
| --- | --- | --- |
| 설치 | simslim 0.15.0, `/opt/homebrew/bin/simslim` | `brew install mobai-app/tap/simslim`, `simslim --version` |
| 첫 `--slim` 실행 | "슬림 시뮬레이터 만드는 중 (처음 한 번, 1~2분): iPad Pro 11-inch (M5) (qakit slim) ← iPad Pro 11-inch (M5) · iOS-26-5" 뒤 빌드 · 설치 · 통과, real 71.00초, 종료 코드 0. "시뮬레이터 부팅 중" 줄이 없어서 `simslim on`이 켜 둔 채 끝났어요 | `qakit --slim run <확인 시나리오>` |
| 두 번째 실행 | 만들기 없이 통과, real 7.30초, 종료 코드 0 | `qakit run <확인 시나리오> --slim` |
| 기본 시뮬레이터 | 옵션 없이 "시뮬레이터 부팅 중: iPad Pro 11-inch (M5)" 뒤 통과, 종료 코드 0 | `qakit run <확인 시나리오>` |
| 적용 상태 | 기본 `0/173 managed launchd labels disabled (stock)`, 슬림 `173/173 managed launchd labels disabled (slim)` | `simslim status <udid>` |
| 메모리 | 시나리오 직후: 기본 268 processes · 4.42 GB, 슬림 81 processes · 1.32 GB. 켜기만 했을 때: 기본 198 processes · 2.83 GB, 슬림 62 processes · 792 MB (모두 phys_footprint, 종료 코드 0) | `simslim measure <udid>` |
| ui | `/api/info`의 simulator가 슬림 이름(curl 종료 코드 0), `/api/do` dump 응답 code 0에 `NO FIX`가 있음(curl 종료 코드 0), 새로 생긴 `~/.qakit/serve/` 파일은 슬림 udid 것뿐, `qakit --slim serve --stop` 종료 코드 0 | `qakit ui --slim --no-open`, `curl` |
| 정리 | 확인 뒤 두 시뮬레이터를 껐어요. 슬림 시뮬레이터는 남겨 두었어요 | `xcrun simctl shutdown <udid>` |

</details>

## 진행과 이력

<details>
<summary>구현 기록과 버전 이력 보기</summary>

### 구현 기록 (`946121d`, 2026-12-08)

기준 커밋은 `fe914ac`예요. 4단계 뒤 README 사용법까지 넣은 diff예요.

![qakit --slim 구현 아키텍처 변경](images/sim-slim-arch.svg)

```text
맥 앱 App/Sources                     바뀌지 않음
CLI 입구 lib/qakit/90_update_main.py  ~ main()  전역 옵션 --slim · 하위 명령 뒤에서도 (SUPPRESS) · SLIM_ARG 대입
작업공간 lib/qakit/00_base.py         ~ find_workspace  SLIM_ARG면 --device 처리 전에 use_slim_simulator
                                      + use_slim_simulator  (기존 파일 안) 안드로이드 · --device면 멈춤 · simulator → … (qakit slim) · state_name + -slim
                                      ~ Workspace  slim · stock_simulator
시뮬레이터 lib/qakit/10_device.py     ~ _ensure_booted  없고 slim이면 ensure_slim_simulator
                                      + ensure_slim_simulator  (기존 파일 안) 임시 이름 create → simslim on → rename · 실패하면 delete · -slim 설치 기록 지움 · 파일 잠금
                                      + simulator_info · ios_runtime_version  (기존 파일 안) 기기 종류 · 런타임 · 18.5 비교
                                      (그대로) simulator_udid  이름으로 찾기 그대로
서버 · AI 86_ui_server · 85_mcp_ai    + qakit_child_args  (기존 파일 안) --build · --slim 하위 명령 인자
                                      ~ cmd_ui  --slim이면 시작 때 ensure_booted · run · do 인자 = qakit_child_args
                                      ~ McpSession · ai_command · mcp_install  udid: 슬림은 못 찾으면 다음에 다시 · qakit · MCP 설정 인자 = qakit_child_args
                                      (그대로) ui_server_for  작업공간 바꾸기: --slim 안 넘김
점검 30_setup.py                      + doctor_simulator  (기존 파일 안) SimSlim · 기본 · 슬림 시뮬레이터 · 런타임 차이
                                      ~ cmd_doctor  시뮬레이터 줄을 doctor_simulator로
바깥 도구 Homebrew · Xcode            (그대로) simslim  on <udid> (0.15.0, Homebrew)
                                      (그대로) xcrun simctl  list · create · rename · delete · boot
테스트 tests                          + test_slim.py  가짜 simctl · simslim으로 17개
                                      + test_slim_ui.py  ui · MCP · doctor 13개
문서 · 스킬                           ~ README.md  가벼운 시뮬레이터 (--slim) 절 · 자주 쓰는 명령 한 줄
                                      ~ docs/commands.md  하고 싶은 것별 한 줄 · 전역 옵션 --slim
                                      ~ skills/qa-kit/references/cli.md  전역 옵션 --slim 상세
                                      ~ skills/qa-kit/SKILL.md  AI가 --slim을 쓰는 때 · 로그인 먼저 묻기
실행기 ScenarioRunner · AutoID        바뀌지 않음

흐름: main() → find_workspace(SLIM_ARG), find_workspace → use_slim_simulator, _ensure_booted → ensure_slim_simulator(없을 때), ensure_slim_simulator → simslim(on), cmd_ui → _ensure_booted(시작), cmd_doctor → doctor_simulator
```

| 레이어 | 추가 | 변경 | 삭제 |
| --- | --- | --- | --- |
| CLI 입구 | — | `lib/qakit/90_update_main.py` | — |
| 작업공간 | — | `lib/qakit/00_base.py` | — |
| 시뮬레이터 | — | `lib/qakit/10_device.py` | — |
| 서버 · AI | — | `lib/qakit/86_ui_server.py`, `lib/qakit/85_mcp_ai.py` | — |
| 점검 | — | `lib/qakit/30_setup.py` | — |
| 테스트 | `tests/test_slim.py`, `tests/test_slim_ui.py` | — | — |
| 문서 · 스킬 | — | `README.md`, `docs/commands.md`, `skills/qa-kit/references/cli.md`, `skills/qa-kit/SKILL.md` | — |
| 맥 앱 · 실행기 | 바뀌지 않음 | 바뀌지 않음 | 바뀌지 않음 |

계획 밖 변경 (커밋 전, 추적하지 않는 파일):

| 파일 | 이유 | 결정 번호 |
| --- | --- | --- |
| `docs/01_rust-port/tech-spec.md` · `docs/01_rust-port/tech-spec.html` · `docs/01_rust-port/images/overview-1.svg` · `docs/01_rust-port/images/overview-2.svg` · `docs/01_rust-port/images/overview-3.svg` · `docs/01_rust-port/images/overview-4.svg` · `docs/01_rust-port/images/rust-port-arch-plan.json` · `docs/01_rust-port/images/rust-port-arch-plan.svg` · `docs/01_rust-port/images/wide-before-after.json` · `docs/01_rust-port/images/wide-before-after.svg` · `docs/01_rust-port/images/wide-stages.json` · `docs/01_rust-port/images/wide-stages.svg` | Rust 이식 기획 폴더예요. `feature/rust-port`에서 만든 뒤 커밋하지 않은 채 작업 트리에 남아 있어서 이 브랜치에는 커밋하지 않아요 | D-6 |

- 바꾸지 않고 쓴 것: `simulator_udid`, `sim_lock`, `fail()`, `run()`, `ui_server_for`(작업공간 바꾸기)예요.
- 연동한 것: `xcrun simctl`(list · create · rename · delete · boot)과 `simslim on`이에요. 단위 테스트는 가짜 명령으로 돌리고, 실제 `simslim` 0.15.0은 4단계에서 설치해 확인했어요(근거 3).
- 검증: `python3 -m unittest discover -s tests -p 'test_slim.py' -v` 종료 코드 0(17개), `python3 -m unittest discover -s tests -p 'test_slim_ui.py' -v` 종료 코드 0(13개), `python3 -m unittest discover -s tests` 종료 코드 0(127개, Python 3.9.6)이에요. 2단계 때 실제 iOS 작업공간의 `bin/qakit doctor --slim`은 SimSlim이 없어서 종료 코드 1이었어요. 문서 완료 조건 `grep -q -e '--slim' docs/commands.md && grep -q -e '--slim' skills/qa-kit/references/cli.md && grep -q -e '--slim' skills/qa-kit/SKILL.md && grep -q 'brew install mobai-app/tap/simslim' docs/commands.md`은 종료 코드 0이에요.
- 안과 달라진 점: 이름 바꾸기를 `find_workspace` 안이 아니라 새 함수 `use_slim_simulator`로 뺐어요. 작업공간끼리 슬림 시뮬레이터를 같이 쓰는 경우를 D-12로 정했어요. 하위 명령 인자는 `qakit_child_args`, doctor 시뮬레이터 줄은 `doctor_simulator`로 빼서 테스트했고, 기존 `--build` 인자 세 곳도 이 함수를 써요. ui 시작 부분은 D-13대로 4단계에서 봐요.

### 진행 기록

- 2026-12-08: Rust 이식 스펙을 쓰던 중 사용자가 SimSlim을 먼저 파이썬 qakit에 넣는 별도 기획을 요청했어요. 저장소 코드는 메인이 직접 읽었고, 웹은 web-fetch로 README와 pkg.go.dev를 읽었어요. 다른 앱 조사는 기준 앱이 없어서 띄우지 않았어요.
- 2026-12-08: 작은 기능이라 계획은 메인이 세웠어요. Rust 이식 스펙의 SimSlim 질문 세 개에 사용자가 고른 답을 D-1 · D-2 · D-3으로 옮겼어요.
- 2026-12-08: 검토: 어긋남 7건 중 7건 반영(판정: 어긋남 7 · 애매 12 · 대조 못 함 3). 애매 중 `--device` 확인 순서, 만들다 끊긴 경우, 만든 뒤 상태 다시 읽기, 런타임 차이 안내, udid로 적은 시뮬레이터, 작업공간을 안 쓰는 명령, 테스트끼리 영향, ui 시작 때 부팅을 반영했어요.
- 2026-12-08: 사용자가 구현을 승인했어요(1단계부터, 단계마다 커밋). develop `fe914ac`에서 `feature/sim-slim`을 땄어요.
- 2026-12-08: 1단계를 끝냈어요(`99bd3e5`). Q1은 답이 오기 전이라 추천안대로 `simslim on`에 범주 옵션을 붙이지 않았어요.
- 2026-12-08: 2단계를 끝냈어요(`1fd21d5`).
- 2026-12-08: 3단계를 끝냈어요(`f0db3b8`).
- 2026-12-08: 사용자가 SimSlim 설치와 확인용 작업공간에서 확인하는 것을 허락했어요. 4단계를 끝냈어요(코드 변경 없음, `8a44b94` 기준). 확인용 작업공간에 결과 폴더 세 개와 실행 기록이 남았어요.
- 2026-12-08: 사용자가 README와 PR에 사용법을 넣어 달라고 했어요. README에 「가벼운 시뮬레이터 (`--slim`)」 절을 더했어요(`946121d`). 머지 전에 확인용 작업공간 이름을 일반 말로 바꿨어요.

### 버전 히스토리

| 날짜 | 내용 |
| --- | --- |
| 2026-12-08 | 처음 작성(기획) |
| 2026-12-08 | 1단계 구현 반영, D-12 추가 |
| 2026-12-08 | 2단계 구현 반영, D-13 추가, 4단계에 ui 확인 항목 추가 |
| 2026-12-08 | 3단계 문서 · 스킬 안내 반영 |
| 2026-12-08 | 4단계 실제 맥 확인, 근거 3 추가, 확인 못 한 것 정리 |
| 2026-12-08 | README 사용법을 구현 기록에 반영, 확인용 작업공간 이름을 일반 말로 바꿈 |

</details>
