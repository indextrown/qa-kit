# 개발 · 기여

도구 자체를 고치는 사람을 위한 문서입니다.

[← README](../README.md)

## 레포 구조

> CLI와 맥 앱은 Rust예요 (`crates/`, 툴체인은 `rust-toolchain.toml`). 사용자는 커밋된 `bin/qakit`(universal 바이너리)을 그대로 써서 Rust가 없어도 돼요.
>
> - 테스트: `cargo test --workspace` (시뮬레이터 없이 도는 단위 테스트와 골든 — 시나리오 파서, 실패 제안, MCP, AI 세션, 앱 화면 모델). PR마다 GitHub Actions(`.github/workflows/ci.yml`)가 이것과 형식(`cargo fmt --check`) · clippy · `bin/qakit` 최신 여부 · 앱 번들을 확인해요.
> - CLI를 고쳤으면 `scripts/build-cli.sh`로 `bin/qakit`을 다시 만들어 함께 커밋해요 (`--check`: 지금 소스로 빌드됐는지만 확인). 바이너리에 소스 해시가 들어 있어서 소스와 다르면 CI가 알려요.
> - 맥 앱을 고칠 때: `cargo run -p qakit-app -- <작업공간>`으로 띄워요. 번들 · DMG는 `scripts/build-app.sh` · `scripts/build-dmg.sh`, 확인은 `scripts/check-bundle.sh` ([맥 앱](app.md#저장소에서-직접-만들기)).

<details>
<summary>폴더 구성 보기</summary>

```text
qa-kit/
├── bin/qakit                 CLI (커밋한 universal 바이너리, scripts/build-cli.sh로 만듦)
├── crates/
│   ├── qakit-core/           CLI · 앱이 함께 쓰는 본체: 작업공간 · 기기 · 빌드 · 실행 · 결과 · 저장 · MCP · AI · 실시간 화면 · 업데이트
│   │   └── src/tools/        gen-ids(앱 소스 → QAID 상수) · .qa.yml 파서 · 검사 · QA 폴더 README
│   ├── qakit-cli/            명령줄 입구 (인자 해석 · 명령 표) + 골든 테스트용 가짜 도구
│   └── qakit-app/            맥 앱 (gpui): 작업공간 창 · 화면들 · 기기 화면 줄기 · 설정 · 업데이트 · 메뉴 막대
├── tests/                    골든(예전 출력과 같은지) · 시나리오 예제 · 가짜 xcrun/adb
├── App/                      맥 앱 Info.plist · 아이콘 (번들 만들 때 씀)
├── AutoID/                   자동 ID 라이브러리 (시뮬레이터 주입용 dylib)
├── Sources/QAKit/            테스트용 Swift 라이브러리 (BasePage, QATestCase, QAWait …)
├── ScenarioRunner/           .qa.yml을 실행하는 범용 XCUITest 실행기
├── AndroidRunner/            안드로이드 실행기 (UiAutomator)
├── Tools/
│   ├── swiftui-ids/          SwiftUI ID 소스 삽입 (SwiftSyntax)
│   ├── simscreen/            실시간 화면 — CoreSimulator 화면 메모리 + 프레임 콜백 (비공개 API, docs/private-apis.md)
│   └── simtouch/             직접 터치 — SimulatorKit HID 주입 (비공개 API)
├── templates/workspace/      qakit init이 복사하는 작업공간 틀
├── skills/qa-kit/            AI 스킬 (SKILL.md + references)
├── scripts/
│   ├── build-cli.sh · source-hash.sh   bin/qakit 빌드 · 소스 해시
│   ├── build-autoid.sh       AutoID dylib 빌드
│   ├── build-app.sh · build-dmg.sh · check-bundle.sh · make-icon.swift   맥 앱 · DMG · 번들 확인 · 아이콘
│   ├── record-golden.sh      골든 다시 기록 (출력을 일부러 바꿨을 때)
│   ├── release.sh            develop → main 릴리스 (+ DMG 첨부)
│   ├── sim-probe.swift       시뮬레이터 포트 · 비공개 프로토콜 · 프레임 콜백 확인 (Xcode가 바뀌었을 때)
│   ├── objc-dump.swift       바이너리의 ObjC 클래스 · 메서드 · 변수 (비공개 API 조사)
│   └── macho-tools.swift     Swift 심볼 풀기 · 필드 이름 · 주소로 역어셈블 (비공개 API 조사)
└── docs/
    ├── PLAN.md               설계 · 진행 기록
    ├── private-apis.md       비공개 API (화면 메모리 · 프레임 콜백 · 터치 주입, 조사하는 법)
    ├── reverse-engineering.md  비공개 API 조사 방법 (역어셈블 · 로그 · XPC)
    └── gitflow.md            브랜치 규칙 · 기여 순서 (Git Flow)
```

</details>

---

## 기여하기

이 저장소는 **Git Flow**를 씁니다.

- 사용자는 `main`을 설치합니다.
- 개발은 `develop`에서 `feature/…` 브랜치 → PR로 합칩니다.
- PR마다 CI가 돌지만 시뮬레이터가 필요한 확인은 하지 않으니, PR 전에 [머지 전 확인](gitflow.md#머지-전-확인)을 직접 돌립니다.

자세한 순서: [docs/gitflow.md](gitflow.md)

---

## 검증 현황

<details>
<summary>검증한 앱과 결과 보기</summary>

| 앱 | 결과 |
|---|---|
| **앱 A** (UIKit + RxSwift + SnapKit, 로그인 있음) | 로그인 화면 ID 100%, 메인 92%. Swift 테스트 6개 통과. 시나리오 파일(초기화 → 로그인 → 검색 → 목록 등록·선택 → 설정 → 지도 확대, 71단계) 통과. QA 폴더 삭제 → AI 없이 복구 → 재실행 통과. 새 AI 세션이 스킬만 보고 Swift·시나리오 파일 테스트를 작성해 통과 |
| **앱 B** (UIKit, 리스트·탭바 위주) | 첫 화면 ID 100%. init → build → dump → 생성 ID 검증 → 테스트 2개 통과 |
| **앱 C** (SwiftUI + TCA, Tuist 모듈, 로그인 있음) | QA 워크트리에서 build-app이 SwiftUI ID 139개를 삽입·빌드·복원 (워크트리 깨끗). 로그인 화면 ID 100%, 온보딩 67%. `gen-ids --verify` 불일치 0. ID로 쓴 시나리오(온보딩 건너뛰기 → 로그인 화면) 통과 |

</details>
