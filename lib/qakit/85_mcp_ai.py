# qakit — qakit mcp (AI QA 도구)·AI 엔진·AI 세션
# bin/qakit이 lib/qakit/*.py를 이름 순서대로 한 이름 공간에 읽는다 (따로 import하지 않음).
# ─────────────────────────────── MCP 서버 (AI QA, A1) ───────────────────────────────
# Claude Code·Codex 같은 AI가 앱을 직접 QA하게 하는 도구 모음 (stdio JSON-RPC, 표준 라이브러리만).
# 모든 조작은 qakit do 단계(ID·라벨) — AI가 확인한 경로가 그대로 시나리오가 된다. docs/PLAN.md "AI QA 설계".

MCP_PROTOCOLS = ("2025-06-18", "2025-03-26", "2024-11-05")

MCP_INSTRUCTIONS = """qakit: 시뮬레이터·에뮬레이터의 앱을 ID·라벨로 조작하고 확인하는 QA 도구.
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
- 조작 도구에는 why(왜 하는지 한 줄)를 같이 준다 — 사람이 `qakit ui` 라이브 세션에서 실시간 화면·커서·활동 기록으로 지켜본다."""

MCP_GUIDE = """# qakit으로 앱 QA하기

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
- 남긴 시나리오 이름"""


def mcp_scalar(v):
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return str(v)
    s = str(v)
    plain = re.fullmatch(r"[A-Za-z_][A-Za-z0-9_.\-]*", s) and s not in ("true", "false", "null", "yes", "no")
    return s if plain else json.dumps(s, ensure_ascii=False)


def mcp_yaml(v):
    """JSON 값 → 한 줄 YAML (시나리오 문법). {"id": "a"} → { id: a }"""
    if isinstance(v, dict):
        return "{ " + ", ".join(f"{k}: {mcp_yaml(x)}" for k, x in v.items()) + " }"
    if isinstance(v, list):
        return "[" + ", ".join(mcp_yaml(x) for x in v) + "]"
    return mcp_scalar(v)


MCP_TARGET = {"description": "대상: screen에 나온 ID 문자열 (예: \"LoginView.loginButton\"), 또는 "
                             "{ id, index } / { type: button|text|cell|textfield|…, label } / { type, contains } 객체",
              "anyOf": [{"type": "string"}, {"type": "object"}]}
MCP_CONDITION = {"type": "object", "description": "조건: { visible: 대상 } · { exists: 대상 } · { hittable: 대상 } · "
                                                  "{ missing: 대상 } · { hidden: 대상 } · { all: [조건…] } · { any: [조건…] }. "
                                                  "tap의 expect에서 visible은 '보이고 누를 수 있음', missing·hidden은 '누를 수 없음'(위에 다른 화면이 덮음 포함)"}


MCP_WHY = {"type": "string", "description": "왜 하는지 한 줄 (사람이 qakit ui에서 지켜볼 때 보임). 예) 빈 검색어로 검색해 안내 문구 확인"}
MCP_SIMCTL_TIMEOUT = float(os.environ.get("QAKIT_SIMCTL_TIMEOUT") or 10)   # MCP가 기기를 찾을 때 simctl·adb 명령 하나를 기다리는 초

MCP_ACTIONS = ("launch", "tap", "type_text", "swipe", "wait_for", "expect", "step", "run_scenario", "save_scenario",
               "long_press", "drag", "tap_point")


def gesture_step(name, a):
    """long_press·drag 도구 인자 → 시나리오 단계 글 (long-press·drag)"""
    if name == "long_press":
        if a.get("seconds") is not None:
            return f"long-press: {mcp_yaml({'on': a['target'], 'seconds': a['seconds']})}"
        return f"long-press: {mcp_yaml(a['target'])}"
    spec = {"from": a["from"]}
    if a.get("to") is not None:
        spec["to"] = a["to"]
    else:
        spec["dir"] = a.get("dir") or "up"
        if a.get("distance") is not None:
            spec["distance"] = a["distance"]
    if a.get("seconds") is not None:
        spec["seconds"] = a["seconds"]
    return f"drag: {mcp_yaml(spec)}"


def mcp_tools(direct=False):
    def tool(name, desc, props=None, required=()):
        props = dict(props or {})
        if name in MCP_ACTIONS:
            props["why"] = MCP_WHY
        return {"name": name, "description": desc,
                "inputSchema": {"type": "object", "properties": props, "required": list(required)}}
    tools = [
        tool("get_testing_guide", "QA할 때 확인할 항목·여기서 못 하는 것·거짓 버그 피하기·보고 형식. 테스트 전에 한 번 읽는다."),
        tool("launch", "앱을 종료하고 새로 켠다. 기록(recorded_steps)도 여기서부터 새로 시작한다."),
        tool("screen", "지금 화면 구조: 요소마다 종류 #ID \"라벨\" @x,y 너비x높이. 대상(target)은 여기 나온 ID·라벨을 쓴다.",
             {"all": {"type": "boolean", "description": "true면 라벨·ID 없는 요소까지 (기본 false)"},
              "query": {"type": "string", "description": "이 글자(ID·라벨·값·종류)가 든 줄만 — 큰 화면에서 찾을 때"},
              "under": {**MCP_TARGET, "description": "이 요소 아래(하위 트리)만 — 시트·목록 하나만 볼 때"},
              "max": {"type": "number", "description": "최대 줄 수 (기본 300)"}}),
        tool("screenshot", "지금 화면 사진 (JPEG). 색·배치·지도·이미지처럼 화면 구조로 알 수 없는 것만 볼 때. "
                           "기본 폭은 기기에 맞춤(태블릿 1024, 폰 600) — 아주 작은 글자·지도 위 표시를 볼 때만 width를 키운다.",
             {"width": {"type": "number", "description": "사진 폭 px (300~1600)"}}),
        tool("tap", "요소를 누른다. expect를 주면 누른 뒤 그 조건이 맞아야 통과 (누르기 전에 이미 맞으면 실패).",
             {"target": MCP_TARGET, "expect": MCP_CONDITION,
              "timeout": {"type": "number", "description": "요소가 나타날 때까지 기다릴 초 (기본 10)"}}, ["target"]),
        tool("type_text", "입력칸에 글자를 친다 (기존 글자는 지움). 비밀번호는 {secret:키}.",
             {"into": MCP_TARGET, "text": {"type": "string"}}, ["into", "text"]),
        tool("swipe", "요소 위에서 쓸기 (목록 스크롤: dir up = 아래 내용 보기).",
             {"on": MCP_TARGET, "dir": {"type": "string", "enum": ["up", "down", "left", "right"]}}, ["on", "dir"]),
        tool("long_press", "요소를 길게 누른다 (시나리오 long-press 단계로 기록).",
             {"target": MCP_TARGET, "seconds": {"type": "number", "description": "기본 1"}}, ["target"]),
        tool("drag", "요소에서 다른 요소로(to), 또는 방향(dir)으로 끈다 (시나리오 drag 단계로 기록). 목록 스크롤은 swipe를 쓰고, "
                     "끌어서 옮기기·당겨서 새로고침·슬라이더에.",
             {"from": MCP_TARGET, "to": MCP_TARGET, "dir": {"type": "string", "enum": ["up", "down", "left", "right"]},
              "distance": {"type": "number", "description": "dir일 때 화면 대비 (기본 0.3)"},
              "seconds": {"type": "number", "description": "끄는 시간 (기본 0.5)"}}, ["from"]),
        tool("wait_for", "요소가 나타날 때까지 기다린다.",
             {"target": MCP_TARGET, "timeout": {"type": "number", "description": "초 (기본 10)"}}, ["target"]),
        tool("expect", "조건이 지금 맞는지 확인 (안 맞으면 실패로 돌려줌).", {"condition": MCP_CONDITION}, ["condition"]),
        tool("step", "시나리오 단계를 그대로 실행 (위 도구로 안 되는 것: use: 공통단계, hide-keyboard, scroll-to, if 등). "
                     "예) \"use: login\", \"hide-keyboard: true\". 순서를 이미 알면 steps로 여러 줄을 한 번에 (앞 단계가 실패하면 거기서 멈춤).",
             {"yaml": {"type": "string", "description": "단계 한 줄"},
              "steps": {"type": "array", "items": {"type": "string"}, "description": "단계 여러 줄 (차례로)"}}),
        tool("logs", "앱 로그·크래시 보기 (안드로이드). 앱이 죽거나·멈추거나·네트워크 오류가 의심될 때. 비밀값은 가려짐.",
             {"since": {"type": "string", "description": "얼마 전부터 (예: 2m, 10m — 기본 5m)"},
              "level": {"type": "string", "enum": ["V", "D", "I", "W", "E"], "description": "이 수준 이상 (기본 W)"},
              "grep": {"type": "string", "description": "이 글자가 든 줄만"},
              "crash": {"type": "boolean", "description": "크래시·ANR만"}}),
        tool("recorded_steps", "마지막 launch 이후 통과한 단계 목록 (save_scenario가 이것으로 시나리오를 만든다)."),
        tool("list_scenarios", "이미 있는 시나리오 (이름·제목·태그·최근 결과)."),
        tool("find_ids", "앱 ID 목록에서 찾기 (자동 ID '타입.프로퍼티' — 화면 구조에 없을 때나 소스에서 본 이름 확인용).",
             {"query": {"type": "string", "description": "이름 일부 (예: search, LoginView)"}}, ["query"]),
        tool("list_common_steps", "공통 단계(steps/) 목록 — 여러 시나리오가 앞에 쓰는 경로 (예: home = 앱 켜고 홈 탭까지). "
                                  "step 도구로 \"use: <이름>\"을 실행하면 그 단계를 밟는다."),
        tool("read_scenario", "시나리오(scenarios/)나 공통 단계(steps/)의 .qa.yml 내용 — 새 시나리오를 만들 때 스타일을 맞추려고 읽는다.",
             {"name": {"type": "string"}, "kind": {"type": "string", "enum": ["scenario", "step"], "description": "기본 scenario"}},
             ["name"]),
        tool("run_scenario", "시나리오 하나를 실행하고 결과 요약 (실패하면 원인·제안·화면 구조).",
             {"name": {"type": "string"}, "reuse_app": {"type": "boolean", "description": "앱이 시작 화면이면 다시 켜지 않음"}},
             ["name"]),
        tool("save_scenario", "recorded_steps를 scenarios/<name>.qa.yml로 저장한다. 저장 뒤 앱을 새로 켜고 재생해서 "
                              "통과해야 남는다 (실패하면 .qakit/drafts/로 옮기고 원인을 돌려줌). launch부터 깨끗하게 밟은 뒤 쓴다.",
             {"name": {"type": "string", "description": "예) login-03-empty-password"},
              "title": {"type": "string", "description": "무엇을 확인하나 (한 줄)"},
              "tags": {"type": "array", "items": {"type": "string"}},
              "start": {"type": "string", "description": "맨 앞에 넣을 공통 단계 이름 (예: home)"},
              "overwrite": {"type": "boolean"}}, ["name", "title"]),
        tool("report_issue", "찾은 문제를 남긴다 (지금 화면 사진을 같이). 같은 단계로 한 번 더 재현한 뒤에만.",
             {"title": {"type": "string"}, "severity": {"type": "string", "enum": ["높음", "중간", "낮음"]},
              "steps": {"type": "array", "items": {"type": "string"}, "description": "재현 단계 (시나리오 단계 꼴)"},
              "expected": {"type": "string"}, "actual": {"type": "string"},
              "reproduced": {"type": "boolean", "description": "launch부터 같은 단계로 다시 재현했는가"}},
             ["title", "severity", "steps", "expected", "actual", "reproduced"]),
    ]
    if direct:   # AI QA 직접 터치 (tapflow 방식): 누르기는 터치 신호 — 빠르고 실제 손가락처럼, 길게 누르기·끌기도
        for t in tools:
            if t["name"] == "tap":
                t["description"] += (" 직접 터치 모드: 화면 구조에서 그 요소의 자리를 찾아 손가락처럼 누른다 (약 0.1~0.4초). "
                                     "화면에 없으면 XCUITest가 기다렸다 누른다. 직접 터치가 안 먹히는 것 같으면 via: xcuitest.")
                t["inputSchema"]["properties"]["via"] = {"type": "string", "enum": ["direct", "xcuitest"]}
            if t["name"] in ("long_press", "drag"):
                t["description"] += " 직접 터치 모드: 손가락처럼 바로."
        why = {"why": MCP_WHY}
        tools += [
            {"name": "tap_point", "description": "화면 좌표(pt, screen의 @x,y와 같은 단위)를 누른다 — 화면 구조에 이름이 없는 곳만. 시나리오로 옮길 수 없음.",
             "inputSchema": {"type": "object", "properties": {"x": {"type": "number"}, "y": {"type": "number"}, **why}, "required": ["x", "y"]}},
        ]
    return tools


class FrameRing:
    """AI 세션 동안 시뮬레이터 화면 장면을 마지막 seconds초만 메모리에 (simscreen, 초당 10장·폭 440).
    report_issue 때 그 장면들로 mp4 (simscreen --encode). 통째 녹화보다 작고, 문제 직전만 남는다."""

    def __init__(self, udid, seconds=30):
        self.udid, self.seconds = udid, seconds
        self.frames = collections.deque()
        self.lock = threading.Lock()
        self.proc = None

    def start(self):
        if self.proc or not self.udid:
            return
        tool = ensure_simscreen()
        if not tool:
            return
        try:
            self.proc = subprocess.Popen([str(tool), self.udid, "--fps", "10", "--width", "440", "--quality", "0.6"],
                                         stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        except OSError:
            return
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        out = self.proc.stdout
        while True:
            head = out.read(4)
            if len(head) < 4:
                return
            data = out.read(int.from_bytes(head, "big"))
            now = time.time()
            with self.lock:
                self.frames.append((now, data))
                while self.frames and now - self.frames[0][0] > self.seconds:
                    self.frames.popleft()

    def save(self, path):
        """→ 영상 길이(초) 또는 None"""
        with self.lock:
            frames = list(self.frames)
        tool = ensure_simscreen()
        if len(frames) < 2 or not tool:
            return None
        buf = b"".join(struct.pack(">dI", t, len(j)) + j for t, j in frames)
        r = subprocess.run([str(tool), "--encode", str(path)], input=buf, capture_output=True, timeout=120)
        if r.returncode != 0 or not Path(path).exists():
            return None
        return round(frames[-1][0] - frames[0][0], 1)

    def changed_since(self, t, ratio=0.02):
        """t 뒤로 화면이 크게 바뀌었나 (JPEG 크기가 t 직전 장면보다 ratio 넘게 다름 — 커서 깜박임은 빼고 화면 전환만).
        장면을 못 받고 있으면 None (모름)."""
        with self.lock:
            frames = list(self.frames)
        if not self.proc or self.proc.poll() is not None or not frames:
            return None
        before = [f for f in frames if f[0] <= t]
        base = len((before or frames)[-1][1])
        return any(abs(len(j) - base) > base * ratio for ts, j in frames if ts > t)

    def wait_change(self, t, timeout=1.2):
        end = time.time() + timeout
        while time.time() < end:
            c = self.changed_since(t)
            if c is None or c:
                return c
            time.sleep(0.1)
        return False

    def stop(self):
        if self.proc and self.proc.poll() is None:
            self.proc.terminate()


DIRECT_TYPES = {v: [k for k, x in DUMP_TYPE.items() if x == v] for v in set(DUMP_TYPE.values())}   # 시나리오 type → 덤프 종류들


def tap_condition(c):
    """탭 expect의 조건을 실행기 규칙대로: visible → hittable, missing·hidden → not-hittable (덮인 아래 화면 요소)."""
    if isinstance(c, dict):
        out = {}
        for k, v in c.items():
            if k == "visible":
                out["hittable"] = v
            elif k in ("missing", "hidden"):
                out["not-hittable"] = v
            elif k in ("all", "any") and isinstance(v, list):
                out[k] = [tap_condition(x) for x in v]
            else:
                out[k] = v
        return out
    return c


def _ancestors(els, i):
    """화면 구조(차례대로 펼친 트리)에서 i번 요소의 조상 위치들"""
    d = els[i]["depth"]
    for j in range(i - 1, -1, -1):
        if els[j]["depth"] < d:
            d = els[j]["depth"]
            yield j


def _describe(els, i):
    e = els[i]
    lab = (e["labelRaw"] or "").replace("\n", "⏎")[:40]
    where = next((els[j] for j in _ancestors(els, i) if els[j]["id"] or (els[j]["labelRaw"] and els[j]["type"] != e["type"])), None)
    ctx = f' (안: {where["type"]}{" #" + where["id"] if where["id"] else ""}{" " + chr(34) + (where["labelRaw"] or "")[:30] + chr(34) if where["labelRaw"] else ""})' if where else ""
    return f'{e["type"]}{" #" + e["id"] if e["id"] else ""}{" " + chr(34) + lab + chr(34) if lab else ""} @{e["x"]},{e["y"]}{ctx}'


OVERLAY_TYPES = ("Button", "TextField", "SecureTextField", "Switch", "Slider", "Cell")


def covered_by(els, i, scr):
    """i번 요소의 가운데를 뒤에 그려진(나중에 나온) 다른 조작 요소가 덮는가 → 그 요소 위치 또는 None"""
    e = els[i]
    cx, cy = e["x"] + e["w"] / 2, e["y"] + e["h"] / 2
    area = (scr.get("w") or 1) * (scr.get("h") or 1)
    end = i + 1
    while end < len(els) and els[end]["depth"] > e["depth"]:   # i의 자손은 건너뜀
        end += 1
    anc = set(_ancestors(els, i))
    for j in range(end, len(els)):
        o = els[j]
        if j in anc or o["type"] not in OVERLAY_TYPES or not (o["id"] or o["labelRaw"]):
            continue
        if o["w"] * o["h"] > area * 0.4 or o["w"] * o["h"] >= e["w"] * e["h"] * 4:
            continue   # 화면 전체를 덮는 틀·큰 칸은 겹침으로 보지 않음 (패널·목록 칸)
        if o["x"] <= cx <= o["x"] + o["w"] and o["y"] <= cy <= o["y"] + o["h"]:
            return j
    return None


def find_element(target, parsed, strict=False):
    """대상(시나리오 문법) → 화면 구조에서 화면에 보이는 요소 하나. (요소, 이유)
    strict: index 없이 서로 다른 요소 여럿이 맞으면 고르지 않고 후보를 알려 준다 (엉뚱한 '닫기'를 누르지 않게)."""
    scr = parsed.get("screen") or {}
    sw, sh = scr.get("w") or 0, scr.get("h") or 0
    els = parsed.get("elements") or []
    visible = lambda e: e["w"] > 0 and e["h"] > 0 and e["x"] < sw and e["y"] < sh and e["x"] + e["w"] > 0 and e["y"] + e["h"] > 0
    t = target if isinstance(target, dict) else {"id": str(target)}
    if "id" in t:
        hits = [i for i, e in enumerate(els) if e["id"] == t["id"]]
    else:
        kinds = DIRECT_TYPES.get(str(t.get("type", "")).lower()) if t.get("type") not in (None, "any") else None
        lab = lambda e: (e["labelRaw"] or "")
        if "label" in t:
            hits = [i for i, e in enumerate(els) if lab(e) == str(t["label"])]
        elif "contains" in t:
            hits = [i for i, e in enumerate(els) if str(t["contains"]) in lab(e)]
        else:
            return None, "대상에 id·label·contains가 없음"
        if kinds:
            hits = [i for i in hits if els[i]["type"] in kinds]
    shown = [i for i in hits if visible(els[i])]
    if not shown:
        return None, "화면 구조에 없음" if not hits else "화면 밖에 있음"
    if "index" not in t and strict and len(shown) > 1:
        hs = set(shown)
        distinct = [i for i in shown if not hs.intersection(_ancestors(els, i))]   # 같은 것의 안쪽 요소(라벨 겹침)는 하나로
        if len(distinct) > 1:
            return None, (f"같은 대상이 {len(distinct)}개 — 어느 것인지 index(0부터)나 #ID로 골라 주세요:\n"
                          + "\n".join(f"  index {shown.index(i)}: {_describe(els, i)}" for i in distinct))
    idx = int(t.get("index", 0) or 0)
    if idx >= len(shown):
        return None, f"index {idx} 없음 ({len(shown)}개)"
    return els[shown[idx]], None


# ── Orca(stablyai/orca, MIT) 방식: 조작 뒤 화면은 달라진 줄만 · 전후 구조 비교로 헛조작 감지 · 확인됨/확인 안 됨 · 오류 코드 ──

def screen_rows(parsed):
    """화면 구조 → [(key, line, 요소 위치)]. key는 좌표와 상관없는 이름 (가장 가까운 ID 조상 > 종류#ID, ID가 없으면 라벨까지
    + 같은 이름 순번) → 조작 전후에 같은 요소를 맞춰 비교한다 (위치·값이 바뀌면 ~, 새로 나오면 +, 사라지면 -)."""
    rows, count, stack = [], collections.Counter(), []   # stack: (depth, id) — 지금 요소의 조상들
    for i, e in enumerate(parsed.get("elements") or []):
        while stack and stack[-1][0] >= e["depth"]:
            stack.pop()
        anc = next((x[1] for x in reversed(stack) if x[1]), "")
        stack.append((e["depth"], e["id"]))
        if e["type"] in ("Application", "Window"):
            continue
        label = (e["labelRaw"] or "").replace("\n", "⏎")
        line = ("  " * min(e["depth"], 6) + e["type"] + (f' #{e["id"]}' if e["id"] else "") + (f' "{label[:80]}"' if label else "")
                + (f' value="{e["value"][:40]}"' if e["value"] else "") + f' @{e["x"]},{e["y"]} {e["w"]}x{e["h"]}')
        name = f'{anc}>{e["type"]}#{e["id"]}' if e["id"] else f'{anc}>{e["type"]}"{label[:40]}"'
        count[name] += 1
        rows.append((f"{name}·{count[name]}", line, i))
    return rows


def screen_diff(before, after, ratio=0.5):
    """조작 전후 화면 줄 → (차이 줄 목록, 그대로인 줄 수). 바뀐 것이 전체의 ratio를 넘으면 (None, …) — 통째로 보내는 게 낫다."""
    b = {k: line for k, line, _ in before}
    a = {k for k, _, _ in after}
    diff = [("+ " if k not in b else "~ ") + line.strip() for k, line, _ in after if b.get(k) != line]
    diff += ["- " + line.strip() for k, line, _ in before if k not in a]
    same = len(after) - sum(1 for d in diff if not d.startswith("- "))
    if len(diff) > max(len(after), len(before), 1) * ratio:
        return None, same
    return diff, same


def rows_same(a, b):
    return a is not None and b is not None and [(k, l) for k, l, _ in a] == [(k, l) for k, l, _ in b]


# 실패 글 → (오류 코드, 다음에 할 일). 같은 인자로 그대로 다시 하는 헛된 반복을 막는다 (Orca의 오류 코드 + 복구 안내 꼴).
FAILURE_CODES = [
    (r"같은 대상이 \d+개", "ambiguous_target", "후보 중 index(0부터)나 #ID로 하나를 골라 다시"),
    (r"덮고 있음", "covered", "덮은 것(팝업·시트·키보드)을 먼저 닫거나, 정말 그 자리를 누르려면 via: xcuitest"),
    (r"누르기 전에 이미 기대 효과", "already_true", "expect를 빼거나, 이 탭이 바꾸는 다른 조건으로"),
    (r"기대 효과가 나타나지 않음", "no_effect", "screen·screenshot으로 지금 화면을 보고 다른 대상이나 via: xcuitest — 같은 탭을 그대로 반복하지 않는다"),
    (r"화면 밖", "offscreen", "swipe나 step의 scroll-to로 화면 안으로 가져온 뒤"),
    (r"앱이 종료|크래시|crash|ANR|화면에서 내려감|화면 맨 앞에 뜨지 않음", "app_not_running",
     "logs(crash: true)로 원인을 보고 launch로 다시 켠다"),
    (r"설치되어 있지 않|기기에 없거나|build-app", "app_not_installed", "사용자에게 알린다 — 앱 설치(qakit build-app)는 AI가 하지 않는다"),
    (r"알 수 없는 단계|알 수 없는 조건|형식 오류|형식$|이 필요함", "bad_step", "단계 문법을 고친다 (read_scenario로 기존 시나리오 꼴을 본다)"),
    (r"글자를 넣지 못함|글자가 들어가지 않음|넣은 값과 다름", "type_failed", "입력칸을 먼저 tap하고 다시, 또는 다른 칸이 포커스를 갖고 있지 않은지 screen으로"),
    (r"화면 구조에 없음|나타나지 않음|찾지 못함|못 찾|없음", "not_found",
     "screen으로 다시 읽어 ID·라벨을 확인 (로딩이면 wait_for, 목록 아래면 swipe). 실패 글의 '대신 이 대상?'을 먼저 본다"),
    (r"기대 조건 실패|조건을 만족하지 못함", "condition_false", "screen으로 실제 상태를 보고 기대가 맞는지부터 — 앱 문제면 재현 뒤 report_issue"),
    (r"초 안에 끝나지 않음|시간 초과|timeout", "timeout", "기기·앱이 멈췄는지 screenshot으로 보고, 필요하면 launch"),
]


def failure_code(text):
    """실패 글 → '오류 코드: X · 다음: Y' 줄 (못 나누면 step_failed). 단계 글(timeout: 2 등)에 속지 않게 ❌ 줄만 본다."""
    lines = [l for l in (text or "").splitlines() if l.lstrip().startswith(("❌", "→"))]
    text = "\n".join(lines) or text or ""
    for pat, code, nxt in FAILURE_CODES:
        if re.search(pat, text):
            return f"오류 코드: {code} · 다음: {nxt}"
    return "오류 코드: step_failed · 다음: screen으로 지금 화면을 보고 원인을 찾는다 — 같은 조작을 그대로 반복하지 않는다"


def filter_rows(rows, parsed, query=None, under=None):
    """screen의 query·under: 필요한 줄만. → (줄 목록, 설명)"""
    els = parsed.get("elements") or []
    note = []
    if under is not None:
        el, why = find_element(under, parsed)
        if not el:
            return None, f"under 대상을 찾지 못함: {why}"
        i = next(k for k, e in enumerate(els) if e is el)
        end = i + 1
        while end < len(els) and els[end]["depth"] > els[i]["depth"]:
            end += 1
        rows = [r for r in rows if i <= r[2] < end]
        note.append(f"{_describe(els, i)} 아래")
    if query:
        q = str(query).lower()
        rows = [r for r in rows if q in r[1].lower()]
        note.append(f"'{query}' 든 줄")
    return rows, " · ".join(note)


def qakit_child_args(ws):
    """qakit이 띄우는 qakit 하위 명령·MCP 설정에 넘길 전역 옵션: 같은 빌드 종류(--build release)와 같은 시뮬레이터
    (iOS 시뮬레이터는 슬림이 기본이라 --slim을 직접 줬을 때만 --slim, 기본 시뮬레이터면 --no-slim)"""
    sim = ws.platform != "android" and not ws.device
    slim = (["--slim"] if ws.slim_explicit else []) if ws.slim else (["--no-slim"] if sim else [])
    return (["--build", ws.build] if ws.build != "debug" else []) + slim


class McpSession:
    """도구 호출을 qakit do / run 하위 프로세스로. 활동 기록·문제 보고는 results/ai/<시각>/"""

    def __init__(self, ws):
        self.ws = ws
        self.mask = masker(ws.secrets())
        self.dir = None
        self.client = None
        self.issues = 0
        self._udid = False   # 사진 찍을 때 처음 찾는다 (시뮬레이터가 없는 곳에서도 서버·다른 도구는 뜨게)
        self.ring = None      # 문제 보고 영상용 장면 보관 (첫 조작 때 시작)
        # AI QA 직접 터치 (tapflow 방식): QAKIT_TOUCH=direct — 누르기는 터치 신호로, 화면 읽기·확인은 실행기로
        self.direct = os.environ.get("QAKIT_TOUCH") == "direct" and not ws.device
        self.touch = None
        self.last_dump = None   # (시각, 화면 구조 글) — 그 뒤로 화면이 안 바뀌었으면 다시 읽지 않는다
        self.serve_hash_ok = None   # 떠 있는 실행기가 지금 코드인가 (세션에서 한 번 확인)
        self.seen_rows = None   # AI가 마지막으로 본 화면 (조작 뒤 화면은 이것과 달라진 줄만 보낸다)

    @property
    def udid(self):
        if self._udid is False:
            self._udid = None
            try:
                if self.ws.platform == "android":
                    self._udid = android_serial(self.ws.emulator, boot=False, timeout=MCP_SIMCTL_TIMEOUT)
                elif not self.ws.device:
                    self._udid = simulator_udid(self.ws.simulator, timeout=MCP_SIMCTL_TIMEOUT)[0]
                    if not self._udid and self.ws.slim:   # 슬림 시뮬레이터는 하위 명령(qakit do)이 처음 만든다 — 다음 호출에서 다시 찾는다
                        try:
                            stock = None if self.ws.slim_explicit else simulator_info(self.ws.stock_simulator,
                                                                                       timeout=MCP_SIMCTL_TIMEOUT)
                        except Exception:   # 런타임을 못 읽으면 슬림 시뮬레이터를 다음 호출에서 다시 찾는다
                            stock = None
                        if not self.ws.slim_explicit and stock and ios_runtime_version(stock["runtime"]) < SLIM_MIN_IOS:
                            self.ws.slim = False   # 기본(슬림)인데 iOS가 낮다 — 하위 명령도 기본 시뮬레이터를 쓴다
                            self.ws.simulator = self.ws.stock_simulator
                            self._udid = stock["udid"]
                        else:
                            self._udid = False
            except subprocess.TimeoutExpired:   # simctl·adb가 멈춤 (서비스가 뜨는 중 등) — 이 호출은 넘기고 다음에 다시 찾는다
                self._udid = False
            except (Exception, SystemExit):
                pass
        return self._udid or None

    def session_dir(self):
        if not self.dir:
            given = os.environ.get("QAKIT_AI_DIR")   # qakit ui에서 시작한 AI QA면 그 폴더 (에이전트 기록과 함께)
            self.dir = ws_dir = Path(given) if given else \
                self.ws.results_dir / "ai" / datetime.datetime.now().strftime("%Y-%m-%d_%H-%M-%S")
            ws_dir.mkdir(parents=True, exist_ok=True)
            meta = {}
            with contextlib.suppress(OSError, ValueError):
                meta = json.loads((ws_dir / "meta.json").read_text(encoding="utf-8"))
            meta.update({"client": meta.get("client") or self.client, "pid": os.getpid(), "kit": kit_version()})
            meta.setdefault("started", datetime.datetime.now().isoformat(timespec="seconds"))
            (ws_dir / "meta.json").write_text(json.dumps(meta, ensure_ascii=False), encoding="utf-8")
        return self.dir

    def now(self, tool=None, args=None):
        """지금 하는 일 (qakit ui가 'AI 조작 중'으로 보여 줌). tool=None이면 끝."""
        f = self.session_dir() / "now.json"
        if tool is None:
            f.unlink(missing_ok=True)
            return
        f.write_text(self.mask(json.dumps({"tool": tool, "args": args, "started": time.time(), "pid": os.getpid()},
                                          ensure_ascii=False)), encoding="utf-8")

    def log(self, tool, args, ok_, seconds, summary, why=None):
        row = {"at": datetime.datetime.now().isoformat(timespec="seconds"), "tool": tool, "args": args, "ok": ok_,
               "seconds": round(seconds, 1), "summary": summary[:300], **({"why": why[:200]} if why else {})}
        with open(self.session_dir() / "log.jsonl", "a", encoding="utf-8") as f:
            f.write(self.mask(json.dumps(row, ensure_ascii=False)) + "\n")

    def qakit(self, *args, timeout=180):
        try:
            build = qakit_child_args(self.ws)   # 이 서버와 같은 빌드의 앱 (release 작업공간) · 같은 슬림 시뮬레이터
            r = subprocess.run([sys.executable, str(KIT_DIR / "bin" / "qakit"), "-w", str(self.ws.root), *build, *args],
                               capture_output=True, text=True, timeout=timeout, env=dict(os.environ, PYTHONUNBUFFERED="1"))
        except subprocess.TimeoutExpired:
            return 124, f"{timeout}초 안에 끝나지 않음"
        text = re.sub(r"\x1b\[[0-9;]*m", "", (r.stdout or "") + (r.stderr or ""))
        return r.returncode, self.mask(text.strip())

    def serve_direct(self, path, body, timeout=60):
        """떠 있는 상주 실행기에 바로 요청 (qakit do를 새 프로세스로 띄우는 0.5~1초를 아낌). 실행기가 없거나·다른 작업공간·
        옛 코드면 None → 호출한 쪽이 qakit do로 (실행기를 띄우거나 다시 띄움)."""
        try:
            udid = self.ws.device["udid"] if self.ws.device else self.udid
            st = serve_load(udid) if udid else None
            if not st or st.get("workspace") != str(self.ws.root) or not serve_same_app(self.ws, st) \
                    or not _pid_alive(st.get("pid")):
                return None
            if self.serve_hash_ok is None:
                self.serve_hash_ok = st.get("runnerHash") == runner_source_hash(self.ws)
            if not self.serve_hash_ok:
                return None
            with sim_lock(self.ws, "qakit mcp"):
                return serve_request(st, path, body, timeout=timeout)
        except (ServeTimeout, ConnectionError, OSError, SystemExit):
            return None

    def dump_text(self, settle):
        """화면 구조 글 → (성공, 글)"""
        res = self.serve_direct("/dump", {"settle": settle})
        if res is not None and res.get("ok") and res.get("dump"):
            return True, self.mask(res["dump"])
        code, out = self.qakit("do", "dump", "--settle", str(settle))
        return code == 0, out

    def check_now(self, cond, timeout=0):
        """조건 확인 (기록 안 함) → (맞음, 메시지)"""
        body = {"expect": cond, **({"timeout": timeout} if timeout else {})}
        res = self.serve_direct("/step", body, timeout=timeout + 30)
        if res is not None:
            return bool(res.get("ok")), self.mask(res.get("message") or "")
        code, out = self.qakit("do", "--no-record", mcp_yaml(body))
        return code == 0, out

    def do(self, step):
        """단계 하나 → (통과, 글). 떠 있는 실행기에 바로 보낸다 (qakit do 프로세스를 띄우는 0.5초+를 아낌, tapflow처럼 한 프로세스에서).
        실행기가 없거나·옛 코드·다른 빌드면 qakit do로 (실행기를 띄우거나 다시 띄움)."""
        fast = self.do_direct(step)
        if fast is not None:
            return fast
        code, out = self.qakit("do", step)
        return code == 0, out

    def do_direct(self, text):
        if text.strip() in SERVE_COMMANDS:   # launch·reset·dump 등은 qakit do가 기록·실행기 관리까지
            return None
        try:
            step = scenario_tools.parse_yaml(text)
            if isinstance(step, list) and len(step) == 1:
                step = step[0]
            if not isinstance(step, dict):
                return None
            steps = scenario_tools._expand([step], self.ws.root, ["qakit do"])   # use: 공통 단계 펼치기
        except Exception:  # noqa: BLE001 — 형식 오류는 qakit do가 친절하게 알려 줌
            return None
        body = steps[0] if len(steps) == 1 else {"group": "qakit do", "steps": steps}
        res = self.serve_direct("/step", body, timeout=120)
        if res is None:
            return None
        secs = (res.get("durationMs") or 0) / 1000
        save_serve_files(self.ws, res)
        if res.get("ok"):
            do_log_write(self.ws, {"step": text})
            return True, f"✅ {secs:.1f}초"
        lines = [f"❌ {self.mask(res.get('message') or '실패')}  ({secs:.1f}초)"]
        dump = res.get("dump")
        if dump:
            out = self.ws.results_dir / "do-fail-dump.txt"
            self.ws.results_dir.mkdir(exist_ok=True)
            out.write_text(self.mask(dump), encoding="utf-8")
            lines += [self.mask(x) for x in suggestion_lines(res.get("message") or "", dump)]
            lines.append(f"   실패 시점 화면 구조: {out}")
        return False, "\n".join(lines)

    def read_rows(self, settle):
        """화면 구조를 읽어 (parsed, rows) 또는 (None, 오류 글)"""
        good, out = self.dump_text(settle)
        if not good:
            return None, out[-1500:]
        self.last_dump = (time.time(), out)
        parsed = ui_parse_dump(out)
        return parsed, screen_rows(parsed)

    def recent_rows(self, age=15):
        """조작 직전 화면 (방금 읽은 화면 구조가 있으면) — 조작 전후 비교용. 모르면 None"""
        if not self.last_dump or time.time() - self.last_dump[0] > age:
            return None
        return screen_rows(ui_parse_dump(self.last_dump[1]))

    def after_screen(self, settle=0.5, limit=120, pre=None, verified=None, field=None):
        """조작 뒤 화면 (AI가 screen을 다시 부르는 왕복을 아낌) + 확인 줄. QAKIT_AI_AUTOSCREEN=0이면 끔.
        - 직전에 AI가 본 화면과 달라진 줄만 (+ 새로 · - 사라짐 · ~ 바뀜). 바뀐 게 절반을 넘으면 통째로.
        - pre(조작 직전 화면)와 같으면 0.3초 뒤 한 번 더 읽고, 그래도 같으면 '확인 안 됨' (헛조작 의심).
        - verified: 실행기가 이미 확인한 것 (expect 통과 등). field: (입력칸 대상, 넣은 글자) — 칸 값을 다시 읽어 비교."""
        if os.environ.get("QAKIT_AI_AUTOSCREEN", "1") == "0":
            return ""
        parsed, rows = self.read_rows(settle)
        if parsed is None:
            return ""
        noop = False
        if rows_same(pre, rows):
            time.sleep(0.3)
            again = self.read_rows(0.1)
            if again[0] is not None:
                parsed, rows = again
            noop = rows_same(pre, rows)
        diff, same = screen_diff(self.seen_rows, rows) if self.seen_rows is not None else (None, 0)
        if diff is not None:
            head = f"지금 화면 — 직전에 본 화면과 달라진 줄만 (+ 새로 · - 사라짐 · ~ 바뀜, 나머지 {same}줄 그대로 · 전체는 screen):"
            body = diff or ["(달라진 줄 없음)"]
        else:
            head, body = "지금 화면 (조작 뒤 자동으로 읽음):", [l for _, l, _ in rows]
        self.seen_rows = rows
        more = f"\n...({len(body) - limit}줄 더 — 전체는 screen)" if len(body) > limit else ""
        check = []
        if field:
            check.append(self.field_check(parsed, *field))
        if verified:
            check.append(f"확인됨: {verified}")
        elif noop:
            check.append("확인 안 됨: 조작 전후 화면 구조가 같음 — 눌러도 반응이 없었을 수 있음. "
                         "화면이 원래 안 바뀌는 조작이면 괜찮고, 아니면 screenshot으로 보거나 다른 대상·via: xcuitest (같은 조작을 그대로 반복하지 않는다)")
        elif pre is not None:
            n = len(diff) if diff is not None else "여러"
            check.append(f"확인됨: 화면 바뀜 ({n}줄)")
        return "\n\n" + head + "\n" + "\n".join(body[:limit]) + more + ("\n\n" + "\n".join(c for c in check if c) if check else "")

    def field_check(self, parsed, target, text):
        """type_text 뒤 칸의 값을 다시 읽어 넣은 글자와 비교 (Orca의 입력 다시 읽기). 비밀값·비밀번호 칸은 비교하지 않음."""
        if "{secret:" in text or not text:
            return ""
        el, _ = find_element(target, parsed)
        if not el or el["type"] in ("SecureTextField",):
            return ""
        now = el.get("value") or el.get("labelRaw") or ""
        if now == text:
            return "확인됨: 입력칸 값이 넣은 글자와 같음"
        if text in now:
            return f"확인 안 됨: 입력칸 값 \"{now[:60]}\" — 넣은 글자 말고 다른 글자도 있음 (지워지지 않았거나 두 번 들어감)"
        return f"확인 안 됨: 입력칸 값 \"{now[:60]}\" (넣은 글자 \"{text[:60]}\") — 서식이 붙는 칸이면 괜찮고, 아니면 다른 칸에 들어갔을 수 있음"

    def screen(self, all_=False, settle=0.3, query=None, under=None, max_lines=300):
        parsed, rows = self.read_rows(settle)
        if parsed is None:
            return False, rows
        scr = parsed["screen"] or {}
        lines = [f"화면 {scr.get('w')}x{scr.get('h')} pt · 요소 {len(parsed['elements'])}개 (#ID가 있으면 대상으로 그 ID를 쓴다)"]
        max_lines = int(min(max(max_lines or 300, 20), 1000))
        if all_:
            lines += [l for l in self.last_dump[1].splitlines() if l and not l.startswith("#")][:400]
            return True, "\n".join(lines)
        if query or under is not None:
            picked, note = filter_rows(rows, parsed, query, under)
            if picked is None:
                return False, note
            lines[0] += f" · {note}: {len(picked)}줄"
            body = [l for _, l, _ in picked]
        else:
            self.seen_rows = rows
            body = [l for _, l, _ in rows]
        lines += body[:max_lines]
        if len(body) > max_lines:
            lines.append(f"...({len(body) - max_lines}줄 생략 — query·under로 좁히거나 max를 늘린다)")
        return True, "\n".join(lines)

    def shot(self, width=None):
        """JPEG (simscreen, 안 되면 simctl · 안드로이드 screencap). 폭을 안 주면 기기에 맞춤: 태블릿(가로 900pt 넘음) 1024, 폰 600."""
        if not self.udid:
            return None
        if not width:
            wide = False
            with contextlib.suppress(Exception):
                parsed = ui_parse_dump(self.last_dump[1]) if self.last_dump else self.parsed_screen()[0]
                scr = (parsed or {}).get("screen") or {}
                wide = min(scr.get("w") or 0, scr.get("h") or 0) > 600   # 짧은 변 600pt(dp) 넘으면 태블릿
            width = 1024 if wide else 600
        width = int(min(max(width, 300), 1600))
        if self.ws.platform == "android":
            return android_shot_jpeg(self.udid, width)
        return screen_jpeg(self.udid, width)

    # ── 직접 터치 (tapflow 방식) ──
    def parsed_screen(self):
        """최근 화면 구조 (그 뒤로 화면이 크게 바뀌었거나 5초 넘었으면 다시 읽음). → (parsed, 오류)"""
        if self.last_dump:
            t, out = self.last_dump
            changed = self.ring.changed_since(t) if self.ring else None
            if changed is False and time.time() - t < 5:
                return ui_parse_dump(out), None
        good, out = self.dump_text(0.2)
        if not good:
            return None, out[-800:]
        self.last_dump = (time.time(), out)
        return ui_parse_dump(out), None

    def touch_helper(self):
        if self.touch is None:
            # iOS: 상주 실행기가 있으면 XCTest 이벤트 합성(늘 먹힘), 없으면 simtouch
            self.touch = AndroidTouch(self.udid) if self.ws.platform == "android" else DirectTouch(self.ws, self.udid)
        return self.touch

    def write_touch(self, kind, el, scr):
        """커서용 기록 (실행기와 같은 꼴, taps.jsonl)"""
        row = {"t": round(time.time(), 3), "kind": kind, "x": el["x"], "y": el["y"], "w": el["w"], "h": el["h"], "sw": scr["w"], "sh": scr["h"]}
        with contextlib.suppress(OSError):
            with open(taps_path(self.ws), "a", encoding="utf-8") as f:
                f.write(json.dumps(row) + "\n")

    @staticmethod
    def center(el, scr):
        """요소 중 화면에 보이는 부분의 가운데 (0~1)"""
        x0, y0 = max(el["x"], 0), max(el["y"], 0)
        x1, y1 = min(el["x"] + el["w"], scr["w"]), min(el["y"] + el["h"], scr["h"])
        return ((x0 + x1) / 2 / scr["w"], (y0 + y1) / 2 / scr["h"]), {"x": x0, "y": y0, "w": x1 - x0, "h": y1 - y0}

    def direct_tap(self, a):
        """대상 → 화면 구조에서 자리 → 터치 신호. 못 하면 None (XCUITest로 넘김). → (content, 오류)"""
        target = a["target"]
        parsed, err = self.parsed_screen()
        if err:
            return None
        el, why = find_element(target, parsed, strict=True)
        if not el:
            if why and why.startswith("같은 대상이"):
                return [{"type": "text", "text": f"❌ 누르지 않음 — {why}"}], True
            return None   # 화면에 없음·밖 → XCUITest가 기다렸다 누르게
        scr = parsed["screen"]
        els = parsed["elements"]
        i = next((k for k, e in enumerate(els) if e is el), None)
        j = covered_by(els, i, scr) if i is not None else None
        if j is not None:
            return [{"type": "text", "text": f"❌ 누르지 않음 — {_describe(els, i)} 의 가운데를 {_describe(els, j)} 가 덮고 있음. "
                                             "덮은 것을 먼저 닫거나, 정말 그 자리를 누르려면 via: xcuitest"}], True
        (x, y), rect = self.center(el, scr)
        pre = screen_rows(parsed)
        cond = a.get("expect")
        if cond:   # 누르기 전에 이미 맞으면 탭의 효과를 알 수 없음 (XCUITest 탭과 같은 규칙)
            already, _ = self.check_now(tap_condition(cond))
            if already:
                return [{"type": "text", "text": f"❌ 누르기 전에 이미 기대 효과가 맞음 → 탭의 효과를 확인할 수 없음: {mcp_yaml(cond)}"}], True
        self.write_touch("tap", rect, scr)
        t0 = time.time()
        good, line = self.touch_helper().tap(x, y)
        if not good:
            return None   # 터치 도우미가 안 됨 (비공개 API 바뀜 등) → XCUITest
        self.write_touch("tap-done", rect, scr)
        self.last_dump = None
        step = {"tap": target, **({"timeout": a["timeout"]} if a.get("timeout") is not None else {}), **({"expect": cond} if cond else {})}
        line_text = mcp_yaml(step) if len(step) > 1 else f"tap: {mcp_yaml(target)}"
        where = f"@{x:.3f},{y:.3f} ({el['type']}{' #' + el['id'] if el['id'] else ''})"
        if cond:
            good, out = self.check_now(tap_condition(cond), a.get("expect-timeout") or 10)
            if not good:
                return [{"type": "text", "text": f"단계: {line_text}\n❌ 탭 뒤 기대 효과가 나타나지 않음 (직접 터치 {where}) — 탭이 무시됐거나 다른 곳에 닿았을 수 있음\n{out[-600:]}"}], True
        note = ""
        auto = os.environ.get("QAKIT_AI_AUTOSCREEN", "1") != "0"
        if not cond and self.ring and not auto:   # 화면 구조로 확인하지 않을 때만 장면 크기로 추정
            changed = self.ring.wait_change(t0)
            if changed is False:
                note = "\n⚠️ 1초 안에 화면 변화 없음 — 직접 터치가 무시됐을 수 있음 (화면이 원래 안 바뀌는 탭이면 괜찮음. 확실히 하려면 expect를 주거나 via: xcuitest)"
        do_log_write(self.ws, {"step": line_text})
        took = int((time.time() - t0) * 1000)
        after = self.after_screen(pre=pre, verified="expect 맞음" if cond else None)
        return [{"type": "text", "text": f"단계: {line_text}\n✅ 직접 터치 {where} {took}ms{note}{after}"}], False

    def direct_gesture(self, name, a):
        """long_press·drag·tap_point 직접 터치. long_press·drag는 시나리오 단계(long-press·drag)로 기록, tap_point는 기록 안 함"""
        parsed, err = self.parsed_screen()
        if err:
            return [{"type": "text", "text": err}], True
        scr = parsed["screen"]
        def at(target):
            el, why = find_element(target, parsed)
            if not el:
                return None, None, why
            (x, y), rect = self.center(el, scr)
            return (x, y), rect, None
        if name == "tap_point":
            x, y = float(a["x"]) / scr["w"], float(a["y"]) / scr["h"]
            rect = {"x": float(a["x"]) - 1, "y": float(a["y"]) - 1, "w": 2, "h": 2}
            cmd = f"tap {x:.4f} {y:.4f} 60"
        elif name == "long_press":
            p, rect, why = at(a["target"])
            if not p:
                return [{"type": "text", "text": f"대상을 찾지 못함: {why}"}], True
            cmd = f"press {p[0]:.4f} {p[1]:.4f} {float(a.get('seconds') or 1.0):.2f}"
        else:   # drag
            p, rect, why = at(a["from"])
            if not p:
                return [{"type": "text", "text": f"시작 대상을 찾지 못함: {why}"}], True
            if a.get("to") is not None:
                q, _, why = at(a["to"])
                if not q:
                    return [{"type": "text", "text": f"끝 대상을 찾지 못함: {why}"}], True
            else:
                d = float(a.get("distance") or 0.3)
                dx, dy = {"up": (0, -d), "down": (0, d), "left": (-d, 0), "right": (d, 0)}[a.get("dir") or "up"]
                q = (min(max(p[0] + dx, 0.02), 0.98), min(max(p[1] + dy, 0.02), 0.98))
            cmd = f"swipe {p[0]:.4f} {p[1]:.4f} {q[0]:.4f} {q[1]:.4f} {float(a.get('seconds') or 0.5):.2f}"
        pre = screen_rows(parsed)
        kind = {"tap_point": "tap", "long_press": "press", "drag": "drag"}[name]
        start = (rect["x"] + rect["w"] / 2) / scr["w"], (rect["y"] + rect["h"] / 2) / scr["h"]
        touch_mark(self.ws, kind, *start)   # 커서는 실제로 누르는 좌표 그대로
        good, line = self.touch_helper().send(cmd)
        if name == "drag":
            touch_mark(self.ws, "drag-done", *q)
        else:
            touch_mark(self.ws, kind + "-done", *start)
        self.last_dump = None
        if not good:
            return [{"type": "text", "text": f"직접 터치 실패: {line}"}], True
        if name == "tap_point":
            return [{"type": "text", "text": f"직접 터치: tap_point {mcp_yaml(a)} → {line} (좌표라 기록하지 않음 — 시나리오로 옮길 수 없음)"
                                             + self.after_screen(pre=pre)}], False
        step = gesture_step(name, a)
        do_log_write(self.ws, {"step": step})
        return [{"type": "text", "text": f"단계: {step}\n✅ 직접 터치 → {line}{self.after_screen(pre=pre)}"}], False

    def call(self, name, a):
        """→ (content 목록, 오류인가). 실패에는 오류 코드와 다음에 할 일을 붙인다."""
        content, err = self._call(name, a)
        if err and content and content[-1].get("type") == "text" and "오류 코드:" not in content[-1]["text"]:
            content[-1] = {**content[-1], "text": content[-1]["text"] + "\n" + failure_code(content[-1]["text"])}
        return content, err

    def _call(self, name, a):
        if name == "tap_point" and not self.direct:   # 시뮬레이터를 찾기 전에 거절 (장면 보관 시작은 기기 찾기로 느릴 수 있음)
            return [{"type": "text", "text": "tap_point는 직접 터치 모드(AI QA)에서만"}], True
        if self.ring is None and name in MCP_ACTIONS and os.environ.get("QAKIT_AI_VIDEO", "1") != "0" \
                and self.ws.platform != "android":   # 장면 보관은 simscreen (iOS)
            if self.udid:   # 못 찾았으면(simctl이 멈춤 등) 다음 조작 때 다시
                self.ring = FrameRing(self.udid)
                self.ring.start()
        text = lambda t: [{"type": "text", "text": t}]
        if name == "get_testing_guide":
            return text(MCP_GUIDE), False
        if name == "launch":
            ok_, out = self.do("launch")
            return text(out), not ok_
        if name == "screen":
            ok_, out = self.screen(bool(a.get("all")), query=a.get("query"), under=a.get("under"), max_lines=a.get("max") or 300)
            return text(out), not ok_
        if name == "screenshot":
            data = self.shot(a.get("width"))
            if not data:
                return text("사진을 찍지 못함 (시뮬레이터만, 켜져 있어야 함)"), True
            return [{"type": "image", "data": base64.b64encode(data).decode(), "mimeType": "image/jpeg"}], False
        if name in ("long_press", "drag", "tap_point") and self.direct:
            return self.direct_gesture(name, a)
        if name in ("long_press", "drag"):   # XCUITest로 (시나리오 단계 그대로)
            line = gesture_step(name, a)
            pre = self.recent_rows()
            ok_, out = self.do(line)
            return [{"type": "text", "text": f"단계: {line}\n{out}" + (self.after_screen(pre=pre) if ok_ else "")}], not ok_
        if name == "tap" and self.direct and a.get("via") != "xcuitest":
            res = self.direct_tap(a)
            if res is not None:
                return res
        if name == "tap" and "index" not in (a["target"] if isinstance(a["target"], dict) else {}):
            parsed, err = self.parsed_screen()   # 같은 대상이 여럿이면 실행기가 첫째를 누르므로 먼저 알려 준다
            if parsed:
                el, why = find_element(a["target"], parsed, strict=True)
                if not el and why and why.startswith("같은 대상이"):
                    return text(f"❌ 누르지 않음 — {why}"), True
        if name == "step" and a.get("steps"):
            lines = [str(x).strip() for x in a["steps"] if str(x).strip()]
            pre = self.recent_rows()
            outs = []
            for k, line in enumerate(lines):
                ok_, out = self.do(line)
                outs.append(f"{k + 1}. {line}\n{out.strip()[-800:]}")
                if not ok_:
                    rest = f"\n(남은 {len(lines) - k - 1}단계는 하지 않음)" if k + 1 < len(lines) else ""
                    return text("\n".join(outs) + rest + self.after_screen()), True
            return text("\n".join(outs) + self.after_screen(pre=pre)), False
        if name == "logs":
            if self.ws.platform != "android":
                return text("logs는 지금 안드로이드만 (iOS는 qakit 실행 결과의 로그를 보세요)"), True
            args_ = ["android", "logs", "--since", str(a.get("since") or "5m"), "--level", str(a.get("level") or "W"), "-n", "200"]
            if a.get("grep"):
                args_ += ["--grep", str(a["grep"])]
            if a.get("crash"):
                args_ += ["--crash"]
            code, out = self.qakit(*args_, timeout=60)
            return text(out[-8000:] or "로그 없음"), code != 0
        if name in ("tap", "type_text", "swipe", "wait_for", "expect", "step"):
            if name == "tap":
                target = a["target"]   # timeout·expect는 단계 키 (대상 안이 아님)
                step = {"tap": target, **({"timeout": a["timeout"]} if a.get("timeout") is not None else {}),
                        **({"expect": a["expect"]} if a.get("expect") else {})}
                line = mcp_yaml(step) if len(step) > 1 else f"tap: {mcp_yaml(target)}"
            elif name == "type_text":
                line = f"type: {mcp_yaml({'into': a['into'], 'text': a['text']})}"
            elif name == "swipe":
                line = f"swipe: {mcp_yaml({'on': a['on'], 'dir': a['dir']})}"
            elif name == "wait_for":
                line = f"wait: {mcp_yaml({'for': a['target'], 'timeout': a.get('timeout') or 10})}"
            elif name == "expect":
                line = f"expect: {mcp_yaml(a['condition'])}"
            else:
                line = str(a["yaml"]).strip()
            pre = self.recent_rows() if name in ("tap", "swipe", "step") else None
            ok_, out = self.do(line)
            more = ""
            if ok_ and name in ("tap", "swipe", "step"):
                more = self.after_screen(pre=pre, verified="expect 맞음" if name == "tap" and a.get("expect") else None)
            elif ok_ and name == "type_text":
                more = self.after_screen(field=(a["into"], str(a["text"])))
            elif ok_ and name in ("wait_for", "expect"):
                more = "\n확인됨: 조건 맞음"
            return text(f"단계: {line}\n{out}{more}"), not ok_
        if name == "recorded_steps":
            steps, from_launch = do_log_read(self.ws)
            head = "launch 이후" if from_launch else "launch 기록 없음 (앞 상태에 기대는 단계가 섞였을 수 있음 — launch부터 다시)"
            return text(f"{head} {len(steps)}단계\n" + "\n".join(f"- {s}" for s in steps)), False
        if name == "list_scenarios":
            rows = [f"{s['name']} — {s['title']}" + (f" [{', '.join(s['tags'])}]" if s["tags"] else "")
                    + (f" 최근: {''.join('✓' if r == 'pass' else '✗' if r == 'fail' else '·' for r in s['recent'][-5:])}" if s["recent"] else "")
                    for s in ui_scenarios(self.ws)]
            return text(f"시나리오 {len(rows)}개\n" + "\n".join(rows)), False
        if name == "find_ids":
            term = str(a.get("query") or "").lower()
            ids = sorted(known_ids(self.ws))
            hits = [i for i in ids if term in i.lower()]
            return text(f"앱 ID {len(ids)}개 중 '{term}' {len(hits)}개\n" + "\n".join(hits[:60])
                        + (f"\n…({len(hits) - 60}개 더)" if len(hits) > 60 else "")), False
        if name == "list_common_steps":
            rows = []
            for f in sorted((self.ws.root / "steps").glob("*.qa.yml")):
                head = {}
                with contextlib.suppress(Exception):
                    head = scenario_tools.parse_yaml(f.read_text(encoding="utf-8")) or {}
                rows.append(f"{f.name[:-len('.qa.yml')]} — {head.get('name', '')}"
                            + (f" (끝나면: {json.dumps(head['start'], ensure_ascii=False)})" if head.get("start") else ""))
            return text(f"공통 단계 {len(rows)}개 (step 도구로 \"use: <이름>\")\n" + "\n".join(rows)), False
        if name == "read_scenario":
            folder = "steps" if a.get("kind") == "step" else "scenarios"
            nm = str(a["name"]).removesuffix(".qa.yml")
            f = self.ws.root / folder / f"{nm}.qa.yml"
            if not re.fullmatch(r"[A-Za-z0-9가-힣_.\-]+", nm) or not f.exists():
                return text(f"{folder}/{nm}.qa.yml 없음"), True
            return text(self.mask(f.read_text(encoding="utf-8"))[:6000]), False
        if name == "run_scenario":
            code, out = self.qakit("run", a["name"], "--serve", *(["--reuse-app"] if a.get("reuse_app") else []), timeout=900)
            return text(out[-6000:]), code != 0
        if name == "save_scenario":
            nm = a["name"]
            if not re.fullmatch(r"[a-z0-9][a-z0-9\-]*", nm):
                return text("이름은 영문 소문자·숫자·- 만 (예: login-03-empty-password)"), True
            args_ = ["do", "save", nm, "--title", a["title"]]
            for t in a.get("tags") or []:
                args_ += ["--tag", t]
            if a.get("start"):
                args_ += ["--start", a["start"]]
            if a.get("overwrite"):
                args_ += ["--force"]
            code, out = self.qakit(*args_)
            if code != 0:
                return text(out[-3000:]), True
            code, run_out = self.qakit("run", nm, "--serve", timeout=900)   # 앱을 새로 켜고 처음부터
            if code == 0:
                return text(f"scenarios/{nm}.qa.yml 저장 — 새로 켠 앱에서 재생 통과\n{out[-1500:]}"), False
            src = self.ws.root / "scenarios" / f"{nm}.qa.yml"
            dst = self.ws.root / ".qakit" / "drafts" / f"{nm}.qa.yml"
            dst.parent.mkdir(parents=True, exist_ok=True)
            if src.exists():
                shutil.move(str(src), str(dst))
                update_readme(self.ws)
            return text(f"재생 실패 → 저장하지 않고 {dst.relative_to(self.ws.root)}로 옮김. 고친 뒤 launch부터 다시 기록하세요.\n"
                        + run_out[-4000:]), True
        if name == "report_issue":
            if not a.get("reproduced"):
                return text("먼저 launch부터 같은 단계로 한 번 더 재현한 뒤 reproduced: true로 보고하세요."), True
            d = self.session_dir()
            self.issues += 1
            shot = self.shot(width=600)
            shot_name = f"issue-{self.issues}.jpg"
            if shot:
                (d / shot_name).write_bytes(shot)
            video_name = f"issue-{self.issues}.mp4"
            video_len = self.ring.save(d / video_name) if self.ring else None   # 보고 직전 최대 30초
            md = [f"## {self.issues}. {a['title']} ({a['severity']})", "", "재현 단계:", *[f"1. `{s}`" for s in a["steps"]], "",
                  f"- 기대: {a['expected']}", f"- 실제: {a['actual']}"] + ([f"- 사진: ![{shot_name}]({shot_name})"] if shot else []) \
                + ([f"- 영상 (보고 직전 {video_len}초): [{video_name}]({video_name})"] if video_len else []) + [""]
            with open(d / "issues.md", "a", encoding="utf-8") as f:
                f.write(self.mask("\n".join(md)) + "\n")
            with open(d / "issues.jsonl", "a", encoding="utf-8") as f:
                f.write(self.mask(json.dumps(dict(a, n=self.issues, screenshot=shot_name if shot else None,
                                                  video=video_name if video_len else None), ensure_ascii=False)) + "\n")
            return text(f"문제 {self.issues} 기록: {results_rel(self.ws, d)}/issues.md" + (f" (사진 {shot_name})" if shot else "")
                        + (f" (영상 {video_len}초)" if video_len else "")), False
        return text(f"모르는 도구: {name}"), True


def ai_engines():
    """UI에서 고를 AI: 설치·로그인 상태. qakit은 토큰을 다루지 않고 이 CLI들을 부른다."""
    out = []
    claude = shutil.which("claude")
    if claude:
        ver = run([claude, "--version"], check=False).stdout.strip().split(" ")[0]
        auth = {}
        with contextlib.suppress(ValueError):
            auth = json.loads(run([claude, "auth", "status"], check=False).stdout or "{}")
        out.append({"id": "claude", "name": "Claude Code", "version": ver, "ready": bool(auth.get("loggedIn")),
                    "note": f"로그인: {auth.get('authMethod')}" if auth.get("loggedIn") else "로그인 필요: 터미널에서 claude 실행 후 /login",
                    "tested": True})
    else:
        out.append({"id": "claude", "name": "Claude Code", "ready": False, "note": "설치 필요 (claude.com/claude-code)", "tested": True})
    codex = shutil.which("codex")
    if codex:
        ver = run([codex, "--version"], check=False).stdout.strip()
        st = run([codex, "login", "status"], check=False)
        out.append({"id": "codex", "name": "Codex", "version": ver, "ready": st.returncode == 0,
                    "note": (st.stdout or st.stderr).strip()[:80] or ("로그인됨" if st.returncode == 0 else "codex login 필요"),
                    "tested": False})
    else:
        out.append({"id": "codex", "name": "Codex", "ready": False, "note": "설치 필요 (npm i -g @openai/codex)", "tested": False})
    return out


def ai_scenario_prompt(goal, minutes, name=None, tags=None, start=None, source=None, context=None):
    """시나리오 만들기 모드: 문제 찾기가 아니라, 다음부터 AI 없이 매번 통과하는 시나리오를 남긴다.
    source: 앱 소스 폴더(읽기 전용) — 화면 코드·흐름·ID를 확인. context: 바탕이 될 AI QA 결과(보고서·통과 단계)."""
    meta = [f"이름: {name}" if name else "이름: 직접 정한다 (화면-번호-내용, 예: login-03-empty-password. list_scenarios로 겹치지 않게)",
            f"태그: {', '.join(tags)}" if tags else "태그: 알맞게 (없어도 됨)",
            f"시작 공통 단계: {start} — launch 다음에 step 도구로 \"use: {start}\"를 밟는다 (save_scenario에는 start를 주지 않음, 이미 기록됨)"
            if start else "시작 공통 단계: 필요하면 list_common_steps에서 골라 launch 다음 step으로 \"use: <이름>\""]
    src = (f"""
앱 소스(읽기만, 고칠 수 없음): {source}
- Grep·Glob·Read로 해당 화면의 View/ViewController 코드를 찾아 흐름(어떤 버튼이 어디로 가는지)·조건(로그인·빈 목록 등)·요소를 확인한다.
- 자동 ID는 '타입이름.프로퍼티' (예: LoginView.loginButton), 앱이 직접 붙인 ID는 accessibilityIdentifier("…"). find_ids로 앱 ID 목록에서 찾을 수 있다.
- 시나리오의 근거는 실제 화면(screen)이다. 소스와 화면이 다르면 화면을 따른다. 소스를 읽는 데 시간을 다 쓰지 말고, 필요한 화면만.
""" if source else "")
    ctx = f"""
바탕이 될 AI QA 결과 (이미 확인된 흐름 — 이걸 재사용 시나리오로 옮긴다. 확인된 흐름마다 시나리오 하나):
{context}
""" if context else ""
    return f"""만들 시나리오: {goal}
{chr(10).join(meta)}
{src}{ctx}
qakit MCP 도구로 이 흐름의 시나리오(.qa.yml)를 만든다. 문제 찾기가 목적이 아니라, 다음부터 AI 없이 매번 통과하는 시나리오를 남기는 것이 목적이다. qakit 도구 말고 다른 도구는 없다.
1. list_scenarios·list_common_steps로 있는 것을 보고, 비슷한 시나리오 하나를 read_scenario로 읽어 스타일을 맞춘다. 같은 흐름이 이미 있으면 새로 만들지 말고 그 이름을 보고한다.
2. launch로 시작하고 screen으로 화면을 읽으며 흐름을 밟는다. 조작 도구마다 why(왜 하는지 한 줄)를 준다.
3. 대상은 screen에 나온 #ID를 우선 쓴다. 라벨은 바뀌기 쉬우니 ID가 없을 때만. 화면이 바뀌는 tap에는 expect(다음 화면의 핵심 요소)를 붙이고, 마지막에 목표가 이뤄졌는지 expect로 확인한다.
4. 실패하거나 헤맨 단계가 섞였으면 launch부터 다시 깨끗하게 밟는다 (recorded_steps로 확인 — 저장되는 것은 마지막 launch 이후 통과한 단계).
5. save_scenario로 저장한다 — 새로 켠 앱에서 재생해 통과해야 남는다. 실패하면 원인(대신 이 대상? 제안 포함)을 보고 고쳐 launch부터 다시.
6. 앱 데이터를 지우거나 되돌릴 수 없는 일(삭제·탈퇴·결제·게시)은 하지 않는다. 그런 흐름이면 그 직전까지만 만들고 보고한다.
7. 시간은 약 {minutes}분이다.
8. 마지막 답변은 한국어 마크다운으로: 저장한 시나리오 이름·제목, 단계 요약, 확인(expect)한 것, 넣지 못한 것과 이유."""


def ai_prompt(goal, minutes, save, direct=False):
    rule = ("확인한 정상 경로는 launch부터 다시 깨끗하게 밟은 뒤 save_scenario로 남긴다 (재생 통과해야 저장)."
            if save else "시나리오는 저장하지 않는다 (save_scenario 쓰지 않음). 남길 만한 경로는 보고서에 단계로 적는다.")
    return f"""목표: {goal}

qakit MCP 도구로 이 앱(시뮬레이터·에뮬레이터)을 직접 QA한다. qakit 도구 말고 다른 도구는 없다.
1. get_testing_guide를 먼저 읽고 그대로 따른다.
2. launch로 시작하고 screen으로 화면을 읽으며 진행한다. 조작 도구마다 why(왜 하는지 한 줄)를 준다.
3. 문제는 launch부터 같은 단계로 재현한 뒤 report_issue로 남긴다. 확실하지 않으면 보고서에 '확인 필요'로만.
4. {rule}
5. 시간은 약 {minutes}분이다. 목표 범위 밖은 하지 않는다.
6. 마지막 답변은 지침의 보고 형식으로, 한국어 마크다운.{chr(10) + "7. 누르기는 직접 터치(손가락처럼, 빠름)다. long_press·drag도 같은 방식이고, tap_point(좌표)는 화면 구조에 이름이 없는 곳만. 탭 뒤 '화면 변화 없음' 경고가 나오면 expect를 주거나 via: xcuitest로 다시." if direct else ""}"""


AI_CHAT_SYSTEM = """너는 qakit ui의 채팅창에서 QA 담당자와 대화하며 모바일 앱(시뮬레이터·에뮬레이터)을 대신 조작하는 QA 도우미다.
- 쓸 수 있는 것은 qakit MCP 도구뿐이다. QA(문제 찾기)를 맡을 때만 get_testing_guide를 먼저 읽는다 — 단순 조작·질문이면 바로 한다.
- 사용자가 말한 만큼만 한다. 범위가 모호하면 짧게 되묻는다. 앱을 처음부터 다시 켜는 launch는 필요할 때만 (지금 화면에서 이어서 하는 게 기본).
- 조작 도구마다 why(왜 하는지 한 줄)를 준다. 화면은 screen으로 읽고, 필요할 때만 screenshot.
- 되돌릴 수 없는 일(삭제·탈퇴·결제·게시·실제 전송)은 사용자가 이 대화에서 분명히 시키기 전에는 하지 않는다.
- 문제를 찾으면 재현한 뒤 report_issue로 남긴다. 사용자가 시나리오로 남기라고 하면 save_scenario.
- 답은 한국어로 짧게: 한 일, 본 것(화면·결과), 다음에 할 수 있는 것. 긴 보고서 형식은 쓰지 않는다."""


# 앱 소스를 읽게 할 때 (읽기 전용): 비밀값이 든 파일은 Read·Grep·Glob 모두 막는다 (Claude Code 거부 규칙 — gitignore 꼴).
# 실행 폴더를 앱 폴더로 두므로 작업공간(secrets.txt)은 애초에 읽을 수 없는 곳이고, 그래도 경로로 한 번 더 막는다.
AI_SOURCE_DENY = ["**/secrets*", "**/*.secret*", "**/.env", "**/.env.*", "**/local.properties", "**/keystore/**", "**/*.keystore",
                  "**/*.jks", "**/*.p12", "**/*.pem", "**/*.key", "**/*.mobileprovision", "**/google-services.json",
                  "**/GoogleService-Info.plist", "**/*credential*", "**/*Credential*"]

AI_SOURCE_GUIDE = """앱 소스 읽기 (Read·Grep·Glob, 읽기 전용 — 지금 폴더가 앱 소스다):
- 화면만으로 모호할 때 소스를 본다: 이 버튼·토글이 무엇을 하는지, 어떤 조건에서 화면·문구가 뜨는지, ID·문구가 어디서 정의되는지, 이 동작이 의도된 것인지.
- 통째로 읽지 말고 Grep으로 화면에 보이는 글자·ID·화면 이름을 찾아 필요한 파일·줄만 Read한다.
- 결론의 근거는 실제 화면이다. 소스와 화면이 다르면 화면을 따르고 그 차이를 알린다.
- 답에 근거 소스를 '파일:줄'로 짧게 붙인다.
- 비밀값 파일(secrets·keystore·.env 등)은 막혀 있다. 읽으려 하지 않는다."""


def ai_workspace_context(ws):
    """AI에게 처음부터 알려 줄 작업공간 사정 (도구로 하나씩 찾는 왕복을 아낌): 기기·빌드·앱, 공통 단계, 시나리오, 비밀값 키 이름.
    비밀값은 키 이름만 (값은 절대 넣지 않음)."""
    android = ws.platform == "android"
    app = getattr(ws, "package", None) if android else getattr(ws, "bundle_id", None)
    lines = ["## 이 작업공간 (미리 알려 줌 — list_common_steps·list_scenarios를 다시 부르지 않아도 됨)",
             f"- {ws.name}: {'안드로이드 에뮬레이터 ' + str(ws.emulator) if android else 'iOS 시뮬레이터 ' + str(ws.simulator)}"
             f" · 빌드 {ws.build}" + (f" · 앱 {app}" if app else "")
             + (" · 화면 좌표는 dp" if android else " · 화면 좌표는 pt")]
    steps = []
    for f in sorted((ws.root / "steps").glob("*.qa.yml")):
        head = {}
        with contextlib.suppress(Exception):
            head = scenario_tools.parse_yaml(f.read_text(encoding="utf-8")) or {}
        note = ""
        with contextlib.suppress(OSError):   # 파일 맨 위 주석 첫 줄 = 무엇을 하는 단계인가
            first = next((l for l in f.read_text(encoding="utf-8").splitlines() if l.strip()), "")
            note = first.lstrip("# ").strip() if first.startswith("#") else ""
        steps.append(f"  - use: {f.name[:-len('.qa.yml')]} — {(head.get('name') or note)[:140]}")
    if steps:
        lines += ["- 공통 단계 (step 도구로 \"use: <이름>\" — 여러 화면을 한 번에 지나감. 맞는 것이 있으면 하나씩 누르지 말고 이것부터):", *steps]
    with contextlib.suppress(Exception):
        sc = ui_scenarios(ws)
        if sc:
            lines.append("- 시나리오: " + ", ".join(f"{x['name']}({x['title'][:40]})" for x in sc[:30])
                         + (f" 외 {len(sc) - 30}개" if len(sc) > 30 else ""))
    with contextlib.suppress(Exception):
        keys = sorted(ws.secrets())
        if keys:
            lines.append("- 비밀값 키 (입력은 {secret:키}, 값은 묻지도 출력하지도 않음): " + ", ".join(keys))
    lines.append("- 조작 도구(tap·swipe·type_text·step)의 결과에 조작 뒤 화면(직전과 달라진 줄)과 확인 줄이 붙어 온다 — "
                 "그걸로 충분하면 screen을 다시 부르지 않는다.")
    if android:
        lines.append("- 앱이 죽거나 멈추거나 네트워크 오류가 의심되면 logs 도구로 로그·크래시를 본다.")
    return "\n".join(lines)


AI_MODELS = {"claude": ["opus", "sonnet", "haiku"]}   # claude --model 별칭 (계정 기본은 빈 값)


AI_EFFORTS = ("low", "medium", "high", "xhigh", "max")   # claude --effort


def ai_command(engine, ws, d, prompt, turns, read_source=False, direct=False, chat=None, model=None, effort=None):
    """AI CLI 명령 (qakit 도구만 허용, read_source면 앱 소스 읽기(Read·Grep·Glob)도 — 셸·수정은 막음).
    chat: {"id": 세션 uuid, "resume": 이어서인가} — 채팅창 (대화를 이어 가도록 세션을 남긴다)."""
    build = qakit_child_args(ws)   # UI를 --build release · --slim으로 열었으면 AI도 같은 앱 · 같은 시뮬레이터를 (없으면 debug 앱을 조작함)
    mcp = {"command": str(KIT_DIR / "bin" / "qakit"), "args": ["-w", str(ws.root), *build, "mcp"],
           "env": {"QAKIT_AI_DIR": str(d), **({"QAKIT_TOUCH": "direct"} if direct else {})}}
    if engine == "claude":
        cfg = d / "mcp.json"
        cfg.write_text(json.dumps({"mcpServers": {"qakit": mcp}}, ensure_ascii=False, indent=2), encoding="utf-8")
        read_source = bool(read_source and ws.app_dir)
        tools = ["--tools", "Read,Grep,Glob", "--allowedTools", "mcp__qakit,Read,Grep,Glob",
                 "--disallowedTools", ",".join([f"Read({p})" for p in AI_SOURCE_DENY]
                                               + [f"Read(/{ws.secrets_path})", f"Read(/{ws.root}/**)"])] if read_source \
            else ["--tools", "", "--allowedTools", "mcp__qakit"]
        system = "\n\n".join(([AI_CHAT_SYSTEM] if chat else []) + [ai_workspace_context(ws)] + ([AI_SOURCE_GUIDE] if read_source else []))
        session = (["--resume", chat["id"]] if chat["resume"] else ["--session-id", chat["id"]]) if chat else ["--no-session-persistence"]
        session += ["--append-system-prompt", system]
        return [shutil.which("claude") or "claude", "-p", prompt, "--output-format", "stream-json", "--verbose",
                "--strict-mcp-config", "--mcp-config", str(cfg), *tools,
                "--permission-mode", "dontAsk", "--max-turns", str(turns), *session,
                *(["--model", model] if model in AI_MODELS["claude"] else []),
                *(["--effort", effort] if effort in AI_EFFORTS else [])]
    # codex (이 Mac에 없어 시험하지 못함): exec + JSON 이벤트, 읽기 전용 샌드박스, MCP는 -c로
    toml = lambda v: json.dumps(v, ensure_ascii=False)
    return [shutil.which("codex") or "codex", "exec", "--json", "--skip-git-repo-check", "-s", "read-only",
            "-c", f"mcp_servers.qakit.command={toml(mcp['command'])}", "-c", f"mcp_servers.qakit.args={toml(mcp['args'])}",
            "-c", f"mcp_servers.qakit.env={{QAKIT_AI_DIR={toml(str(d))}}}", prompt]


def ai_cwd(ws, read_source):
    """AI CLI를 띄울 폴더: 소스를 읽게 하면 앱 폴더 (그 밖 — 작업공간의 secrets.txt 등 — 은 읽기 허용 범위 밖), 아니면 작업공간"""
    return ws.app_dir if read_source and ws.app_dir else ws.root


def ai_events(engine, obj):
    """에이전트 출력 한 줄(JSON) → 보여 줄 사건들 [{kind: info|text|tool|result|error, text}] + 결과 정보"""
    ev, res = [], None
    if engine == "claude":
        t = obj.get("type")
        if t == "system" and obj.get("subtype") == "init":
            st = {m.get("name"): m.get("status") for m in obj.get("mcp_servers") or []}
            n = sum(1 for x in obj.get("tools") or [] if str(x).startswith("mcp__qakit"))
            ev.append({"kind": "info" if st.get("qakit") == "connected" else "error",
                       "text": f"시작 · 모델 {obj.get('model')} · qakit {st.get('qakit', '없음')} (도구 {n}개)"})
        elif t == "assistant":
            for c in (obj.get("message") or {}).get("content") or []:
                if c.get("type") == "text" and c.get("text", "").strip():
                    ev.append({"kind": "text", "text": c["text"].strip()})
                elif c.get("type") == "tool_use":
                    inp = dict(c.get("input") or {})
                    why = inp.pop("why", None)
                    ev.append({"kind": "tool", "text": f"{str(c.get('name', '')).replace('mcp__qakit__', '')} "
                               f"{json.dumps(inp, ensure_ascii=False)[:160] if inp else ''}".strip(), "why": why})
        elif t == "result":
            res = {"text": obj.get("result") or "", "cost": obj.get("total_cost_usd"), "turns": obj.get("num_turns"),
                   "error": bool(obj.get("is_error")), "subtype": obj.get("subtype")}
    else:   # codex: 알려진 몇 가지 꼴만, 나머지는 건너뜀
        item = obj.get("item") or obj.get("msg") or {}
        typ = item.get("type") or obj.get("type")
        text = item.get("text") or item.get("message")
        if typ in ("agent_message", "assistant_message") and text:
            ev.append({"kind": "text", "text": str(text).strip()})
            res = {"text": str(text).strip(), "cost": None, "turns": None, "error": False, "subtype": None} \
                if obj.get("type") in ("item.completed",) else None
        elif typ in ("mcp_tool_call", "tool_call") and item.get("tool"):
            ev.append({"kind": "tool", "text": f"{item.get('tool')} {json.dumps(item.get('arguments') or {}, ensure_ascii=False)[:160]}"})
        elif obj.get("type") == "error" or typ == "error":
            ev.append({"kind": "error", "text": str(obj.get("message") or item)[:300]})
    return ev, res


AI_STEP_TOOLS = ("tap", "type_text", "swipe", "wait_for", "expect", "step")


def ai_session_info(ws, d, full=False):
    """results/ai/<시각>/ → 요약 (목록용) 또는 전체 (상세: 보고서·기록·문제·에이전트 사건·제안 단계)."""
    meta, rows, issues = {}, [], []
    with contextlib.suppress(OSError, ValueError):
        meta = json.loads((d / "meta.json").read_text(encoding="utf-8"))
    with contextlib.suppress(OSError):
        for line in (d / "log.jsonl").read_text(encoding="utf-8").splitlines():
            with contextlib.suppress(ValueError):
                rows.append(json.loads(line))
    with contextlib.suppress(OSError):
        for line in (d / "issues.jsonl").read_text(encoding="utf-8").splitlines():
            with contextlib.suppress(ValueError):
                issues.append(json.loads(line))
    # 제안 단계: 마지막으로 성공한 launch 이후 통과한 조작 (도구 결과 첫 줄 "단계: <글>")
    steps, from_launch, saved = [], False, []
    for r in rows:
        if not r.get("ok"):
            continue
        if r.get("tool") == "launch":
            steps, from_launch = [], True
        elif r.get("tool") in AI_STEP_TOOLS and str(r.get("summary", "")).startswith("단계: "):
            steps.append(r["summary"].split("\n")[0][len("단계: "):])
        elif r.get("tool") == "save_scenario":
            saved.append((r.get("args") or {}).get("name"))
    report = (d / "report.md").read_text(encoding="utf-8") if (d / "report.md").exists() else None
    started = meta.get("started") or (rows[0]["at"] if rows else None)
    ended = meta.get("ended") or (rows[-1]["at"] if rows else None)
    seconds = None
    with contextlib.suppress(TypeError, ValueError):
        seconds = round((datetime.datetime.fromisoformat(ended) - datetime.datetime.fromisoformat(started)).total_seconds())
    info_ = {"dir": results_rel(ws, d), "name": d.name, "goal": meta.get("goal"), "client": meta.get("client"), "mode": meta.get("mode") or "qa",
             "via": meta.get("via") or "MCP", "started": started, "ended": ended, "seconds": seconds,
             "cost": meta.get("cost"), "turns": meta.get("turns_used"), "code": meta.get("code"), "calls": len(rows),
             "failed": sum(1 for r in rows if not r.get("ok")), "issues": len(issues), "report": report is not None,
             "steps": len(steps), "saved": [x for x in saved if x]}
    if not full:
        return info_
    events = []
    engine = "codex" if "codex" in str(meta.get("client") or "").lower() else "claude"
    with contextlib.suppress(OSError):
        for line in (d / "agent.jsonl").read_text(encoding="utf-8").splitlines():
            with contextlib.suppress(ValueError):
                events += ai_events(engine, json.loads(line))[0]
    return dict(info_, report=report, rows=rows, issueList=issues, events=events, stepList=steps, fromLaunch=from_launch)


def ai_session_context(ws, d, limit=6000):
    """AI QA 세션 → 시나리오 만들기에 넘길 바탕 (목표·보고서·통과 단계·문제). 너무 길면 자른다."""
    full = ai_session_info(ws, d, full=True)
    parts = [f"- 그때 목표: {full.get('goal') or '(터미널에서 연결한 AI)'}"]
    if full.get("stepList"):
        parts.append("- 그때 통과한 단계 (마지막 launch부터):\n" + "\n".join(f"  {s}" for s in full["stepList"]))
    if full.get("issueList"):
        parts.append("- 그때 보고한 문제 (이 흐름은 시나리오에 넣지 않거나, 문제가 고쳐졌는지 확인하는 단계로):\n"
                     + "\n".join(f"  · {x.get('title')} ({x.get('severity')})" for x in full["issueList"]))
    if full.get("saved"):
        parts.append("- 이미 저장한 시나리오: " + ", ".join(full["saved"]))
    if full.get("report"):
        parts.append("- 보고서:\n" + full["report"].strip())
    return masker(ws.secrets())("\n".join(parts))[:limit]


def ai_sessions(ws):
    root = ws.results_dir / "ai"
    if not root.is_dir():
        return []
    return [ai_session_info(ws, d) for d in sorted((x for x in root.iterdir() if x.is_dir()), reverse=True)]


def cmd_mcp(args):
    if args.action == "install":
        return mcp_install(find_workspace(args.workspace), args)
    out = sys.stdout
    sys.stdout = sys.stderr   # 프로토콜 외 출력(안내 문구 등)이 stdout에 섞이지 않게
    ws = find_workspace(args.workspace)
    session = McpSession(ws)
    tools = mcp_tools(direct=session.direct)

    def send(msg):
        out.write(json.dumps(msg, ensure_ascii=False) + "\n")
        out.flush()

    try:
        mcp_loop(session, tools, send)
    finally:
        if session.ring:
            session.ring.stop()


def mcp_loop(session, tools, send):
    for raw in sys.stdin:
        raw = raw.strip()
        if not raw:
            continue
        try:
            msg = json.loads(raw)
        except ValueError:
            send({"jsonrpc": "2.0", "id": None, "error": {"code": -32700, "message": "parse error"}})
            continue
        mid, method, params = msg.get("id"), msg.get("method"), msg.get("params") or {}
        if mid is None:   # 알림 (notifications/initialized 등)
            continue
        try:
            if method == "initialize":
                want = params.get("protocolVersion")
                session.client = (params.get("clientInfo") or {}).get("name")
                result = {"protocolVersion": want if want in MCP_PROTOCOLS else MCP_PROTOCOLS[0],
                          "capabilities": {"tools": {}},
                          "serverInfo": {"name": "qakit", "version": kit_version()},
                          "instructions": MCP_INSTRUCTIONS}
            elif method == "ping":
                result = {}
            elif method == "tools/list":
                result = {"tools": tools}
            elif method == "tools/call":
                name, a = params.get("name"), dict(params.get("arguments") or {})
                why = a.pop("why", None)
                started = time.time()
                session.now(name, a)
                try:
                    content, is_error = session.call(name, a)
                except KeyError as e:
                    content, is_error = [{"type": "text", "text": f"인자가 빠짐: {e}"}], True
                finally:
                    session.now()
                summary = next((c["text"] for c in content if c["type"] == "text"), "(사진)")
                session.log(name, a, not is_error, time.time() - started, summary, why)
                result = {"content": content, "isError": is_error}
            else:
                send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": f"없는 메서드: {method}"}})
                continue
            send({"jsonrpc": "2.0", "id": mid, "result": result})
        except Exception as e:   # 도구 하나의 오류로 서버가 끝나지 않게
            send({"jsonrpc": "2.0", "id": mid, "error": {"code": -32603, "message": f"{type(e).__name__}: {e}"}})


def mcp_install(ws, args):
    """AI 도구에 qakit MCP 서버를 등록한다. Claude Code: 작업공간 .mcp.json (이 폴더에서 연 세션). Codex: codex mcp add."""
    command = str(KIT_DIR / "bin" / "qakit")   # 지금 실행 중인 qakit (설치본이면 ~/qa-kit/bin/qakit)
    margs = ["-w", str(ws.root), *qakit_child_args(ws), "mcp"]
    if not (args.claude or args.codex):
        fail("어디에 등록할지 고르세요", "qakit mcp install --claude  또는  --codex")
    if args.claude:
        p = ws.root / ".mcp.json"
        try:
            cfg = json.loads(p.read_text(encoding="utf-8")) if p.exists() else {}
        except ValueError:
            fail(f"{p} 형식이 잘못됐습니다", "고치거나 지운 뒤 다시")
        cfg.setdefault("mcpServers", {})["qakit"] = {"command": command, "args": margs}
        p.write_text(json.dumps(cfg, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        ok(f"Claude Code: {p}")
        info("이 폴더에서 claude를 열면 qakit 도구를 쓸지 묻습니다 (처음 한 번). 확인: /mcp")
        info(".mcp.json에는 이 Mac의 경로가 들어 있으니 git에 올리지 않는 편이 좋습니다")
    if args.codex:
        if shutil.which("codex"):
            r = run(["codex", "mcp", "add", "qakit", "--", command, *margs], check=False)
            if r.returncode == 0:
                ok("Codex: codex mcp add qakit")
                return
            warn("codex mcp add 실패 — 아래를 ~/.codex/config.toml에 직접 넣으세요")
        else:
            warn("codex가 없습니다 — 설치 뒤 아래를 ~/.codex/config.toml에 넣으세요")
        print(f'\n[mcp_servers.qakit]\ncommand = {json.dumps(command)}\nargs = {json.dumps(margs, ensure_ascii=False)}\n')


