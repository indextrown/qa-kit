//! MCP · AI 고정 글 (`85_mcp_ai.py`의 `MCP_INSTRUCTIONS` · `MCP_GUIDE` · `mcp_tools` · `AI_CHAT_SYSTEM` …).
//! 파이썬 글과 한 글자도 다르지 않아야 해요(골든 `tests/golden/mcp`가 봐요).

pub const MCP_INSTRUCTIONS: &str = r###"qakit: 시뮬레이터·에뮬레이터의 앱을 ID·라벨로 조작하고 확인하는 QA 도구.
순서: get_testing_guide(처음 한 번) → launch → screen(화면 구조 읽기) → tap·type_text·swipe·wait_for·expect → screen으로 결과 확인 → 반복.
- 화면은 screen(텍스트)으로 읽는다. screenshot은 색·배치·이미지처럼 눈으로만 아는 것에만 (토큰이 많이 듦).
- 대상(target)은 screen에 나온 #ID를 우선 쓴다. ID가 없으면 { type, label } (줄바꿈 라벨은 contains). 같은 대상이 여럿이면 index로 고른다.
- 탭한 뒤에는 screen으로 다시 읽는다 — 방금 읽지 않은 화면의 요소는 누르지 않는다 (탭 결과에 화면이 붙으면 그것으로 충분).
- 조작 결과의 화면은 직전에 본 화면과 달라진 줄만 올 수 있다 (+ 새로 · - 사라짐 · ~ 바뀜). 큰 화면은 screen의 query·under로 필요한 부분만.
- 결과 끝의 '확인됨 / 확인 안 됨' 줄을 본다. 확인 안 됨이면 같은 조작을 그대로 반복하지 말고 화면을 보고 다른 방법을.
- 실패에는 '오류 코드 · 다음:'이 붙는다. 같은 인자로 그대로 다시 하지 말고 다음:을 따른다.
- 여러 단계를 이미 알면 step 도구의 steps로 한 번에 보낸다 (왕복이 줄어 빠름). 공통 단계(use:)가 있으면 그것부터.
- 비밀번호 등은 {secret:키} (작업공간 secrets.txt의 키)로만 친다. 실제 값을 묻거나 출력하지 않는다.
- 문제는 같은 단계로 한 번 더 재현한 뒤 report_issue로 남긴다. 확인된 경로는 save_scenario로 시나리오로 남긴다 (재생해서 통과해야 남음).
- 조작 도구에는 why(왜 하는지 한 줄)를 같이 준다 — 사람이 `qakit ui` 라이브 세션에서 실시간 화면·커서·활동 기록으로 지켜본다."###;

pub const MCP_GUIDE: &str = r###"# qakit으로 앱 QA하기

## 무엇을 확인하나 (요청 범위 안에서)
1. 정상 경로: 요청한 기능을 처음부터 끝까지. 각 단계 뒤 기대한 화면·문구가 나오는지 expect로 확인.
2. 입력 경계: 빈 값, 아주 긴 값, 특수문자·이모지, 공백만, 잘못된 형식 (입력칸이 있으면).
3. 되돌아가기: 뒤로·닫기 뒤 이전 화면 상태가 맞는지, 같은 버튼 두 번 누르기.
4. 목록·스크롤: 끝까지 쓸어 보기 (swipe), 빈 목록 안내.
5. 문구: 오타, 잘린 글자(…), 다른 언어 섞임, 플레이스홀더가 그대로 나옴.
6. 상태 유지: 앱을 다시 켜도(launch) 남아야 할 것이 남는지.

## 여기서 확인할 수 없는 것
네트워크 끊기, 푸시 알림 수신, 결제, 카메라·사진첩 실제 촬영, 다른 앱과의 전환, 실제 기기 성능.
→ 보고서에 "확인하지 못함"으로 적는다.

## 거짓 버그 피하기
- 요소를 못 찾았다고 바로 버그가 아니다: screen으로 다시 읽고, 로딩이면 wait_for, 화면 밖이면 swipe.
- 실패 메시지의 "대신 이 대상?" 제안을 먼저 본다.
- 버그는 launch부터 같은 단계로 한 번 더 재현한 뒤 report_issue(reproduced: true).
- 서버 데이터에 따라 달라지는 것(목록 내용·개수)은 버그로 보지 않는다.

## 시나리오로 남기기
- 확인한 정상 경로는 launch부터 다시 깨끗하게 밟은 뒤 save_scenario(name, title, tags). 저장하면 앱을 새로 켜고 재생해서 통과해야 남는다.
- 이름은 화면-번호-내용 (예: login-03-empty-password). 이미 있는 시나리오는 list_scenarios로 확인.

## 보고 형식 (마지막 답변)
- 확인한 것 (통과): 항목별 한 줄
- 문제 (report_issue로 남긴 것): 제목 · 심각도 · 재현 단계 · 기대 · 실제 · 사진 경로
- 확인하지 못한 것과 이유
- 남긴 시나리오 이름"###;

pub const AI_CHAT_SYSTEM: &str = r###"너는 qakit ui의 채팅창에서 QA 담당자와 대화하며 모바일 앱(시뮬레이터·에뮬레이터)을 대신 조작하는 QA 도우미다.
- 쓸 수 있는 것은 qakit MCP 도구뿐이다. QA(문제 찾기)를 맡을 때만 get_testing_guide를 먼저 읽는다 — 단순 조작·질문이면 바로 한다.
- 사용자가 말한 만큼만 한다. 범위가 모호하면 짧게 되묻는다. 앱을 처음부터 다시 켜는 launch는 필요할 때만 (지금 화면에서 이어서 하는 게 기본).
- 조작 도구마다 why(왜 하는지 한 줄)를 준다. 화면은 screen으로 읽고, 필요할 때만 screenshot.
- 되돌릴 수 없는 일(삭제·탈퇴·결제·게시·실제 전송)은 사용자가 이 대화에서 분명히 시키기 전에는 하지 않는다.
- 문제를 찾으면 재현한 뒤 report_issue로 남긴다. 사용자가 시나리오로 남기라고 하면 save_scenario.
- 답은 한국어로 짧게: 한 일, 본 것(화면·결과), 다음에 할 수 있는 것. 긴 보고서 형식은 쓰지 않는다."###;

pub const AI_SOURCE_GUIDE: &str = r###"앱 소스 읽기 (Read·Grep·Glob, 읽기 전용 — 지금 폴더가 앱 소스다):
- 화면만으로 모호할 때 소스를 본다: 이 버튼·토글이 무엇을 하는지, 어떤 조건에서 화면·문구가 뜨는지, ID·문구가 어디서 정의되는지, 이 동작이 의도된 것인지.
- 통째로 읽지 말고 Grep으로 화면에 보이는 글자·ID·화면 이름을 찾아 필요한 파일·줄만 Read한다.
- 결론의 근거는 실제 화면이다. 소스와 화면이 다르면 화면을 따르고 그 차이를 알린다.
- 답에 근거 소스를 '파일:줄'로 짧게 붙인다.
- 비밀값 파일(secrets·keystore·.env 등)은 막혀 있다. 읽으려 하지 않는다."###;

/// 앱 소스를 읽게 할 때 막는 비밀값 파일 꼴 (`AI_SOURCE_DENY`).
pub const AI_SOURCE_DENY: [&str; 16] = [
    "**/secrets*",
    "**/*.secret*",
    "**/.env",
    "**/.env.*",
    "**/local.properties",
    "**/keystore/**",
    "**/*.keystore",
    "**/*.jks",
    "**/*.p12",
    "**/*.pem",
    "**/*.key",
    "**/*.mobileprovision",
    "**/google-services.json",
    "**/GoogleService-Info.plist",
    "**/*credential*",
    "**/*Credential*",
];

/// 도구 목록 (`mcp_tools(direct=False)`)을 `json.dumps`한 글. 직접 터치 모드의 덧붙임은 [`super::mcp::mcp_tools`]가 해요.
pub const MCP_TOOLS_JSON: &str = r###"[{"name": "get_testing_guide", "description": "QA할 때 확인할 항목·여기서 못 하는 것·거짓 버그 피하기·보고 형식. 테스트 전에 한 번 읽는다.", "inputSchema": {"type": "object", "properties": {}, "required": []}}, {"name": "launch", "description": "앱을 종료하고 새로 켠다. 기록(recorded_steps)도 여기서부터 새로 시작한다.", "inputSchema": {"type": "object", "properties": {"why": {"type": "string", "description": "왜 하는지 한 줄 (사람이 qakit ui에서 지켜볼 때 보임). 예) 빈 검색어로 검색해 안내 문구 확인"}}, "required": []}}, {"name": "screen", "description": "지금 화면 구조: 요소마다 종류 #ID \"라벨\" @x,y 너비x높이. 대상(target)은 여기 나온 ID·라벨을 쓴다.", "inputSchema": {"type": "object", "properties": {"all": {"type": "boolean", "description": "true면 라벨·ID 없는 요소까지 (기본 false)"}, "query": {"type": "string", "description": "이 글자(ID·라벨·값·종류)가 든 줄만 — 큰 화면에서 찾을 때"}, "under": {"description": "이 요소 아래(하위 트리)만 — 시트·목록 하나만 볼 때", "anyOf": [{"type": "string"}, {"type": "object"}]}, "max": {"type": "number", "description": "최대 줄 수 (기본 300)"}}, "required": []}}, {"name": "screenshot", "description": "지금 화면 사진 (JPEG). 색·배치·지도·이미지처럼 화면 구조로 알 수 없는 것만 볼 때. 기본 폭은 기기에 맞춤(태블릿 1024, 폰 600) — 아주 작은 글자·지도 위 표시를 볼 때만 width를 키운다.", "inputSchema": {"type": "object", "properties": {"width": {"type": "number", "description": "사진 폭 px (300~1600)"}}, "required": []}}, {"name": "tap", "description": "요소를 누른다. expect를 주면 누른 뒤 그 조건이 맞아야 통과 (누르기 전에 이미 맞으면 실패).", "inputSchema": {"type": "object", "properties": {"target": {"description": "대상: screen에 나온 ID 문자열 (예: \"LoginView.loginButton\"), 또는 { id, index } / { type: button|text|cell|textfield|…, label } / { type, contains } 객체", "anyOf": [{"type": "string"}, {"type": "object"}]}, "expect": {"type": "object", "description": "조건: { visible: 대상 } · { exists: 대상 } · { hittable: 대상 } · { missing: 대상 } · { hidden: 대상 } · { all: [조건…] } · { any: [조건…] }. tap의 expect에서 visible은 '보이고 누를 수 있음', missing·hidden은 '누를 수 없음'(위에 다른 화면이 덮음 포함)"}, "timeout": {"type": "number", "description": "요소가 나타날 때까지 기다릴 초 (기본 10)"}, "why": {"type": "string", "description": "왜 하는지 한 줄 (사람이 qakit ui에서 지켜볼 때 보임). 예) 빈 검색어로 검색해 안내 문구 확인"}}, "required": ["target"]}}, {"name": "type_text", "description": "입력칸에 글자를 친다 (기존 글자는 지움). 비밀번호는 {secret:키}.", "inputSchema": {"type": "object", "properties": {"into": {"description": "대상: screen에 나온 ID 문자열 (예: \"LoginView.loginButton\"), 또는 { id, index } / { type: button|text|cell|textfield|…, label } / { type, contains } 객체", "anyOf": [{"type": "string"}, {"type": "object"}]}, "text": {"type": "string"}, "why": {"type": "string", "description": "왜 하는지 한 줄 (사람이 qakit ui에서 지켜볼 때 보임). 예) 빈 검색어로 검색해 안내 문구 확인"}}, "required": ["into", "text"]}}, {"name": "swipe", "description": "요소 위에서 쓸기 (목록 스크롤: dir up = 아래 내용 보기).", "inputSchema": {"type": "object", "properties": {"on": {"description": "대상: screen에 나온 ID 문자열 (예: \"LoginView.loginButton\"), 또는 { id, index } / { type: button|text|cell|textfield|…, label } / { type, contains } 객체", "anyOf": [{"type": "string"}, {"type": "object"}]}, "dir": {"type": "string", "enum": ["up", "down", "left", "right"]}, "why": {"type": "string", "description": "왜 하는지 한 줄 (사람이 qakit ui에서 지켜볼 때 보임). 예) 빈 검색어로 검색해 안내 문구 확인"}}, "required": ["on", "dir"]}}, {"name": "long_press", "description": "요소를 길게 누른다 (시나리오 long-press 단계로 기록).", "inputSchema": {"type": "object", "properties": {"target": {"description": "대상: screen에 나온 ID 문자열 (예: \"LoginView.loginButton\"), 또는 { id, index } / { type: button|text|cell|textfield|…, label } / { type, contains } 객체", "anyOf": [{"type": "string"}, {"type": "object"}]}, "seconds": {"type": "number", "description": "기본 1"}, "why": {"type": "string", "description": "왜 하는지 한 줄 (사람이 qakit ui에서 지켜볼 때 보임). 예) 빈 검색어로 검색해 안내 문구 확인"}}, "required": ["target"]}}, {"name": "drag", "description": "요소에서 다른 요소로(to), 또는 방향(dir)으로 끈다 (시나리오 drag 단계로 기록). 목록 스크롤은 swipe를 쓰고, 끌어서 옮기기·당겨서 새로고침·슬라이더에.", "inputSchema": {"type": "object", "properties": {"from": {"description": "대상: screen에 나온 ID 문자열 (예: \"LoginView.loginButton\"), 또는 { id, index } / { type: button|text|cell|textfield|…, label } / { type, contains } 객체", "anyOf": [{"type": "string"}, {"type": "object"}]}, "to": {"description": "대상: screen에 나온 ID 문자열 (예: \"LoginView.loginButton\"), 또는 { id, index } / { type: button|text|cell|textfield|…, label } / { type, contains } 객체", "anyOf": [{"type": "string"}, {"type": "object"}]}, "dir": {"type": "string", "enum": ["up", "down", "left", "right"]}, "distance": {"type": "number", "description": "dir일 때 화면 대비 (기본 0.3)"}, "seconds": {"type": "number", "description": "끄는 시간 (기본 0.5)"}, "why": {"type": "string", "description": "왜 하는지 한 줄 (사람이 qakit ui에서 지켜볼 때 보임). 예) 빈 검색어로 검색해 안내 문구 확인"}}, "required": ["from"]}}, {"name": "wait_for", "description": "요소가 나타날 때까지 기다린다.", "inputSchema": {"type": "object", "properties": {"target": {"description": "대상: screen에 나온 ID 문자열 (예: \"LoginView.loginButton\"), 또는 { id, index } / { type: button|text|cell|textfield|…, label } / { type, contains } 객체", "anyOf": [{"type": "string"}, {"type": "object"}]}, "timeout": {"type": "number", "description": "초 (기본 10)"}, "why": {"type": "string", "description": "왜 하는지 한 줄 (사람이 qakit ui에서 지켜볼 때 보임). 예) 빈 검색어로 검색해 안내 문구 확인"}}, "required": ["target"]}}, {"name": "expect", "description": "조건이 지금 맞는지 확인 (안 맞으면 실패로 돌려줌).", "inputSchema": {"type": "object", "properties": {"condition": {"type": "object", "description": "조건: { visible: 대상 } · { exists: 대상 } · { hittable: 대상 } · { missing: 대상 } · { hidden: 대상 } · { all: [조건…] } · { any: [조건…] }. tap의 expect에서 visible은 '보이고 누를 수 있음', missing·hidden은 '누를 수 없음'(위에 다른 화면이 덮음 포함)"}, "why": {"type": "string", "description": "왜 하는지 한 줄 (사람이 qakit ui에서 지켜볼 때 보임). 예) 빈 검색어로 검색해 안내 문구 확인"}}, "required": ["condition"]}}, {"name": "step", "description": "시나리오 단계를 그대로 실행 (위 도구로 안 되는 것: use: 공통단계, hide-keyboard, scroll-to, if 등). 예) \"use: login\", \"hide-keyboard: true\". 순서를 이미 알면 steps로 여러 줄을 한 번에 (앞 단계가 실패하면 거기서 멈춤).", "inputSchema": {"type": "object", "properties": {"yaml": {"type": "string", "description": "단계 한 줄"}, "steps": {"type": "array", "items": {"type": "string"}, "description": "단계 여러 줄 (차례로)"}, "why": {"type": "string", "description": "왜 하는지 한 줄 (사람이 qakit ui에서 지켜볼 때 보임). 예) 빈 검색어로 검색해 안내 문구 확인"}}, "required": []}}, {"name": "logs", "description": "앱 로그·크래시 보기 (안드로이드). 앱이 죽거나·멈추거나·네트워크 오류가 의심될 때. 비밀값은 가려짐.", "inputSchema": {"type": "object", "properties": {"since": {"type": "string", "description": "얼마 전부터 (예: 2m, 10m — 기본 5m)"}, "level": {"type": "string", "enum": ["V", "D", "I", "W", "E"], "description": "이 수준 이상 (기본 W)"}, "grep": {"type": "string", "description": "이 글자가 든 줄만"}, "crash": {"type": "boolean", "description": "크래시·ANR만"}}, "required": []}}, {"name": "recorded_steps", "description": "마지막 launch 이후 통과한 단계 목록 (save_scenario가 이것으로 시나리오를 만든다).", "inputSchema": {"type": "object", "properties": {}, "required": []}}, {"name": "list_scenarios", "description": "이미 있는 시나리오 (이름·제목·태그·최근 결과).", "inputSchema": {"type": "object", "properties": {}, "required": []}}, {"name": "find_ids", "description": "앱 ID 목록에서 찾기 (자동 ID '타입.프로퍼티' — 화면 구조에 없을 때나 소스에서 본 이름 확인용).", "inputSchema": {"type": "object", "properties": {"query": {"type": "string", "description": "이름 일부 (예: search, LoginView)"}}, "required": ["query"]}}, {"name": "list_common_steps", "description": "공통 단계(steps/) 목록 — 여러 시나리오가 앞에 쓰는 경로 (예: home = 앱 켜고 홈 탭까지). step 도구로 \"use: <이름>\"을 실행하면 그 단계를 밟는다.", "inputSchema": {"type": "object", "properties": {}, "required": []}}, {"name": "read_scenario", "description": "시나리오(scenarios/)나 공통 단계(steps/)의 .qa.yml 내용 — 새 시나리오를 만들 때 스타일을 맞추려고 읽는다.", "inputSchema": {"type": "object", "properties": {"name": {"type": "string"}, "kind": {"type": "string", "enum": ["scenario", "step"], "description": "기본 scenario"}}, "required": ["name"]}}, {"name": "run_scenario", "description": "시나리오 하나를 실행하고 결과 요약 (실패하면 원인·제안·화면 구조).", "inputSchema": {"type": "object", "properties": {"name": {"type": "string"}, "reuse_app": {"type": "boolean", "description": "앱이 시작 화면이면 다시 켜지 않음"}, "why": {"type": "string", "description": "왜 하는지 한 줄 (사람이 qakit ui에서 지켜볼 때 보임). 예) 빈 검색어로 검색해 안내 문구 확인"}}, "required": ["name"]}}, {"name": "save_scenario", "description": "recorded_steps를 scenarios/<name>.qa.yml로 저장한다. 저장 뒤 앱을 새로 켜고 재생해서 통과해야 남는다 (실패하면 .qakit/drafts/로 옮기고 원인을 돌려줌). launch부터 깨끗하게 밟은 뒤 쓴다.", "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "description": "예) login-03-empty-password"}, "title": {"type": "string", "description": "무엇을 확인하나 (한 줄)"}, "tags": {"type": "array", "items": {"type": "string"}}, "start": {"type": "string", "description": "맨 앞에 넣을 공통 단계 이름 (예: home)"}, "overwrite": {"type": "boolean"}, "why": {"type": "string", "description": "왜 하는지 한 줄 (사람이 qakit ui에서 지켜볼 때 보임). 예) 빈 검색어로 검색해 안내 문구 확인"}}, "required": ["name", "title"]}}, {"name": "save_common_step", "description": "recorded_steps를 공통 단계 steps/<name>.qa.yml로 저장한다 (여러 시나리오가 같이 밟는 앞부분 — 시나리오에서 use: <name>). launch부터 깨끗하게 밟은 뒤 쓴다. 저장 뒤 새로 켠 앱에서 use: <name>을 재생해 통과해야 남는다.", "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "description": "예) login-done"}, "title": {"type": "string", "description": "어디까지 가는 단계인가 (한 줄, 예: 로그인하고 홈까지)"}, "overwrite": {"type": "boolean"}, "why": {"type": "string", "description": "왜 하는지 한 줄 (사람이 qakit ui에서 지켜볼 때 보임). 예) 빈 검색어로 검색해 안내 문구 확인"}}, "required": ["name", "title"]}}, {"name": "propose_fix", "description": "실패하던 시나리오를 고친 초안을 남긴다: recorded_steps로 .qakit/drafts/<name>.qa.yml을 쓰고 새로 켠 앱에서 재생한다. 원래 시나리오는 그대로 두고, 사람이 비교해 게시한다. launch부터 고친 경로로 깨끗하게 밟은 뒤 쓴다.", "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "description": "고칠 시나리오 이름 (scenarios/에 있는 것)"}, "start": {"type": "string", "description": "맨 앞에 넣을 공통 단계 이름 (원래 시나리오가 use:로 시작했으면 같은 것)"}, "changes": {"type": "string", "description": "무엇을 바꿨나 (전 → 후, 한두 줄 — 사람이 게시 전에 봄)"}, "why": {"type": "string", "description": "왜 하는지 한 줄 (사람이 qakit ui에서 지켜볼 때 보임). 예) 빈 검색어로 검색해 안내 문구 확인"}}, "required": ["name", "changes"]}}, {"name": "report_issue", "description": "찾은 문제를 남긴다 (지금 화면 사진을 같이). 같은 단계로 한 번 더 재현한 뒤에만.", "inputSchema": {"type": "object", "properties": {"title": {"type": "string"}, "severity": {"type": "string", "enum": ["높음", "중간", "낮음"]}, "steps": {"type": "array", "items": {"type": "string"}, "description": "재현 단계 (시나리오 단계 꼴)"}, "expected": {"type": "string"}, "actual": {"type": "string"}, "reproduced": {"type": "boolean", "description": "launch부터 같은 단계로 다시 재현했는가"}}, "required": ["title", "severity", "steps", "expected", "actual", "reproduced"]}}]"###;

/// 실패 글 → (정규식, 오류 코드, 다음에 할 일) (`FAILURE_CODES`). 파이썬 `$`(끝 또는 마지막 줄바꿈 앞)는 `\n?\z`로 옮겼어요.
pub const FAILURE_CODES: [(&str, &str, &str); 12] = [
    (r###"같은 대상이 \d+개"###, "ambiguous_target", "후보 중 index(0부터)나 #ID로 하나를 골라 다시"),
    (r###"덮고 있음"###, "covered", "덮은 것(팝업·시트·키보드)을 먼저 닫거나, 정말 그 자리를 누르려면 via: xcuitest"),
    (r###"누르기 전에 이미 기대 효과"###, "already_true", "expect를 빼거나, 이 탭이 바꾸는 다른 조건으로"),
    (r###"기대 효과가 나타나지 않음"###, "no_effect", "screen·screenshot으로 지금 화면을 보고 다른 대상이나 via: xcuitest — 같은 탭을 그대로 반복하지 않는다"),
    (r###"화면 밖"###, "offscreen", "swipe나 step의 scroll-to로 화면 안으로 가져온 뒤"),
    (r###"앱이 종료|크래시|crash|ANR|화면에서 내려감|화면 맨 앞에 뜨지 않음"###, "app_not_running", "logs(crash: true)로 원인을 보고 launch로 다시 켠다"),
    (r###"설치되어 있지 않|기기에 없거나|build-app"###, "app_not_installed", "사용자에게 알린다 — 앱 설치(qakit build-app)는 AI가 하지 않는다"),
    (r###"알 수 없는 단계|알 수 없는 조건|형식 오류|형식\n?\z|이 필요함"###, "bad_step", "단계 문법을 고친다 (read_scenario로 기존 시나리오 꼴을 본다)"),
    (r###"글자를 넣지 못함|글자가 들어가지 않음|넣은 값과 다름"###, "type_failed", "입력칸을 먼저 tap하고 다시, 또는 다른 칸이 포커스를 갖고 있지 않은지 screen으로"),
    (r###"화면 구조에 없음|나타나지 않음|찾지 못함|못 찾|없음"###, "not_found", "screen으로 다시 읽어 ID·라벨을 확인 (로딩이면 wait_for, 목록 아래면 swipe). 실패 글의 '대신 이 대상?'을 먼저 본다"),
    (r###"기대 조건 실패|조건을 만족하지 못함"###, "condition_false", "screen으로 실제 상태를 보고 기대가 맞는지부터 — 앱 문제면 재현 뒤 report_issue"),
    (r###"초 안에 끝나지 않음|시간 초과|timeout"###, "timeout", "기기·앱이 멈췄는지 screenshot으로 보고, 필요하면 launch"),
];
