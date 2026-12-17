# -*- coding: utf-8 -*-
"""tests/cases/mcp.json 만들기 (5단계: 저장 · do · MCP · AI · 업데이트)."""
import json
import sys

OUT = sys.argv[1]

UDID = "AAAAAAAA-0000-0000-0000-000000000001"
SIMS = {"com.apple.CoreSimulator.SimRuntime.iOS-26-0": [
    {"udid": UDID, "name": "iPhone 17", "state": "Booted", "isAvailable": True,
     "deviceTypeIdentifier": "com.apple.CoreSimulator.SimDeviceType.iPhone-17"}]}


def fake(**more):
    d = {"simctl": SIMS, "apps": {UDID: ["com.example.demo"]}}
    d.update(more)
    return d


def ws_case(name, args, **kw):
    c = {"name": name, "kind": "cli", "args": args, "ws": "ios-run", "cwd": "QA"}
    c.update(kw)
    return c


def rpc(i, method, params=None):
    m = {"jsonrpc": "2.0", "method": method}
    if i is not None:
        m["id"] = i
    if params is not None:
        m["params"] = params
    return json.dumps(m, ensure_ascii=False)


def call(i, name, arguments=None):
    return rpc(i, "tools/call", {"name": name, "arguments": arguments or {}})


INIT = rpc(1, "initialize", {"protocolVersion": "2025-03-26", "clientInfo": {"name": "golden"}})

DUMP_LOGIN = """# qakit dump-ui
# app: com.example.demo
Application "Demo" @0,0 402x874
  Window @0,0 402x874
    Other #LoginViewController.view @0,0 402x874
      TextField #LoginViewController.emailField "이메일" @16,200 370x44
      SecureTextField #LoginViewController.passwordField "비밀번호" @16,260 370x44
      Button #LoginViewController.loginButton "로그인" @16,320 370x44
      Button "닫기" @350,40 40x40
      Button "닫기" @350,800 40x40
"""
DUMP_LOGIN_TYPED = DUMP_LOGIN.replace('"이메일" @16', '"이메일" value="user@example.com" @16')
DUMP_HOME = """# qakit dump-ui
# app: com.example.demo
Application "Demo" @0,0 402x874
  Other #HomeViewController.view @0,0 402x874
    StaticText #HomeViewController.titleLabel "홈" @16,100 200x30
    Button #HomeViewController.settingsButton "설정" @300,100 80x44
    Button "로그아웃 hunter2secret" @16,800 370x44
"""

STEPS_LOG = "\n".join(json.dumps(r, ensure_ascii=False) for r in [
    {"step": "tap: 옛 단계", "at": "2026-12-01T10:00:00"},
    {"event": "launch", "at": "2026-12-01T10:00:01"},
    {"step": "tap: LoginViewController.loginButton", "at": "2026-12-01T10:00:02"},
    {"step": "wait: HomeViewController.titleLabel", "at": "2026-12-01T10:00:03"},
    {"step": "{ tap: HomeViewController.settingsButton, timeout: 3 }", "at": "2026-12-01T10:00:04"},
    {"step": "wait: { for: { label: \"설정\" }, timeout: 8 }", "at": "2026-12-01T10:00:05"},
    {"step": "type: { into: LoginViewController.emailField, text: \"a, b\" }", "at": "2026-12-01T10:00:06"},
    {"step": "swipe:\n  on: HomeViewController.shipTable\n  dir: up", "at": "2026-12-01T10:00:07"},
]) + "\n깨진 줄\n"
STEPS_NO_LAUNCH = "\n".join(json.dumps(r, ensure_ascii=False) for r in [
    {"step": "tap: LoginViewController.loginButton", "at": "2026-12-01T10:00:02"},
    {"step": "hide-keyboard: true", "at": "2026-12-01T10:00:03"},
]) + "\n"

HISTORY = "\n".join(json.dumps(r, ensure_ascii=False) for r in [
    {"at": "2026-12-01T09:00:00", "test": "login", "result": "Passed", "seconds": 3.2, "kind": "run",
     "app": {"branch": "main", "commit": "abc1234"}},
    {"at": "2026-12-01T09:10:00", "test": "login", "result": "Failed", "seconds": 5.0, "kind": "run",
     "app": {"branch": "main", "commit": "abc1234"}},
    {"at": "2026-12-01T09:20:00", "test": "home-01", "result": "Failed", "failure": "env", "seconds": 1.0, "kind": "run"},
    {"at": "2026-12-01T09:30:00", "test": "LoginTests/test_login", "result": "Skipped", "seconds": 0, "kind": "test"},
    {"at": "2026-12-01T09:40:00", "test": "home-01", "result": "Passed", "seconds": 2.5, "kind": "run",
     "app": {"branch": "dev"}},
]) + "\n"

ARCHIVE = {
    "home/.qakit/archive/demo/latest/qakit.yml": "name: demo\napp:\n  project: ../Demo.xcodeproj\n  scheme: Demo\n"
                                                 "  bundleId: com.example.demo\nsimulator: iPhone 17\nsync: off\n"
                                                 "autoid: off\nswiftui: off\nsecrets: ./secrets.txt\n"
                                                 "worktree:\n  update: off\n",
    "home/.qakit/archive/demo/latest/secrets.example.txt": "PASSWORD=\n",
    "home/.qakit/archive/demo/latest/scenarios/a.qa.yml": "name: A\nsteps:\n  - launch: fresh\n",
    "home/.qakit/archive/demo/latest/qa.lock.json": json.dumps({
        "name": "demo", "savedAt": "2026-12-01T10:00:00", "message": "", "kit": "0",
        "app": {"branch": "main", "commit": "abc1234"},
        "files": {"qakit.yml": "000000000000", "scenarios/a.qa.yml": "111111111111", "NOTES.md": "222222222222"}}),
    "home/.qakit/archive/other/latest/qakit.yml": "name: other\n",
}

RELEASE_YML = {"work/ios-run/QA/qakit.yml": open(str(__import__("pathlib").Path(__file__).resolve().parents[3] / "tests/cases/workspaces/ios-run/QA/qakit.yml"),
                                                  encoding="utf-8").read().replace(
    "  bundleId: com.example.demo\n", "  bundleId: com.example.demo\n  release:\n    bundleId: com.example.demo.rel\n")}

cases = []

# ── MCP: JSON-RPC · 버전 협상 · 도구 목록 · 장치 없이 되는 도구 ──
cases.append(ws_case("mcp-protocol", ["mcp"], fake=fake(), env={"QAKIT_AI_DIR": "{TMP}/ai"},
                     files={"work/ios-run/QA/.qakit/do-steps.jsonl": STEPS_LOG,
                            "work/ios-run/QA/history.jsonl": HISTORY},
                     stdin="\n".join([
                         INIT,
                         rpc(None, "notifications/initialized"),
                         "not json",
                         "",
                         rpc(2, "ping"),
                         rpc(3, "tools/list"),
                         rpc(4, "initialize", {"protocolVersion": "1999-01-01"}),
                         rpc(5, "foo/bar"),
                         call(6, "get_testing_guide", {"why": "처음 읽기"}),
                         call(7, "no_such_tool"),
                         call(8, "read_scenario"),
                         call(9, "read_scenario", {"name": "login.qa.yml"}),
                         call(10, "read_scenario", {"name": "open-app", "kind": "step"}),
                         call(11, "read_scenario", {"name": "../evil"}),
                         call(12, "recorded_steps"),
                         call(13, "list_common_steps"),
                         call(14, "list_scenarios"),
                         call(15, "find_ids", {"query": "Login"}),
                         call(16, "tap_point", {"x": 1, "y": 2}),
                         call(17, "report_issue", {"title": "t", "severity": "높음", "steps": ["tap: A"],
                                                   "expected": "e", "actual": "a", "reproduced": False}),
                         call(18, "save_scenario", {"name": "Bad Name", "title": "x"}),
                         call(19, "logs", {"since": "1m"}),
                         call(20, "screenshot"),
                         call(21, "report_issue", {"title": "버튼이 안 눌림 hunter2secret", "severity": "중간",
                                                   "steps": ["launch", "tap: LoginViewController.loginButton"],
                                                   "expected": "홈", "actual": "그대로", "reproduced": True}),
                     ]) + "\n",
                     read=["ai/log.jsonl", "ai/meta.json", "ai/now.json", "ai/issues.md", "ai/issues.jsonl"]))

cases.append(ws_case("mcp-tools-direct", ["mcp", "serve"], fake=fake(),
                     env={"QAKIT_AI_DIR": "{TMP}/ai", "QAKIT_TOUCH": "direct"},
                     stdin="\n".join([INIT, rpc(2, "tools/list"), call(3, "tap_point", {"x": 1})]) + "\n"))

cases.append(ws_case("mcp-release", ["--build", "release", "mcp"], fake=fake(), files=RELEASE_YML,
                     env={"QAKIT_AI_DIR": "{TMP}/ai"},
                     stdin=rpc(1, "initialize", {"clientInfo": {"name": "c"}}) + "\n"))

cases.append(ws_case("mcp-device", ["mcp"], kit=True,
                     fake=fake(serve={
                         "/dump": [{"ok": True, "dump": DUMP_LOGIN}, {"ok": True, "dump": DUMP_LOGIN},
                                   {"ok": True, "dump": DUMP_LOGIN}, {"ok": True, "dump": DUMP_HOME},
                                   {"ok": True, "dump": DUMP_LOGIN_TYPED}, {"ok": True, "dump": DUMP_LOGIN_TYPED},
                                   {"ok": True, "dump": DUMP_HOME}],
                         "/step": [{"ok": True, "durationMs": 300}, {"ok": True, "durationMs": 400},
                                   {"ok": True, "durationMs": 500},
                                   {"ok": False, "message": "기대 조건 실패: { visible: HomeViewController.titleLable }",
                                    "durationMs": 1200, "dump": DUMP_HOME},
                                   {"ok": True, "durationMs": 300},
                                   {"ok": False, "message": "나타나지 않음: 없는것 (1초)", "durationMs": 1000,
                                    "dump": DUMP_HOME}],
                         "/launch": [{"ok": True, "durationMs": 2000}],
                     }),
                     env={"QAKIT_AI_DIR": "{TMP}/ai"},
                     files={"work/ios-run/QA/.qakit/do-steps.jsonl": STEPS_LOG},
                     stdin="\n".join([
                         INIT,
                         call(2, "screen"),
                         call(3, "tap", {"target": {"type": "button", "label": "닫기"}, "why": "닫기"}),
                         call(4, "tap", {"target": "LoginViewController.loginButton",
                                         "expect": {"visible": "HomeViewController.titleLabel"}}),
                         call(5, "type_text", {"into": "LoginViewController.emailField", "text": "user@example.com"}),
                         call(6, "wait_for", {"target": "HomeViewController.titleLabel"}),
                         call(7, "expect", {"condition": {"visible": "HomeViewController.titleLable"}}),
                         call(8, "step", {"steps": ["tap: HomeViewController.settingsButton",
                                                    "wait: { for: 없는것, timeout: 1 }", "tap: X"]}),
                         call(9, "recorded_steps"),
                         call(10, "launch"),
                         call(11, "screen", {"query": "button"}),
                         call(12, "screen", {"under": "LoginViewController.view", "max": 2}),
                         call(13, "screen", {"all": True}),
                     ]) + "\n",
                     read=["ai/log.jsonl", "work/ios-run/QA/.qakit/do-steps.jsonl"]))

# ── do: 기록 보기 · 저장 · 되살리기 · 상주 실행기 ──
cases += [
    ws_case("do-steps-empty", ["do", "steps"]),
    ws_case("do-steps", ["do", "steps"], files={"work/ios-run/QA/.qakit/do-steps.jsonl": STEPS_LOG}),
    ws_case("do-save", ["do", "save", "login-02", "--title", "로그인: 다시", "--tag", "smoke", "--tag", "새 태그",
                        "--start", "open-app"],
            files={"work/ios-run/QA/.qakit/do-steps.jsonl": STEPS_LOG},
            read=["work/ios-run/QA/scenarios/login-02.qa.yml", "work/ios-run/QA/README.md"]),
    ws_case("do-save-draft", ["do", "save", "draft-01"],
            files={"work/ios-run/QA/.qakit/do-steps.jsonl": STEPS_NO_LAUNCH},
            read=["work/ios-run/QA/scenarios/draft-01.qa.yml"]),
    ws_case("do-save-bad-id", ["do", "save", "bad-01"],
            files={"work/ios-run/QA/.qakit/do-steps.jsonl": json.dumps({"event": "launch"}) + "\n"
                   + json.dumps({"step": "tap: LoginViewController.loginBtn"}) + "\n"},
            read=["work/ios-run/QA/scenarios/bad-01.qa.yml"]),
    ws_case("do-save-bad-name", ["do", "save", "bad name!"]),
    ws_case("do-save-no-name", ["do", "save"]),
    ws_case("do-save-exists", ["do", "save", "login"], files={"work/ios-run/QA/.qakit/do-steps.jsonl": STEPS_LOG}),
    ws_case("do-save-force", ["do", "save", "login", "--force"],
            files={"work/ios-run/QA/.qakit/do-steps.jsonl": STEPS_NO_LAUNCH},
            read=["work/ios-run/QA/scenarios/login.qa.yml"]),
    ws_case("do-save-empty", ["do", "save", "x-01"]),
    ws_case("do-save-no-start", ["do", "save", "x-01", "--start", "nope"],
            files={"work/ios-run/QA/.qakit/do-steps.jsonl": STEPS_LOG}),
    ws_case("do-restore-none", ["do", "restore"]),
    ws_case("do-restore-list", ["do", "restore"],
            files={"work/ios-run/QA/.qakit/do-steps-prev/2026-12-01_10-00-00.jsonl": STEPS_LOG,
                   "work/ios-run/QA/.qakit/do-steps-prev/2026-12-02_10-00-00.jsonl": STEPS_NO_LAUNCH,
                   "work/ios-run/QA/.qakit/do-steps-prev/2026-12-03_10-00-00.jsonl": "{}\n"}),
    ws_case("do-restore-name", ["do", "restore", "2026-12-01_10-00-00"],
            files={"work/ios-run/QA/.qakit/do-steps-prev/2026-12-01_10-00-00.jsonl": STEPS_LOG,
                   "work/ios-run/QA/.qakit/do-steps.jsonl": STEPS_NO_LAUNCH},
            read=["work/ios-run/QA/.qakit/do-steps.jsonl"], list_dir=["work/ios-run/QA/.qakit/do-steps-prev"]),
    ws_case("do-restore-missing", ["do", "restore", "../x"]),
    ws_case("do-empty", ["do", " "], fake=fake()),
    ws_case("do-bad-step", ["do", "tap"], fake=fake()),
    ws_case("do-bad-yaml", ["do", "tap: [a"], fake=fake()),
    ws_case("do-use-missing", ["do", "use: nope"], fake=fake()),
    ws_case("do-tap", ["do", "tap:", "LoginViewController.loginButton"],
            fake=fake(serve={"/step": [{"ok": True, "durationMs": 300}]}),
            read=["work/ios-run/QA/.qakit/do-steps.jsonl"]),
    ws_case("do-use", ["do", "--no-record", "use: open-app"],
            fake=fake(serve={"/step": [{"ok": True, "durationMs": 300}]}),
            read=["work/ios-run/QA/.qakit/do-steps.jsonl"]),
    ws_case("do-fail", ["do", "wait: HomeViewController.titleLable"],
            fake=fake(serve={"/step": [{"ok": False, "message": "나타나지 않음: HomeViewController.titleLable (5초)",
                                        "durationMs": 5000, "dump": DUMP_HOME,
                                        "files": {"dumps/fail": "x hunter2secret"}}]}),
            read=["work/ios-run/QA/results/do-fail-dump.txt", "work/ios-run/QA/.qakit/do-steps.jsonl"]),
    ws_case("do-dump", ["do", "dump", "--settle", "1"],
            fake=fake(serve={"/dump": [{"ok": True, "dump": DUMP_HOME}]}),
            read=["work/ios-run/QA/results/ui-dump.txt"]),
    ws_case("do-launch", ["do", "launch"], fake=fake(serve={"/launch": [{"ok": True, "durationMs": 1500}]}),
            files={"work/ios-run/QA/.qakit/do-steps.jsonl": STEPS_LOG},
            read=["work/ios-run/QA/.qakit/do-steps.jsonl"], list_dir=["work/ios-run/QA/.qakit/do-steps-prev"]),
    ws_case("do-ping", ["do", "ping"], fake=fake(serve={"/ping": [{"ok": True, "durationMs": 20, "appState": 4}]})),
]

# ── serve 명령 ──
cases += [
    ws_case("serve-status-none", ["serve", "--status"], fake=fake()),
    ws_case("serve-stop-none", ["serve", "--stop"], fake=fake()),
    ws_case("serve-start", ["serve", "--idle", "60", "--no-launch"], fake=fake(serve={"/ping": [{"ok": True}]}),
            more=[["serve"], ["serve", "--status"], ["serve", "--stop"], ["serve", "--status"]]),
]

# ── save · restore · history ──
cases += [
    ws_case("save", ["save", "-m", "첫 저장"],
            files={"work/ios-run/QA/history.jsonl": HISTORY, "work/ios-run/QA/NOTES.md": "메모\n",
                   "work/ios-run/QA/scenarios/.DS_Store": "x"},
            read=["work/ios-run/QA/qa.lock.json", "home/.qakit/archive/demo/latest/qa.lock.json",
                  "work/ios-run/QA/README.md"],
            list_dir=["home/.qakit/archive/demo"]),
    ws_case("save-prune", ["save"],
            files={f"home/.qakit/archive/demo/2026-11-{d:02d}T000000/x": "x" for d in range(1, 23)},
            list_dir=["home/.qakit/archive/demo"]),
    ws_case("history", ["history"], files={"work/ios-run/QA/history.jsonl": HISTORY}),
    ws_case("history-n", ["history", "-n", "2"], files={"work/ios-run/QA/history.jsonl": HISTORY}),
    ws_case("history-test", ["history", "--test", "login"], files={"work/ios-run/QA/history.jsonl": HISTORY}),
    ws_case("history-missing", ["history"]),
    {"name": "restore-from-none", "kind": "cli", "args": ["restore", "--from", "demo"]},
    {"name": "restore-from-missing", "kind": "cli", "args": ["restore", "--from", "nope"], "files": ARCHIVE},
    {"name": "restore-from-exists", "kind": "cli", "args": ["restore", "--from", "demo", "--to", "here"],
     "files": dict(ARCHIVE, **{"work/here/qakit.yml": "name: x\n"})},
    {"name": "restore-from", "kind": "cli", "args": ["restore", "--from", "demo", "--to", "ws/QA"],
     "files": dict(ARCHIVE, **{"work/ws/Demo.xcodeproj/project.pbxproj": "// fake\n",
                               "work/ws/App/A.swift": "final class A: UIView {\n    let b = UIButton()\n}\n"}),
     "fake": fake(xcodebuild={"app": {"name": "Demo", "bundle": "com.example.demo"}}),
     "list_dir": ["work/ws/QA"]},
    ws_case("restore-lock", ["restore"],
            files={"work/ios-run/QA/qa.lock.json": json.dumps({
                "name": "demo", "savedAt": "2026-12-01T10:00:00", "files": {
                    "qakit.yml": "000000000000", "scenarios/gone.qa.yml": "111111111111"},
                "app": {"branch": "main", "commit": "abc1234"}})},
            remove=["work/ios-run/QA/secrets.txt"],
            fake=fake(xcodebuild={"app": {"name": "Demo", "bundle": "com.example.demo"}})),
    ws_case("restore-nolock", ["restore"],
            fake=fake(xcodebuild={"app": {"name": "Demo", "bundle": "com.example.demo"}})),
]

# ── install-skill ──
cases += [
    {"name": "install-skill", "kind": "cli", "args": ["install-skill"],
     "links": {"home/.claude/skills/ios-qa-kit": "/old/kit/skills/ios-qa-kit",
               "home/.agents/skills/ios-qa-kit": "/other/tool/ios-qa-kit"},
     "files": {"home/.agents/skills/qa-kit": "내 파일"},
     "list_links": ["home/.claude/skills", "home/.agents/skills", "home/.local/bin"]},
    {"name": "install-skill-again", "kind": "cli", "args": ["install-skill"],
     "links": {"home/.claude/skills/qa-kit": "{KIT}/skills/qa-kit",
               "home/.agents/skills/qa-kit": "/somewhere/else",
               "home/.local/bin/qakit": "{KIT}/bin/qakit"},
     "path_first": ["{TMP}/home/.local/bin"],
     "list_links": ["home/.claude/skills", "home/.agents/skills", "home/.local/bin"]},
    {"name": "install-skill-uninstall", "kind": "cli", "args": ["install-skill", "--uninstall"],
     "links": {"home/.claude/skills/qa-kit": "{KIT}/skills/qa-kit",
               "home/.claude/skills/ios-qa-kit": "/old/kit/skills/ios-qa-kit",
               "home/.local/bin/qakit": "{KIT}/bin/qakit"},
     "list_links": ["home/.claude/skills", "home/.agents/skills", "home/.local/bin"]},
]

# ── mcp install ──
cases += [
    ws_case("mcp-install-none", ["mcp", "install"]),
    ws_case("mcp-install-claude", ["mcp", "install", "--claude"], read=["work/ios-run/QA/.mcp.json"]),
    ws_case("mcp-install-claude-merge", ["--build", "release", "mcp", "install", "--claude"],
            files=dict(RELEASE_YML, **{"work/ios-run/QA/.mcp.json": json.dumps({"mcpServers": {"other": {"command": "x"}},
                                                                                 "keep": 1})}),
            read=["work/ios-run/QA/.mcp.json"]),
    ws_case("mcp-install-bad-json", ["mcp", "install", "--claude"], files={"work/ios-run/QA/.mcp.json": "{bad"}),
    ws_case("mcp-install-codex-missing", ["mcp", "install", "--codex"]),
    ws_case("mcp-install-codex", ["mcp", "install", "--codex"], fake_tools=["codex"],
            fake={"tools": {"codex": [{"args": "mcp add qakit", "prefix": True, "out": "added\n"}]}}),
    ws_case("mcp-install-codex-fail", ["mcp", "install", "--codex", "--claude"], fake_tools=["codex"],
            fake={"tools": {"codex": [{"args": "mcp add", "prefix": True, "err": "nope\n", "code": 1}]}}),
]

# ── update ──
cases += [
    {"name": "update-not-git", "kind": "cli", "args": ["update"]},
    {"name": "update-app", "kind": "cli", "args": ["update"], "kit": "QA Kit.app/Contents/kit"},
    {"name": "update-check", "kind": "cli", "args": ["update", "--check"], "kit": True, "kit_git": "behind"},
    {"name": "update-latest", "kind": "cli", "args": ["update"], "kit": True, "kit_git": "latest"},
    {"name": "update-ahead", "kind": "cli", "args": ["update"], "kit": True, "kit_git": "ahead"},
    {"name": "update-diverged", "kind": "cli", "args": ["update"], "kit": True, "kit_git": "diverged"},
    {"name": "update-dirty", "kind": "cli", "args": ["update"], "kit": True, "kit_git": "dirty"},
    {"name": "update-no-upstream", "kind": "cli", "args": ["update"], "kit": True, "kit_git": "no-upstream"},
    {"name": "update-branch", "kind": "cli", "args": ["update", "--check"], "kit": True, "kit_git": "branch"},
    {"name": "update-ff", "kind": "cli", "args": ["update"], "kit": True, "kit_git": "behind",
     "links": {"home/.claude/skills/ios-qa-kit": "/old/kit/skills/ios-qa-kit",
               "home/.local/bin/qakit": "/elsewhere/bin/qakit"},
     "list_links": ["home/.claude/skills", "home/.local/bin"]},
]

# ── 함수 (call) ──
EVENTS = [
    {"type": "system", "subtype": "init", "model": "claude-opus", "mcp_servers": [{"name": "qakit", "status": "connected"}],
     "tools": ["mcp__qakit__tap", "mcp__qakit__screen", "Read"]},
    {"type": "system", "subtype": "init", "model": "m", "mcp_servers": [{"name": "qakit", "status": "failed"}]},
    {"type": "system", "subtype": "init"},
    {"type": "assistant", "message": {"content": [
        {"type": "text", "text": "  화면을 봅니다  "}, {"type": "text", "text": "   "},
        {"type": "tool_use", "name": "mcp__qakit__tap", "input": {"target": "A", "why": "열기"}},
        {"type": "tool_use", "name": "mcp__qakit__screen", "input": {}},
        {"type": "tool_use", "name": "Read", "input": {"file_path": "/x/" + "y" * 200}}]}},
    {"type": "user", "message": {}},
    {"type": "result", "result": "보고서", "total_cost_usd": 0.12, "num_turns": 7, "is_error": False, "subtype": "success"},
    {"type": "result", "is_error": True, "subtype": "error_max_turns"},
]
CODEX_EVENTS = [
    {"type": "item.completed", "item": {"type": "agent_message", "text": " 끝 "}},
    {"type": "item.started", "item": {"type": "assistant_message", "message": "중간"}},
    {"type": "x", "msg": {"type": "mcp_tool_call", "tool": "tap", "arguments": {"target": "A"}}},
    {"type": "x", "item": {"type": "tool_call", "tool": "screen"}},
    {"type": "error", "message": "망가짐"},
    {"type": "x", "item": {"type": "error", "message": "아이템 오류"}},
    {"type": "turn.completed"},
]
AI_DIR = "work/ios-run/QA/results/ai/2026-12-01_10-00-00"
AI_FILES = {
    f"{AI_DIR}/meta.json": json.dumps({"client": "Claude Code", "goal": "로그인 확인", "via": "qakit ui", "mode": "qa",
                                       "started": "2026-12-01T10:00:00", "ended": "2026-12-01T10:05:30",
                                       "cost": 0.5, "turns_used": 12, "code": 0}),
    f"{AI_DIR}/log.jsonl": "\n".join(json.dumps(r, ensure_ascii=False) for r in [
        {"at": "2026-12-01T10:00:05", "tool": "tap", "ok": True, "summary": "단계: tap: 옛"},
        {"at": "2026-12-01T10:00:06", "tool": "launch", "ok": True, "summary": "✅"},
        {"at": "2026-12-01T10:00:07", "tool": "tap", "ok": True, "summary": "단계: tap: A\n✅ 0.3초"},
        {"at": "2026-12-01T10:00:08", "tool": "tap", "ok": False, "summary": "단계: tap: B"},
        {"at": "2026-12-01T10:00:09", "tool": "type_text", "ok": True, "summary": "단계: type: { into: C, text: x }"},
        {"at": "2026-12-01T10:00:10", "tool": "screen", "ok": True, "summary": "화면"},
        {"at": "2026-12-01T10:00:11", "tool": "save_scenario", "ok": True, "args": {"name": "login-09"}, "summary": "저장"},
        {"at": "2026-12-01T10:00:12", "tool": "save_scenario", "ok": True, "summary": "저장"},
    ]) + "\n깨진 줄\n",
    f"{AI_DIR}/issues.jsonl": json.dumps({"title": "버튼 hunter2secret", "severity": "높음"}, ensure_ascii=False) + "\n",
    f"{AI_DIR}/report.md": "# 보고서\n통과 hunter2secret\n",
    f"{AI_DIR}/agent.jsonl": "\n".join(json.dumps(e, ensure_ascii=False) for e in EVENTS[:4]) + "\n깨짐\n",
    "work/ios-run/QA/results/ai/2026-12-02_09-00-00/log.jsonl": json.dumps({"at": "2026-12-02T09:00:00", "tool": "screen",
                                                                            "ok": True, "summary": "x"}) + "\n",
    "work/ios-run/QA/results/ai/2026-12-02_09-00-00/meta.json": json.dumps({"client": "codex-cli", "started": "bad"}),
    "work/ios-run/QA/results/ai/2026-12-02_09-00-00/agent.jsonl": json.dumps(CODEX_EVENTS[0]) + "\n",
    "work/ios-run/QA/results/ai/file.txt": "x",
}
cases += [
    ws_case("fn-ai-command", ["ai_command"], kind="call"),
    ws_case("fn-ai-command-tools", ["ai_command"], kind="call", fake_tools=["claude", "codex"], files=RELEASE_YML,
            env={"QAKIT_DUMP_BUILD": "release", "QAKIT_DUMP_SLIM": "0"}),
    ws_case("fn-ai-events", ["ai_events", json.dumps(EVENTS, ensure_ascii=False),
                             json.dumps(CODEX_EVENTS, ensure_ascii=False)], kind="call"),
    ws_case("fn-ai-prompts", ["ai_prompts"], kind="call"),
    ws_case("fn-ai-context", ["ai_workspace_context"], kind="call",
            files={"work/ios-run/QA/history.jsonl": HISTORY,
                   "work/ios-run/QA/steps/home.qa.yml": "# 홈 탭까지 간다\nsteps:\n  - use: open-app\n",
                   "work/ios-run/QA/steps/broken.qa.yml": "steps: [\n"}),
    {"name": "fn-ai-context-android", "kind": "call", "args": ["ai_workspace_context"], "ws": "android-run",
     "remove": ["work/android-run/secrets.txt"]},
    ws_case("fn-ai-sessions", ["ai_sessions", "2026-12-01_10-00-00"], kind="call", files=AI_FILES),
    ws_case("fn-ai-sessions-none", ["ai_sessions"], kind="call"),
    ws_case("fn-ai-engines-none", ["ai_engines"], kind="call"),
    ws_case("fn-ai-engines", ["ai_engines"], kind="call", fake_tools=["claude", "codex"],
            fake={"tools": {
                "claude": [{"args": "--version", "out": "2.1.0 (Claude Code)\n"},
                           {"args": "auth status", "out": json.dumps({"loggedIn": True, "authMethod": "claude.ai"})}],
                "codex": [{"args": "--version", "out": "codex-cli 0.9.0\n"},
                          {"args": "login status", "err": "Not logged in\n", "code": 1}]}}),
    ws_case("fn-ai-engines-logged-out", ["ai_engines"], kind="call", fake_tools=["claude", "codex"],
            fake={"tools": {
                "claude": [{"args": "--version", "out": "2.1.0 (Claude Code)\n"},
                           {"args": "auth status", "out": "not json"}],
                "codex": [{"args": "--version", "out": "codex-cli 0.9.0\n"},
                          {"args": "login status", "out": "Logged in using ChatGPT\n"}]}}),
    ws_case("fn-mcp-yaml", ["mcp_yaml"], kind="call"),
    ws_case("fn-flow-text", ["flow_text"], kind="call"),
    ws_case("fn-gesture", ["gesture_step"], kind="call"),
    ws_case("fn-find-element", ["find_element", DUMP_LOGIN], kind="call"),
    ws_case("fn-screen-diff", ["screen_diff", DUMP_LOGIN, DUMP_LOGIN_TYPED, DUMP_HOME], kind="call"),
    ws_case("fn-failure-code", ["failure_code"], kind="call"),
    ws_case("fn-child-args", ["qakit_child_args"], kind="call"),
    ws_case("fn-child-args-slim", ["qakit_child_args"], kind="call", slim=True, fake=fake(),
            env={"QAKIT_DUMP_SLIM": "1"}),
    ws_case("fn-scenario-text", ["build_scenario_text"], kind="call",
            files={"work/ios-run/QA/.qakit/do-steps.jsonl": STEPS_LOG}),
]

json.dump({"cases": cases}, open(OUT, "w", encoding="utf-8"), ensure_ascii=False, indent=1)
open(OUT, "a", encoding="utf-8").write("\n")
print(len(cases))
