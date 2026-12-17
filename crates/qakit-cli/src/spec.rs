//! qakit 명령 트리 (`lib/qakit/90_update_main.py` `main()`의 argparse 정의를 그대로 옮긴 표, R3 · D-7 · D-40).
//!
//! 옵션 이름 순서 · dest · 기본값 · metavar · 도움말 글이 파이썬과 같아야 오류 문구와 `-h`가 같아요.
//! 이 표로 [`crate::argparse`]가 인자를 읽고 도움말을 만들어요. 새 옵션은 파이썬 `add_argument`처럼 더해요.

use serde_json::json;

use crate::argparse::{Nargs, Parser, SubParser};

fn sub(name: &'static str, help: Option<&'static str>, parser: Parser) -> SubParser {
    SubParser { name, help, parser }
}

pub fn qakit() -> Parser {
    let mut p = Parser::new("qakit", Some("AI용 XCUITest 도구"));
    p.version(&["--version"])
        .help("버전(과 설치 폴더의 git 브랜치) 표시");
    p.opt(&["-w", "--workspace"])
        .help("작업공간 경로 (기본: 현재 폴더에서 qakit.yml 탐색)");
    p.opt(&["--app"])
        .help("앱 경로 일시 지정 (다른 워크트리/브랜치 폴더 검증용)");
    p.opt(&["--build"])
        .choices(&["debug", "release"])
        .help("빌드 종류 (기본 debug = qakit.yml app.configuration, release = app.release.configuration 기본 Release. ui는 주지 않으면 그 작업공간에서 마지막으로 연 빌드)");
    p.opt(&["--device"])
        .optional("select")
        .metavar("기기")
        .help(
        "실기기에서 실행: select(방향키로 고르기, 값 생략 시) · last(지난번 기기) · <기기 이름>",
    );
    p.flag(&["--slim"])
        .default(json!(null))
        .help("SimSlim으로 백그라운드 서비스를 끈 슬림 시뮬레이터에서 실행 — iOS 시뮬레이터의 기본 (simslim이 있으면). 직접 주면 슬림을 못 쓸 때 멈춤 · brew install mobai-app/tap/simslim");
    p.flag_false(&["--no-slim"])
        .dest("slim")
        .help("슬림 시뮬레이터를 쓰지 않고 qakit.yml의 기본 시뮬레이터에서 실행 (푸시 알림 · 유니버설 링크 시나리오 등)");
    p.opt(&["--secrets"])
        .help("비밀값 파일 직접 지정 (기본: qakit.yml의 secrets). 계정을 바꿔 돌릴 때");
    p.subparsers(
        "command",
        vec![
            sub("init", Some("작업공간 생성"), init()),
            sub("install-skill", Some("AI 스킬(Claude Code·Codex)과 qakit 명령 설치"), install_skill()),
            sub("serve", Some("상주 실행기: 실행기를 띄워 두고 qakit do로 바로 실행 (시뮬레이터)"), serve()),
            sub("do", Some("시나리오 단계 하나를 바로 실행 (상주 실행기, 없으면 띄움). 예) qakit do 'tap: X' / dump / launch / reset"), do_()),
            sub("touch", Some("시뮬레이터에 터치 신호를 직접 넣기 (확인용, AI QA 직접 터치). 좌표는 화면 대비 0~1. 누른 뒤 화면이 그대로면 알림. 예) qakit touch tap 0.5 0.9"), touch()),
            sub("coverage", Some("앱 ID 중 시나리오가 쓰는 것 (화면별). --unused: 안 쓴 ID까지, --json"), coverage()),
            sub("mcp", Some("AI(Claude Code·Codex)가 앱을 직접 QA하는 MCP 서버 (stdio). install --claude|--codex로 등록"), mcp()),
            // 파이썬은 웹 화면 문구였어요. 7단계부터 앱 창으로 열어서 문구를 바꿨어요.
            sub("ui", Some("QA Kit 앱 창으로 열기 (결과 보기 + 시뮬레이터 라이브 화면)"), ui()),
            sub("show", Some("시뮬레이터 화면(Device Hub / Simulator)을 띄우고 앱 실행 — 로그인 등 직접 만질 때"), show()),
            sub("update", Some("도구를 최신 버전으로 받기 (설치 폴더 git fast-forward)"), update()),
            sub("doctor", Some("환경 점검"), doctor()),
            sub("build-app", Some("대상 앱 빌드 + 설치 + 권한 허용"), build_app()),
            sub("swiftui-ids", Some("SwiftUI ID 삽입 도구: 목록 보기 / 손으로 삽입 / 복원"), swiftui_ids()),
            sub("sync", Some("앱 변경 반영: 재빌드·설치 + ID 재생성 + 테스트 코드 컴파일 확인"), sync()),
            sub("worktree-update", Some("QA 워크트리를 따라갈 브랜치(기본 develop)의 최신 커밋으로 (merge, push 안 함)"), worktree_update()),
            sub("gen-ids", Some("앱 소스에서 ID 상수(QAIDs.swift) 생성"), gen_ids()),
            sub("dump-ui", Some("화면 구조를 텍스트로 저장"), dump_ui()),
            sub("test", Some("UI 테스트 실행"), test_()),
            sub("run", Some("시나리오 파일(.qa.yml) 실행 — Swift 테스트 없이"), run()),
            sub("check", Some("시나리오 형식·ID 정적 검사 (실행 없이)"), check()),
            sub("save", Some("결과물 목록·해시 기록(qa.lock.json) + 보관소 복사"), save()),
            sub("restore", Some("AI 없이 복구 (생성물 재생성·앱 설치·해시 확인)"), restore()),
            sub("readme", Some("QA 폴더 README.md의 QA 목록을 지금 상태로 갱신"), readme()),
            sub("history", Some("실행 기록 보기"), history()),
            sub("summarize", Some("실패 원인 요약"), summarize()),
            sub("android", Some("안드로이드: SDK·에뮬레이터 설치(setup), 점검, 부팅, 지금 화면 파악(screen·dump), 로그(logs)"), android()),
        ],
    );
    p
}

fn init() -> Parser {
    let mut p = Parser::new("qakit init", None);
    p.func = Some("cmd_init");
    p.pos("project", Nargs::One)
        .help("앱 프로젝트 경로 (.xcodeproj/.xcworkspace 또는 그 폴더)");
    p.opt(&["--name"])
        .help("작업공간 이름 (기본: 프로젝트 폴더 이름)");
    p.opt(&["--dir"])
        .help("작업공간 경로 (기본: <프로젝트 상위>/qa-workspaces/<이름>)");
    p.opt(&["--scheme"]).help("scheme 직접 지정");
    p.opt(&["--simulator"]).help("시뮬레이터 이름");
    p.flag(&["--force"])
        .help("템플릿 파일 덮어쓰기 (Flows/ 테스트는 유지)");
    p.flag(&["--in-project"])
        .help("앱 프로젝트 안 QA/ 폴더에 만들기");
    p.flag(&["--git-exclude"])
        .help("QA/를 이 PC에서만 git 무시 (.git/info/exclude)");
    p.flag(&["--worktree"])
        .help("QA 전용 워크트리(<레포>-qa, 브랜치 qa/workspace)를 만들고 그 안 QA/에 작업공간 생성 (권장)");
    p.opt(&["--worktree-dir"]).help("워크트리 위치 직접 지정");
    p.opt(&["--branch"])
        .help("워크트리 브랜치 (기본 qa/workspace)");
    p.opt(&["--base"])
        .help("새 브랜치를 딸 기준 (기본 develop, 없으면 HEAD)");
    anywhere(&mut p);
    p
}

fn install_skill() -> Parser {
    let mut p = Parser::new("qakit install-skill", None);
    p.func = Some("cmd_install_skill");
    p.flag(&["--uninstall"]).help("설치한 링크 제거");
    anywhere(&mut p);
    p
}

fn serve() -> Parser {
    let mut p = Parser::new("qakit serve", None);
    p.func = Some("cmd_serve");
    p.flag(&["--stop"]).help("멈추기");
    p.flag(&["--status"]).help("상태 보기");
    p.opt(&["--idle"])
        .int()
        .default(json!(1800))
        .help("명령이 없으면 스스로 끝내는 시간(초, 기본 1800)");
    p.flag(&["--no-launch"]).help("시작할 때 앱을 띄우지 않음");
    p.group(&["--stop", "--status"], false);
    anywhere(&mut p);
    p
}

fn do_() -> Parser {
    let mut p = Parser::new("qakit do", None);
    p.func = Some("cmd_do");
    p.pos("step", Nargs::Plus)
        .help("단계(시나리오 문법) 또는 dump · launch · ping · reset · steps(기록 보기) · save <이름>(기록으로 시나리오 초안) · restore [이름](launch로 비운 이전 기록 되살리기)");
    p.flag(&["--force"])
        .help("save: 같은 이름의 시나리오가 있어도 덮어씀");
    p.flag(&["--no-record"])
        .help("통과해도 기록하지 않음 (확인용 — AI QA 직접 터치가 씀)");
    p.opt(&["--title"]).help("save: 시나리오 제목 (name:)");
    p.append(&["--tag"]).help("save: 태그 (여러 번)");
    p.opt(&["--start"])
        .metavar("공통단계")
        .help("save: 맨 앞에 use: <공통단계> (예: home)");
    p.opt(&["--timeout"])
        .int()
        .default(json!(120))
        .help("이 시간(초) 안에 안 끝나면 실행기를 멈춤 (기본 120)");
    p.opt(&["--settle"])
        .float()
        .default(json!(0.5))
        .help("dump 전에 기다릴 시간(초)");
    anywhere(&mut p);
    p
}

fn touch() -> Parser {
    let mut p = Parser::new("qakit touch", None);
    p.func = Some("cmd_touch");
    p.pos("action", Nargs::Plus)
        .help("tap x y [ms] · press x y 초 · swipe x1 y1 x2 y2 초 · ping");
    anywhere(&mut p);
    p
}

fn coverage() -> Parser {
    let mut p = Parser::new("qakit coverage", None);
    p.func = Some("cmd_coverage");
    p.flag(&["--unused"]).help("화면마다 안 쓴 ID도 보여 줌");
    p.flag(&["--json"]);
    anywhere(&mut p);
    p
}

fn mcp() -> Parser {
    let mut p = Parser::new("qakit mcp", None);
    p.func = Some("cmd_mcp");
    p.pos("action", Nargs::Optional)
        .choices(&["serve", "install"])
        .default(json!("serve"));
    p.flag(&["--claude"])
        .help("install: 작업공간 .mcp.json에 등록 (Claude Code)");
    p.flag(&["--codex"])
        .help("install: codex mcp add (없으면 config.toml 내용 출력)");
    anywhere(&mut p);
    p
}

fn ui() -> Parser {
    let mut p = Parser::new("qakit ui", None);
    p.func = Some("cmd_ui");
    p.opt(&["--port"])
        .int()
        .default(json!(0))
        .help("쓰지 않음 (예전 웹 화면 옵션, 받기만 함)");
    p.flag(&["--no-open"])
        .help("쓰지 않음 (예전 웹 화면 옵션, 받기만 함)");
    anywhere(&mut p);
    p
}

fn show() -> Parser {
    let mut p = Parser::new("qakit show", None);
    p.func = Some("cmd_show");
    p.flag(&["--no-launch"]).help("앱은 실행하지 않음");
    anywhere(&mut p);
    p
}

fn update() -> Parser {
    let mut p = Parser::new("qakit update", None);
    p.func = Some("cmd_update");
    p.flag(&["--check"]).help("새 버전이 있는지만 확인");
    anywhere(&mut p);
    p
}

fn doctor() -> Parser {
    let mut p = Parser::new("qakit doctor", None);
    p.func = Some("cmd_doctor");
    p.flag(&["--system"])
        .help("작업공간 없이 이 맥의 도구만 (Xcode·xcodegen·AI·안드로이드)");
    p.flag(&["--json"])
        .help("--system 결과를 JSON으로 (맥 앱이 읽음)");
    p.opt(&["--timeout"])
        .int()
        .default(json!(20))
        .help("바깥 도구(xcodebuild·simctl 등) 하나를 기다리는 최대 초 (기본 20) — 넘기면 그 항목만 '확인 못 함'");
    anywhere(&mut p);
    p
}

fn build_app() -> Parser {
    let mut p = Parser::new("qakit build-app", None);
    p.func = Some("cmd_build_app");
    anywhere(&mut p);
    p
}

fn swiftui_ids() -> Parser {
    let mut p = Parser::new("qakit swiftui-ids", None);
    p.func = Some("cmd_swiftui_ids");
    p.flag(&["--list"]).help("삽입될 ID 목록 (소스 수정 없음)");
    p.flag(&["--insert"])
        .help("워크트리 소스에 삽입한 채 둔다 (diff 확인용. 끝나면 --restore)");
    p.flag(&["--restore"]).help("삽입을 되돌린다");
    p.group(&["--list", "--insert", "--restore"], true);
    anywhere(&mut p);
    p
}

fn sync() -> Parser {
    let mut p = Parser::new("qakit sync", None);
    p.func = Some("cmd_sync");
    p.flag(&["--rebuild"]).help("변경이 없어도 앱 재빌드");
    p.flag(&["--skip-build"])
        .help("앱 빌드 생략 (ID 재생성·컴파일 확인만)");
    anywhere(&mut p);
    p
}

fn worktree_update() -> Parser {
    let mut p = Parser::new("qakit worktree-update", None);
    p.func = Some("cmd_worktree_update");
    p.opt(&["--from"])
        .dest("base")
        .help("따라갈 브랜치 (기본: qakit.yml worktree.base, 없으면 develop)");
    p.flag(&["--check"]).help("뒤처졌는지만 확인");
    anywhere(&mut p);
    p
}

fn gen_ids() -> Parser {
    let mut p = Parser::new("qakit gen-ids", None);
    p.func = Some("cmd_gen_ids");
    p.flag(&["--verify"]).help("저장된 화면 덤프와 비교");
    anywhere(&mut p);
    p
}

fn dump_ui() -> Parser {
    let mut p = Parser::new("qakit dump-ui", None);
    p.func = Some("cmd_dump_ui");
    p.flag(&["--attach"])
        .help("앱을 새로 띄우지 않고 지금 화면을 덤프");
    p.opt(&["--settle"])
        .float()
        .default(json!(3))
        .help("덤프 전 대기 초 (기본 3)");
    p.opt(&["--wait-id"])
        .help("이 ID가 나타날 때까지 기다린 뒤 덤프");
    p.flag(&["--print"]).help("덤프 내용을 바로 출력");
    anywhere(&mut p);
    p
}

fn test_() -> Parser {
    let mut p = Parser::new("qakit test", None);
    p.func = Some("cmd_test");
    p.pos("filters", Nargs::Star)
        .help("예) LoginFlowTests 또는 LoginFlowTests/test_ensureLoggedIn");
    p.flag(&["--reset"])
        .help("실행 전 앱 재설치 + 키체인 초기화 (로그아웃 상태)");
    anywhere(&mut p);
    p
}

fn run() -> Parser {
    let mut p = Parser::new("qakit run", None);
    p.func = Some("cmd_run");
    p.pos("scenario", Nargs::Star)
        .help("scenarios/<이름>.qa.yml의 이름·파일 경로, 여러 개 가능. 패턴은 따옴표로: 'home-*'. 비우면 --tag로 고름");
    p.append(&["--tag"])
        .metavar("태그")
        .help("이 태그가 있는 시나리오만 (여러 번 가능, 하나라도 있으면)");
    p.append(&["--exclude-tag"])
        .metavar("태그")
        .help("이 태그가 있는 시나리오는 뺌 (--tag보다 우선)");
    p.opt(&["--junit"])
        .metavar("파일")
        .help("JUnit XML 보고서를 이 경로에 씀 (CI용)");
    p.flag(&["--precheck"])
        .help("하나만 돌릴 때도 qakit.yml의 precheck: 단계로 먼저 확인");
    p.flag(&["--no-precheck"])
        .help("여러 개 실행 전 사전 확인(precheck:)을 건너뜀");
    p.flag(&["--reset"])
        .help("실행 전 앱 재설치 + 키체인 초기화");
    p.flag(&["--fail-fast"])
        .help("여러 개 실행: 첫 실패에서 멈춤");
    p.flag(&["--keep-going"])
        .help("여러 개 실행: 같은 원인으로 연속 실패해도 끝까지 (기본은 2번 연속이면 멈춤)");
    p.flag(&["--no-check"]).help("ID 정적 검사 실패해도 실행");
    p.opt(&["--bench"])
        .metavar("시간")
        .help("시나리오가 끝난 화면 그대로 이 시간 동안 CPU·메모리 + 함수별 CPU(sample) 기록. 단위 필수: 30s·5m·1h·1h30m (30초·5분·1시간도 됨)");
    p.flag(&["--no-profile"])
        .help("--bench에서 함수별 CPU(sample) 없이 CPU·메모리만 기록");
    p.append(&["--var"]).metavar("KEY=VALUE").help(
        "시나리오 변수 지정 (vars 기본값을 덮어씀, 여러 번 가능). 예) --var ship=\"ULTRA FOREST\"",
    );
    p.flag(&["--serve"])
        .help("상주 실행기로 실행 (없으면 띄움). 떠 있으면 지정하지 않아도 씀");
    p.flag(&["--no-serve"])
        .help("상주 실행기가 떠 있어도 xcodebuild로 실행 (상주 실행기는 멈춤)");
    p.opt(&["--timeout"])
        .int()
        .default(json!(600))
        .help("상주 실행기로 돌 때 이 시간(초) 안에 안 끝나면 멈춤 (기본 600)");
    p.flag(&["--reuse-app"])
        .help("앱이 이미 시작 화면(시나리오의 start: 조건)이면 다시 켜지 않음 (= launch: reuse). --reset이면 무시");
    p.opt(&["--video"])
        .choices(&["fail", "always", "off"])
        .default(json!("fail"))
        .help("화면 녹화: fail=실패하면 마지막 30초를 failure.mp4로 (기본), always=통과해도 video.mp4, off=안 함. 시뮬레이터만");
    p.group(&["--precheck", "--no-precheck"], false);
    p.group(&["--fail-fast", "--keep-going"], false);
    p.group(&["--serve", "--no-serve"], false);
    anywhere(&mut p);
    p
}

fn check() -> Parser {
    let mut p = Parser::new("qakit check", None);
    p.func = Some("cmd_check");
    p.pos("scenarios", Nargs::Star);
    anywhere(&mut p);
    p
}

fn save() -> Parser {
    let mut p = Parser::new("qakit save", None);
    p.func = Some("cmd_save");
    p.opt(&["-m", "--message"]).help("저장 메모");
    anywhere(&mut p);
    p
}

fn restore() -> Parser {
    let mut p = Parser::new("qakit restore", None);
    p.func = Some("cmd_restore");
    p.opt(&["--from"])
        .dest("from_name")
        .help("보관소(~/.qakit/archive)의 작업공간 이름에서 복사");
    p.opt(&["--to"]).help("--from으로 복사할 위치 (기본: ./QA)");
    p.flag(&["--force"]);
    anywhere(&mut p);
    p
}

fn readme() -> Parser {
    let mut p = Parser::new("qakit readme", None);
    p.func = Some("cmd_readme");
    anywhere(&mut p);
    p
}

fn history() -> Parser {
    let mut p = Parser::new("qakit history", None);
    p.func = Some("cmd_history");
    p.opt(&["-n"]).int().default(json!(20));
    p.opt(&["--test"]).help("이름에 이 글자가 들어간 것만");
    anywhere(&mut p);
    p
}

fn summarize() -> Parser {
    let mut p = Parser::new("qakit summarize", None);
    p.func = Some("cmd_summarize");
    p.pos("xcresult", Nargs::Optional)
        .help("xcresult 또는 실행 폴더 (기본: 마지막 실행)");
    anywhere(&mut p);
    p
}

fn android() -> Parser {
    let mut p = Parser::new("qakit android", None);
    p.subparsers(
        "android_command",
        vec![
            sub(
                "setup",
                Some("JDK 17·SDK·에뮬레이터·AVD 설치 (Android Studio 불필요)"),
                android_setup(),
            ),
            sub(
                "doctor",
                Some("안드로이드 도구·AVD·연결된 기기 점검"),
                android_doctor(),
            ),
            sub(
                "boot",
                Some("에뮬레이터 띄우기 (부팅 완료까지 기다림)"),
                android_boot(),
            ),
            sub(
                "rotate",
                Some("실행 중인 에뮬레이터 화면 방향 바꾸기"),
                android_rotate(),
            ),
            sub(
                "screen",
                Some("지금 화면의 앱·Activity·Fragment (빠름)"),
                android_screen(),
            ),
            sub(
                "dump",
                Some("지금 화면 구조를 텍스트로 (작업공간 없이, 앞에 있는 앱 기준)"),
                android_dump(),
            ),
            sub(
                "logs",
                Some("앱 로그 (uid로 거름) · 크래시·ANR · 네트워크(OkHttp) 요약"),
                android_logs(),
            ),
            sub(
                "frames",
                Some("(qakit ui 내부용) 실행기 화면 프레임 받기"),
                android_frames(),
            ),
        ],
    );
    anywhere(&mut p);
    p
}

fn android_setup() -> Parser {
    let mut p = Parser::new("qakit android setup", None);
    p.func = Some("cmd_android_setup");
    p.opt(&["--avd"]).help("만들 AVD 이름 (기본 qakit)");
    p.opt(&["--image"])
        .help("시스템 이미지 (기본 system-images;android-35;google_apis;arm64-v8a)");
    p.opt(&["--device-profile"])
        .default(json!("pixel_7"))
        .help("기기 모양 (기본 pixel_7, avdmanager list device)");
    p
}

fn android_doctor() -> Parser {
    let mut p = Parser::new("qakit android doctor", None);
    p.func = Some("cmd_android_doctor");
    p.opt(&["--timeout"])
        .int()
        .default(json!(20))
        .help("바깥 도구(adb·emulator 등) 하나를 기다리는 최대 초 (기본 20) — 넘기면 그 항목만 '확인 못 함'");
    p
}

fn android_boot() -> Parser {
    let mut p = Parser::new("qakit android boot", None);
    p.func = Some("cmd_android_boot");
    p.opt(&["--avd"]).help("AVD 이름 (기본 qakit)");
    p.flag(&["--headless"]).help("창 없이 (CI)");
    p.opt(&["--orientation", "-o"])
        .choices(&["landscape", "portrait", "auto"])
        .help("부팅 뒤 화면 방향 고정 (landscape: 가로, portrait: 세로, auto: 기기 회전 따름)");
    p.store_const(&["--landscape"], "landscape")
        .dest("orientation")
        .help("= --orientation landscape");
    p
}

fn android_rotate() -> Parser {
    let mut p = Parser::new("qakit android rotate", None);
    p.func = Some("cmd_android_rotate");
    p.pos("orientation", Nargs::One)
        .choices(&["landscape", "portrait", "auto"]);
    p.opt(&["--avd"]).help("여러 기기 중 이 AVD의 에뮬레이터");
    p
}

fn android_screen() -> Parser {
    let mut p = Parser::new("qakit android screen", None);
    p.func = Some("cmd_android_screen");
    p.opt(&["--avd"]).help("여러 기기 중 이 AVD의 에뮬레이터");
    p.flag(&["--json"]);
    p
}

fn android_dump() -> Parser {
    let mut p = Parser::new("qakit android dump", None);
    p.func = Some("cmd_android_dump");
    p.opt(&["--avd"]).help("여러 기기 중 이 AVD의 에뮬레이터");
    p.opt(&["--package"])
        .help("이 앱 기준으로 (기본: 앞에 있는 앱)");
    p.opt(&["--settle"])
        .float()
        .default(json!(0))
        .help("덤프 전 대기 초");
    p.opt(&["-o", "--out"]).help("파일로 저장");
    p.flag(&["--print"]).help("--out과 함께 화면에도 출력");
    p.flag(&["--json"]).help("요소 목록을 JSON으로");
    p
}

fn android_logs() -> Parser {
    let mut p = Parser::new("qakit android logs", None);
    p.func = Some("cmd_android_logs");
    p.opt(&["--avd"]).help("여러 기기 중 이 AVD의 에뮬레이터");
    p.opt(&["--package"])
        .help("이 앱 (기본: 작업공간 packageName, 없으면 앞에 있는 앱)");
    p.opt(&["--since"]).help("최근 이만큼 (30s, 10m, 2h)");
    p.opt(&["-n", "--lines"])
        .int()
        .default(json!(300))
        .help("--since 없을 때 마지막 몇 줄 (기본 300)");
    p.flag(&["-f", "--follow"]).help("실시간으로 계속 보기");
    p.opt(&["--level"])
        .choices(&["V", "D", "I", "W", "E", "F"])
        .help("이 수준 이상만 (W: 경고·오류)");
    p.opt(&["--grep"]).help("이 글자(정규식)가 들어간 줄만");
    p.flag(&["--crash"])
        .help("크래시·ANR만 (난독화 빌드는 mapping.txt로 복원)");
    p.flag(&["--net"])
        .help("네트워크(OkHttp 로그) 줄만 + 실패한 요청");
    p.flag(&["--json"]).help("요약을 JSON으로");
    p.opt(&["--build"])
        .choices(&["debug", "release"])
        .suppress()
        .help("빌드 종류 (기본 debug) — 어느 packageName의 로그인지");
    p
}

fn android_frames() -> Parser {
    let mut p = Parser::new("qakit android frames", None);
    p.func = Some("cmd_android_frames");
    p.opt(&["--port"]).int().required();
    p
}

/// 명령 앞뒤 어디에 써도 되는 `--build` · `--device` · `--slim` · `--no-slim` (하위 명령 쪽, 기본값 SUPPRESS).
fn anywhere(p: &mut Parser) {
    p.opt(&["--build"])
        .choices(&["debug", "release"])
        .suppress()
        .help("빌드 종류 (기본 debug)");
    p.opt(&["--device"])
        .optional("select")
        .suppress()
        .metavar("기기")
        .help("실기기에서 실행: select(방향키로 고르기, 값 생략 시) · last(지난번 기기) · <기기 이름>");
    p.flag(&["--slim"])
        .suppress()
        .help("SimSlim으로 백그라운드 서비스를 끈 슬림 시뮬레이터에서 실행 — iOS 시뮬레이터의 기본 (simslim이 있으면). 직접 주면 슬림을 못 쓸 때 멈춤 · brew install mobai-app/tap/simslim");
    p.flag_false(&["--no-slim"])
        .dest("slim")
        .suppress()
        .help("슬림 시뮬레이터를 쓰지 않고 qakit.yml의 기본 시뮬레이터에서 실행 (푸시 알림 · 유니버설 링크 시나리오 등)");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_has_func_and_unique_options() {
        fn walk(p: &Parser) {
            let mut seen = Vec::new();
            for a in &p.actions {
                for s in &a.option_strings {
                    assert!(!seen.contains(s), "{}: {s} 겹침", p.prog);
                    seen.push(*s);
                }
            }
            if p.subs.is_empty() {
                assert!(p.func.is_some(), "{}: func 없음", p.prog);
            }
            p.subs.iter().for_each(|s| walk(&s.parser));
        }
        walk(&qakit());
    }
}
