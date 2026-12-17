"""골든 기록용: 파이썬 qakit이 인자와 qakit.yml을 어떻게 읽는지 JSON으로 낸다 (Rust 이식 비교, 10단계에서 지움).

  py_dump.py parse <qakit 인자...>       argparse 결과(Namespace)를 JSON으로. 명령은 실행하지 않는다
  py_dump.py workspace [<작업공간>]      _find_workspace 결과(Workspace 필드)를 JSON으로. 빌드 종류는 QAKIT_DUMP_BUILD
  py_dump.py call <함수> <인자...>       qakit 함수 하나를 불러 결과를 JSON으로 (3단계: 기기 · 슬림 · 도구 모듈 · 안드로이드,
                                         4단계: 결과 요약 · 실행 · 벤치의 계산 함수, 5단계: MCP · AI · do 함수).
                                         --slim/--no-slim/--device/--secrets는 QAKIT_DUMP_SLIM(1|0)·QAKIT_DUMP_DEVICE·
                                         QAKIT_DUMP_SECRETS

오류는 qakit과 똑같이 stderr와 종료 코드로 나온다.
"""
import argparse
import json
import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from helpers import load_qakit  # noqa: E402


def to_json(value):
    if isinstance(value, Path):
        return str(value)
    if isinstance(value, tuple):
        return [to_json(v) for v in value]
    if isinstance(value, list):
        return [to_json(v) for v in value]
    if isinstance(value, dict):
        return {k: to_json(v) for k, v in value.items()}
    return value


def dump_parse(argv):
    q = load_qakit()
    original = argparse.ArgumentParser.parse_args

    def parse_and_dump(self, args=None, namespace=None):
        ns = original(self, args, namespace)
        out = {k: (v.__name__ if callable(v) else to_json(v)) for k, v in vars(ns).items()}
        print(json.dumps(out, ensure_ascii=False, sort_keys=True))
        sys.exit(0)

    argparse.ArgumentParser.parse_args = parse_and_dump
    sys.argv = ["qakit", *argv]
    q.main()


WORKSPACE_FIELDS = [
    "root", "config_path", "name", "project", "scheme", "configuration", "build_args", "bundle_id", "simulator",
    "platform", "module", "variant", "package", "emulator", "orientation", "keyboard", "language", "locale",
    "permissions", "secrets_path", "autoid", "precheck", "swiftui", "sync_mode", "worktree_base", "worktree_update",
    "id_sources", "id_allow", "app_override", "device", "slim", "slim_explicit", "stock_simulator", "build",
    "state_name", "runner_dir", "build_dir", "results_dir", "cfg",
]


def dump_workspace(explicit):
    q = load_qakit()
    q.BUILD_MODE = os.environ.get("QAKIT_DUMP_BUILD") or None
    ws = q._find_workspace(explicit)
    out = {k: to_json(getattr(ws, k)) for k in WORKSPACE_FIELDS}
    out["secrets"] = ws.secrets()
    print(json.dumps(out, ensure_ascii=False, sort_keys=True))


def set_globals(q):
    q.BUILD_MODE = os.environ.get("QAKIT_DUMP_BUILD") or None
    slim = os.environ.get("QAKIT_DUMP_SLIM")
    q.SLIM_ARG = None if not slim else slim == "1"
    q.DEVICE_ARG = os.environ.get("QAKIT_DUMP_DEVICE") or None
    q.SECRETS_OVERRIDE = os.environ.get("QAKIT_DUMP_SECRETS") or None


def out(value):
    print(json.dumps(to_json(value), ensure_ascii=False, indent=1))


def call(name, args):
    q = load_qakit()
    set_globals(q)
    st, gi, rd = q.scenario_tools, q.gen_ids, q.qa_readme
    if name == "select":
        ws = q.find_workspace(args[0] if args else None)
        out({k: getattr(ws, k) for k in ("simulator", "slim", "slim_explicit", "stock_simulator", "state_name", "device",
                                         "secrets_path")})
    elif name == "boot":
        ws = q.find_workspace(args[0] if args else None)
        udid = q.ensure_booted(ws)
        files = sorted(p.name for p in ws.state_dir.iterdir()) if ws.state_dir.exists() else []
        out({"udid": udid, "simulator": ws.simulator, "slim": ws.slim, "state_name": ws.state_name, "state_files": files})
    elif name == "lock":
        ws = q.find_workspace(None)
        with q.sim_lock(ws, "golden") as udid:
            holder = (Path.home() / ".qakit" / "locks" / f"{udid}.lock").read_text()
            busy = q.device_busy(udid)
        out({"udid": udid, "holder": holder.split(" · ")[1:3], "busy": busy.split(" · ")[1:3] if busy else None,
             "after": q.device_busy(udid)})
    elif name == "devices":
        out(q.list_devices())
    elif name == "device_file_path":
        out([q.device_file_path(a) for a in args])
    elif name == "app_installed":
        out(q.app_installed(args[0], args[1]))
    elif name == "yaml_all":
        result = {}
        for f in sorted(Path(args[0]).iterdir()):
            try:
                result[f.name] = st.parse_yaml(f.read_text(encoding="utf-8"))
            except st.YamlError as e:
                result[f.name] = {"error": str(e)}
        print(st.to_json(result))
    elif name == "scenario_load":
        try:
            print(st.to_json(st.load_scenario(args[0], Path(args[1]))))
        except st.YamlError as e:
            print(json.dumps({"error": str(e)}, ensure_ascii=False))
    elif name == "scenario_find":
        out(st.find_scenario(Path(args[0]), args[1]))
    elif name == "scenario_check":
        sc = st.load_scenario(args[0], Path(args[1]))
        known = set(filter(None, args[2].split(",")))
        extra = tuple(filter(None, args[3].split(","))) if len(args) > 3 else ()
        collected = st.collect_ids(sc.get("steps", []) + (sc.get("interrupts") or []))
        out({"collected": sorted(collected), "unknown": st.check_ids(sc, known, extra)})
    elif name == "gen_ids":
        srcs = [a for a in args if not a.startswith("--exclude=")]
        excl = [a[len("--exclude="):] for a in args if a.startswith("--exclude=")]
        trees, model, n = gi.build(srcs, excl)
        out({"files": n, "ids": sorted(gi.all_ids(trees)), "types": gi.id_types(trees),
             "swift": gi.render_swift(trees, "golden").splitlines()})
    elif name == "gen_ids_verify":
        trees, model, _ = gi.build([args[0]])
        generated = gi.all_ids(trees)
        matched, missing, external = gi.verify(generated, model, args[1:], gi.id_types(trees))
        out({"matched": matched, "missing": missing, "external": external})
    elif name == "gen_ids_merge":
        trees, _, _ = gi.build([args[0]])
        gi.merge_ids(trees, args[1:])
        out(gi.render_swift(trees, "golden").splitlines())
    elif name == "readme_render":
        print(rd.render(Path(args[0])))
    elif name == "readme_write":
        first = rd.write(args[0], args[1], args[2])
        second = rd.write(args[0], args[1], args[2])
        out([first, second])
        print((Path(args[0]) / "README.md").read_text(encoding="utf-8"), end="")
    elif name == "h264":
        nals, rest = q.h264_nals(bytes.fromhex(args[0]))
        out({"nals": [n.hex() for n in nals], "rest": rest.hex()})
    elif name == "android_grant":
        q.android_grant_permissions(q.find_workspace(None), args[0])
    elif name == "android_keyboard":
        q.android_soft_keyboard(args[0], args[1] == "1")
    elif name == "android_touch":
        out(q.android_touch(args[0], args[1], [float(v) for v in args[3:]], float(args[2])))
    elif name == "android_launch":
        q.android_launch(args[0], args[1], args[2] == "1")
    elif name == "android_avd_tuned":
        out(q.android_avd_tuned(args[0]))
        if len(args) > 1:
            q.android_avd_enable_gpu(args[0])
            out(q.android_avd_config(args[0]).read_text())
    elif call_run(q, name, args):
        pass
    elif call_mcp(q, name, args):
        pass
    else:
        sys.exit(f"모르는 함수: {name}")


DESCRIBE_PAIRS = [
    (None, {"appPath": "/a/App/X.xcodeproj"}),
    ({"appPath": "/a/App/X.xcodeproj", "branch": "main", "commit": "a1", "appTree": "t1", "dirty": "", "scheme": "S",
      "configuration": "Debug"},
     {"appPath": "/b/Other/X.xcodeproj", "branch": "dev", "commit": "b2", "appTree": "t2", "dirty": "d", "dirtyFiles": 3,
      "scheme": "S2", "configuration": "Release"}),
    ({"branch": "main", "commit": "a1", "appTree": "t1"}, {"branch": "main", "commit": "b2", "appTree": "t2"}),
    ({"branch": "main", "commit": "a1", "appTree": "t1"}, {"branch": "main", "commit": "b2", "appTree": "t1"}),
    ({"sourceHash": "1"}, {"sourceHash": "2"}),
    ({"branch": None}, {"branch": "main"}),
]

BENCH_VARIANTS = [
    {"pid": 1, "csv": "/x/bench-cpu.csv", "samples": 90, "cpu_avg": 12.345, "cpu_max": 80.0, "cpu_p95": 40.5,
     "mem_start": 100.4, "mem_end": 150.6, "mem_max": 160.0, "samples_files": ["/x/bench-sample.txt"],
     "sample_windows": [[0, 60]],
     "sample_top": {"active": 12345, "binary": "Demo",
                    "self": [["objc_msgSend", "libobjc.A.dylib", 30.0], ["HomeViewController.reload() " + "x" * 100, "앱", 20.5]],
                    "app": [["HomeViewController.reload()", "Home.swift:40", 50.0], ["ShipStore.decode()", "", 5.25]]}},
    {"pid": 1, "csv": "/x/bench-cpu.csv", "samples": 3, "cpu_avg": 1.0, "cpu_max": 2.0, "cpu_p95": 2.0,
     "error": "측정 중 앱이 종료됨 (3초)", "samples_files": ["/x/bench-sample-01.txt", "/x/bench-sample-02.txt"],
     "sample_windows": [[0, 20], [180, 20]],
     "sample_top": {"active": 10, "binary": "Demo", "self": [["f", "앱", 100.0]], "app": []}},
    {"pid": 1, "csv": "/x/c.csv", "samples": 5, "cpu_avg": 0.0, "cpu_max": 0.0, "cpu_p95": 0.0,
     "profile_skipped": "--no-profile로 실행함"},
    {"pid": 1, "csv": "/x/c.csv", "samples": 5, "cpu_avg": 0.0, "cpu_max": 0.0, "cpu_p95": 0.0, "sample_top": None,
     "samples_files": [], "sample_windows": [[0, 5]]},
    {"error": "실행 중인 앱의 PID를 찾지 못함"},
]

JUNIT_RESULTS = [
    ("login", True, 3.21, None, 0, ""),
    ('a<b>&"c"', False, 6.0, ("나타나지 않음: X <y> hunter2secret", "[2] tap & go"), 1, "나타나지 않음: X <y> hunter2secret"),
    ("env-case", False, 1.04, None, 2, ""),
    ("no-message", False, 0.5, ("원인만", ""), 1, ""),
]

WORKTREE_YML = [
    "name: x\napp:\n  bundleId: a\n",
    "name: x\nworktree:   # QA 워크트리\n  base: develop   # 따라갈 브랜치\n\n  other: 1\nsimulator: s\n",
    "name: x\nworktree:\n  update: auto\n",
]


def call_run(q, name, args):
    """4단계 함수들. 처리했으면 True."""
    import tempfile
    if name == "simplify_line":
        out([q.simplify_line(a) for a in args])
    elif name == "compact_tree":
        out(q.compact_tree(args[0]))
    elif name == "failed_targets":
        out([q.failed_targets(a) for a in args])
    elif name == "suggest":
        out({"targets": q.suggest_targets(args[0], args[1]), "lines": q.suggestion_lines(args[0], args[1]),
             "elements": q.dump_elements(args[1])})
    elif name == "describe_change":
        out([q.describe_change(o, n) for o, n in DESCRIBE_PAIRS])
    elif name == "durations":
        parsed = []
        for a in args:
            try:
                parsed.append(q.parse_duration(a))
            except ValueError:
                parsed.append("ValueError")
        nums = [0, 59, 60, 90, 3600, 3661, 5400, 7322.6]
        out({"parse": parsed, "short": [q.short_duration(x) for x in nums], "human": [q.human_duration(x) for x in nums],
             "mmss": [q._mmss(x) for x in nums]})
    elif name == "sample_windows":
        out([q.sample_windows(int(a)) for a in args])
    elif name == "sample":
        f = Path(tempfile.mkdtemp()) / "s.txt"
        f.write_text(args[0], encoding="utf-8")
        r = q.parse_sample(f)
        out({"active": r["active"], "binary": r["binary"], "app": r["app"], "src": r["src"],
             "self": sorted([k[0], k[1], v] for k, v in r["self"].items()), "top": q.sample_top([f], limit=3)})
    elif name == "bench_summary":
        ws = q.find_workspace(None)
        base = Path(tempfile.mkdtemp()) / "bench"
        for s in BENCH_VARIANTS:
            _, lines = q.write_bench_summary(base, 5400, "로그인", ws, s)
            out(lines)
    elif name == "timing_summary":
        out(q.timing_summary(json.loads(args[0])))
    elif name == "count_steps":
        ws = q.find_workspace(None)
        sc = q.scenario_tools.load_scenario(q.scenario_tools.find_scenario(ws.root, args[0]), ws.root)
        out(q.count_steps(sc["steps"]))
    elif name == "rank_schemes":
        out(q.rank_schemes(args[1:], Path("/nonexistent") / f"{args[0]}.xcodeproj"))
    elif name == "slug":
        out([q.slug(a) for a in args])
    elif name == "arch_hint":
        out([q.arch_hint(a) for a in args])
    elif name == "junit":
        ws = q.find_workspace(None)
        q.write_junit(Path("out/j.xml"), ws, JUNIT_RESULTS, ["skipped-one"], 12.345)
    elif name == "worktree_config":
        ws = q.find_workspace(None)
        texts = []
        for yml in WORKTREE_YML:
            for base, mode in (("release/*", None), (None, "warn"), ("main", "off")):
                ws.config_path.write_text(yml, encoding="utf-8")
                q.set_worktree_config(ws, base, mode)
                texts.append(ws.config_path.read_text(encoding="utf-8"))
        out(texts)
    elif name == "runner_touch_body":
        out([q.RunnerTouch.body(a) for a in args])
    elif name == "mergeable":
        ws = q.find_workspace(None)
        raw = q.scenario_tools.parse_yaml(q.scenario_tools.find_scenario(ws.root, args[0]).read_text(encoding="utf-8"))
        steps = [{"tap": "A"}, {"wait": "B"}, {"tap": "C", "timeout": 3}, {"wait": {"for": "D", "timeout": 9}},
                 {"tap": "E", "expect": "x"}, {"wait": "F"}, {"if": {"exists": "G"}, "then": [{"tap": "H"}, {"wait": "I"}]},
                 {"repeat": {"times": 2, "steps": [{"tap": "J"}, {"wait": "K"}]}}, {"tap": "L"}]
        out({"scenario": q.mergeable_tap_waits(raw.get("steps")), "list": q.mergeable_tap_waits(steps),
             "merged": q.merge_tap_wait(steps)})
    elif name == "screens_alike":
        nums = [int(a) for a in args]
        out([q.screens_alike(b"x" * a, b"x" * b) for a, b in zip(nums[::2], nums[1::2])])
    else:
        return False
    return True


MCP_YAML_VALUES = ["abc", "LoginView.button", "true", "null", "yes", "a b", "1abc", "_x-y.z", "", "한글", 'q"uote',
                   True, False, 3, 2.5, None, ["a", 1, {"b": "c d"}], {"id": "x", "index": 0},
                   {"type": "button", "label": "닫기"}, {"all": [{"visible": "A"}, {"missing": {"label": "B"}}]}]

FLOW_TEXT_VALUES = ["abc", "", " a", "a ", "{x", "[x", '"x', "'x", "&x", "*x", "!x", "|x", ">x", "%x", "@x", "`x", "#x",
                    "-x", "a,b", "a{b", "a}b", "a[b", "a]b", "a#b", "a: b", "a:b", 'a"b', True, False, 3, 2.5, None,
                    {"a": "b", "c": [1, "x y"]}, [], {}, ["a", {"b": True}]]

GESTURES = [("long_press", {"target": "A"}), ("long_press", {"target": {"label": "B"}, "seconds": 2}),
            ("drag", {"from": "A", "to": "B"}), ("drag", {"from": "A"}), ("drag", {"from": "A", "dir": "left", "distance": 0.5}),
            ("drag", {"from": {"id": "A", "index": 1}, "to": None, "dir": None, "seconds": 1.5})]

TARGETS = ["LoginViewController.loginButton", "nope", {"id": "LoginViewController.loginButton", "index": 1},
           {"type": "button", "label": "닫기"}, {"type": "button", "label": "닫기", "index": 1},
           {"type": "button", "label": "닫기", "index": 5}, {"label": "닫기"}, {"type": "any", "contains": "이메"},
           {"type": "text", "label": "로그인"}, {"type": "textfield", "contains": "이메"}, {"foo": "bar"},
           {"type": "securetextfield", "label": "비밀번호"}]

FAILURE_TEXTS = ["❌ 같은 대상이 2개 — 골라", "❌ A가 B를 덮고 있음", "❌ 누르기 전에 이미 기대 효과가 맞음",
                 "단계: tap: A\n❌ 탭 뒤 기대 효과가 나타나지 않음", "❌ 화면 밖에 있음", "❌ 앱이 종료됨", "❌ ANR",
                 "❌ 시뮬레이터에 X가 설치되어 있지 않습니다", "❌ 알 수 없는 단계: foo", "❌ 글자를 넣지 못함",
                 "❌ 나타나지 않음: X (5초)", "❌ 기대 조건 실패: { visible: X }", "❌ 180초 안에 끝나지 않음",
                 "timeout: 2\n그냥 실패", "", "→ 화면 구조에 없음", "알 수 없는 오류"]


def call_mcp(q, name, args):
    """5단계 함수들 (MCP · AI · do). 처리했으면 True."""
    import tempfile
    if name == "ai_command":
        ws = q.find_workspace(None)
        d = Path(tempfile.mkdtemp())
        rows = []
        for engine, kw in (("claude", {}), ("claude", {"read_source": True, "direct": True}),
                           ("claude", {"chat": {"id": "S-1", "resume": False}, "model": "opus", "effort": "high"}),
                           ("claude", {"chat": {"id": "S-1", "resume": True}, "model": "gpt", "effort": "huge"}),
                           ("codex", {"direct": True})):
            cmd = q.ai_command(engine, ws, d, "목표 프롬프트", 40, **kw)
            rows.append({"cmd": cmd, "mcp": json.loads((d / "mcp.json").read_text(encoding="utf-8"))
                         if (d / "mcp.json").exists() else None})
            (d / "mcp.json").unlink(missing_ok=True)
        out({"rows": rows, "cwd": [str(q.ai_cwd(ws, False)), str(q.ai_cwd(ws, True))]})
    elif name == "ai_events":
        res = []
        for engine, text in (("claude", args[0]), ("codex", args[1])):
            for obj in json.loads(text):
                res.append(q.ai_events(engine, obj))
        out(res)
    elif name == "ai_prompts":
        out([q.ai_prompt("로그인 확인", 10, True), q.ai_prompt("검색", 5, False, direct=True),
             q.ai_scenario_prompt("홈 설정", 15),
             q.ai_scenario_prompt("홈 설정", 15, name="home-03", tags=["smoke", "홈"], start="open-app",
                                  source="/app/src", context="- 그때 목표: x")])
    elif name == "ai_workspace_context":
        ws = q.find_workspace(None)
        out(q.ai_workspace_context(ws))
    elif name == "ai_sessions":
        ws = q.find_workspace(None)
        res = {"list": q.ai_sessions(ws)}
        if args:
            d = ws.results_dir / "ai" / args[0]
            res["full"] = q.ai_session_info(ws, d, full=True)
            res["context"] = q.ai_session_context(ws, d)
            res["short"] = q.ai_session_context(ws, d, limit=50)
        out(res)
    elif name == "ai_engines":
        out(q.ai_engines())
    elif name == "mcp_yaml":
        out([q.mcp_yaml(v) for v in MCP_YAML_VALUES] + [q.tap_condition(v) for v in MCP_YAML_VALUES[-3:]]
            + [q.tap_condition({"hidden": "A", "exists": "B", "any": [{"visible": "C"}, "x"], "all": "no"})])
    elif name == "flow_text":
        out([q.flow_text(v) for v in FLOW_TEXT_VALUES])
    elif name == "gesture_step":
        out([q.gesture_step(n, a) for n, a in GESTURES])
    elif name == "find_element":
        parsed = q.ui_parse_dump(args[0])
        res = []
        for t in TARGETS:
            for strict in (False, True):
                el, why = q.find_element(t, parsed, strict=strict)
                res.append([el and {k: el[k] for k in ("type", "id", "labelRaw", "x", "y")}, why])
        els = parsed["elements"]
        res.append([q._describe(els, i) for i in range(len(els))])
        res.append([q.covered_by(els, i, parsed["screen"]) for i in range(len(els))])
        res.append([q.McpSession.center(e, parsed["screen"]) for e in els])
        out(res)
    elif name == "screen_diff":
        rows = [q.screen_rows(q.ui_parse_dump(a)) for a in args]
        res = [[list(r) for r in rows[0]]]
        for i in range(len(rows)):
            for j in range(len(rows)):
                res.append(q.screen_diff(rows[i], rows[j]))
        res.append([q.rows_same(rows[0], rows[0]), q.rows_same(rows[0], rows[1]), q.rows_same(None, rows[0])])
        parsed = q.ui_parse_dump(args[0])
        for query, under in ((None, None), ("button", None), ("닫기", None), (None, "LoginViewController.view"),
                             ("이메", "LoginViewController.view"), (None, "nope")):
            picked, note = q.filter_rows(rows[0], parsed, query, under)
            res.append([[list(r) for r in picked] if picked is not None else None, note])
        out(res)
    elif name == "failure_code":
        out([q.failure_code(t) for t in FAILURE_TEXTS])
    elif name == "qakit_child_args":
        ws = q.find_workspace(None)
        out({"args": q.qakit_child_args(ws), "slim": ws.slim, "explicit": ws.slim_explicit, "build": ws.build})
    elif name == "build_scenario_text":
        ws = q.find_workspace(None)
        res = [q.build_scenario_text(ws, "n-01"),
               q.build_scenario_text(ws, "n-02", title="제목: 있음", description="한 줄\n\n두 줄", tags=["a b", "c"],
                                     start="open-app"),
               q.build_scenario_text(ws, "n-03", recorded=(["tap: A", "wait: B"], True))]
        try:
            q.build_scenario_text(ws, "n-04", recorded=([], False))
        except ValueError as e:
            res.append(str(e))
        out(res)
    else:
        return False
    return True


if __name__ == "__main__":
    mode, rest = sys.argv[1], sys.argv[2:]
    if mode == "parse":
        dump_parse(rest)
    elif mode == "workspace":
        dump_workspace(rest[0] if rest else None)
    elif mode == "call":
        call(rest[0], rest[1:])
    else:
        sys.exit(f"모르는 모드: {mode}")
