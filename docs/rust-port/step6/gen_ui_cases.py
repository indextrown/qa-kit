"""6단계 화면용 core API 골든 케이스(tests/cases/ui_api.json)를 만든다. 이식이 끝나면 지운다.

  python3 docs/rust-port/step6/gen_ui_cases.py tests/cases/ui_api.json

케이스마다 작업공간 사본에 파일을 깔고, 파이썬 `qakit ui`에 보낼 요청(requests)과 끝난 뒤 읽을 파일(read)을 적는다.
"""
import hashlib
import json
import sys
from pathlib import Path

UDID = "AAAAAAAA-0000-0000-0000-000000000001"
FAKE = {"simctl": {"com.apple.CoreSimulator.SimRuntime.iOS-26-0": [
    {"udid": UDID, "name": "iPhone 17", "state": "Booted", "isAvailable": True,
     "deviceTypeIdentifier": "com.apple.CoreSimulator.SimDeviceType.iPhone-17"}]}}
W = "work/ios-run/QA/"
KIT = Path(__file__).resolve().parents[3]
HOME02_HASH = hashlib.sha1((KIT / "tests/cases/workspaces/ios-run/QA/scenarios/home-02.qa.yml").read_bytes()).hexdigest()


def jl(*rows):
    return "".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows)


def get(path, **query):
    return {"method": "GET", "path": path, **({"query": query} if query else {})}


def post(_path, **body):
    return {"method": "POST", "path": _path, "body": body}


LOG = """시나리오 login 시작
비번 hunter2-secret 입력
timing: 전체 12.3초 · 앱 실행 2.0초
  1.20초  launch
  3.50초  tap: LoginViewController.loginButton  (끼어드는 화면 0.80초)
    0.40초  wait: HomeViewController.titleLabel
  0.30초  expect: 홈
끝
"""

RUN_FILES = {
    W + "secrets.txt": "PASSWORD=hunter2-secret\n",
    W + "history.jsonl": jl(
        {"at": "2026-12-01T09:00:05", "test": "login", "result": "Passed", "seconds": 3.2, "kind": "run",
         "dir": "2026-12-01/09-00-00_run_login", "via": "serve", "app": {"branch": "main", "commit": "abc1234"},
         "kit": "0.68.0"},
        {"at": "2026-12-01T09:10:30", "test": "home-01", "result": "Failed", "seconds": 20.5, "kind": "run",
         "app": {"branch": "main", "commit": "abc1234"}},
        {"at": "2026-12-01T09:20:00", "test": "login", "result": "Failed", "seconds": 4.0, "kind": "run",
         "dir": "2026-12-01/09-19-50_run_login_iPhone-17"},
        {"at": "bad", "test": "x"},
    ) + "깨진 줄\n",
    W + "results/2026-12-01/09-00-00_run_login/summary.txt": "통과 1 / 실패 0\n비번 hunter2-secret\n",
    W + "results/2026-12-01/09-00-00_run_login/output.log": LOG,
    W + "results/2026-12-01/09-00-00_run_login/shots/step-1.png": "PNG",
    W + "results/2026-12-01/09-00-00_run_login/screen-1.txt": "Button #a \"로그인\" @0,0 10x10\n",
    W + "results/2026-12-01/09-10-00_run_home-01/output.log": "로그만\n",
    W + "results/2026-12-01/09-10-00_run_home-01/failure.png": "PNG",
    W + "results/2026-12-01/09-10-00_run_home-01/failure.mp4": "MP4",
    W + "results/2026-12-01/09-19-50_run_login_iPhone-17/summary.txt": "통과 0 / 실패 1\n",
    W + "results/2026-12-01/09-30-00_test/output.log": "",
    W + "results/2026-12-02/08-00-00_build-app/output.log": "빌드\n",
    W + "results/2026-12-02/not-a-run/output.log": "",
    W + "results/recordings/2026-12-02_08-00-00.mp4": "MP4",
    W + "results/ai/2026-12-01_10-00-00/meta.json": json.dumps(
        {"client": "claude-code", "goal": "로그인 확인", "via": "qakit ui", "mode": "qa", "started": "2026-12-01T10:00:00",
         "ended": "2026-12-01T10:05:30", "code": 0, "cost": 0.12, "turns_used": 7}, ensure_ascii=False),
    W + "results/ai/2026-12-01_10-00-00/log.jsonl": jl(
        {"at": "2026-12-01T10:00:10", "tool": "launch", "args": {}, "ok": True, "seconds": 2.1, "summary": "앱을 켬"},
        {"at": "2026-12-01T10:00:20", "tool": "tap", "args": {"target": "LoginViewController.loginButton"}, "ok": True,
         "seconds": 0.8, "summary": "누름"},
        {"at": "2026-12-01T10:00:30", "tool": "expect", "args": {"text": "홈"}, "ok": False, "seconds": 5.0,
         "summary": "❌ 없음"}),
    W + "results/ai/2026-12-01_10-00-00/report.md": "# 보고서\n문제 1개\n",
    W + "results/ai/2026-12-01_10-00-00/issues.jsonl": jl(
        {"title": "버튼이 안 눌림", "severity": "중간", "steps": ["launch"], "expected": "홈", "actual": "그대로",
         "reproduced": True, "n": 1, "screenshot": "issue-1.jpg", "video": None}),
    W + "results/ai/2026-12-01_10-00-00/issue-1.jpg": "JPG",
    W + "results/ai/2026-12-01_11-00-00/meta.json": json.dumps(
        {"client": "claude-code", "goal": "대화", "via": "qakit ui 대화", "mode": "chat", "started": "2026-12-01T11:00:00",
         "pid": 999999}, ensure_ascii=False),
    W + "results/ai/2026-12-01_11-00-00/chat.md": "**나**: 안녕\n\n**AI**: 네\n\n",
    W + ".qakit/do-steps.jsonl": jl(
        {"step": "tap: 옛 단계", "at": "2026-12-01T10:00:00"},
        {"event": "launch", "at": "2026-12-01T10:00:01"},
        {"step": "tap: LoginViewController.loginButton", "at": "2026-12-01T10:00:02"},
        {"step": "wait: HomeViewController.titleLabel", "at": "2026-12-01T10:00:03"}),
    W + ".qakit/do-steps-prev/2026-12-01_09-00-00.jsonl": jl(
        {"event": "launch", "at": "2026-12-01T09:00:00"},
        {"step": "tap: A", "at": "2026-12-01T09:00:01"},
        {"step": "tap: B", "at": "2026-12-01T09:00:02"},
        {"step": "tap: C", "at": "2026-12-01T09:00:03"},
        {"step": "tap: D", "at": "2026-12-01T09:00:04"}),
}

CASES = [
    {
        "name": "data-read",
        "files": RUN_FILES,
        "requests": [
            get("/api/info"),
            get("/api/runs"),
            get("/api/runs", limit="2"),
            get("/api/run", dir="2026-12-01/09-00-00_run_login"),
            get("/api/run", dir="2026-12-01/09-10-00_run_home-01"),
            get("/api/run", dir="../.."),
            get("/api/run", dir="2026-12-01/없음"),
            get("/api/file", dir="2026-12-01/09-00-00_run_login", name="output.log"),
            get("/api/file", dir="2026-12-01/09-00-00_run_login", name="shots/step-1.png"),
            get("/api/file", dir="2026-12-01/09-00-00_run_login", name="../09-10-00_run_home-01/output.log"),
            get("/api/file", dir="2026-12-01/09-00-00_run_login", name="없음.txt"),
            get("/api/scenarios"),
            get("/api/coverage"),
            get("/api/ai/sessions"),
            get("/api/ai/session", dir="ai/2026-12-01_10-00-00"),
            get("/api/ai/session", dir="2026-12-01/09-00-00_run_login"),
            get("/api/ai"),
            get("/api/ai", since="2"),
        ],
    },
    {
        "name": "src-and-ids",
        "files": {W + "steps/login-flow.qa.yml": "steps:\n  - use: open-app\n  - tap: LoginViewController.loginButton\n"},
        "requests": [
            get("/api/steps-files"),
            get("/api/src", list="1"),
            get("/api/src", kind="scenario", name="login"),
            get("/api/src", kind="step", name="open-app"),
            get("/api/src", kind="scenario", name="없음"),
            get("/api/src", kind="other", name="login"),
            get("/api/src", kind="scenario", name="../x"),
            get("/api/ids"),
            get("/api/ids", q="login"),
            get("/api/ids", q="없는것"),
            get("/api/do-steps"),
            get("/api/taps"),
            get("/api/taps", since="0"),
        ],
    },
    {
        "name": "src-check",
        "requests": [
            post("/api/src/check", kind="scenario", name="x", text="steps:\n  - tap: Nope.id\n"),
            post("/api/src/check", kind="scenario", name="x", text="title: \"열림\n"),
            post("/api/src/check", kind="scenario", name="x", text="title: t\n"),
            post("/api/src/check", kind="scenario", name="x", text="steps: 3\n"),
            post("/api/src/check", kind="scenario", name="x", text="steps:\n  - use: no-such-step\n"),
            post("/api/src/check", kind="scenario", name="x",
                 text="tags: [smoke, a]\nsteps:\n  - use: open-app\n  - tap: LoginViewController.loginButton\n"),
            post("/api/src/check", kind="scenario", name="x",
                 text="tags: solo\nsteps:\n  - launch\n  - repeat:\n      times: 2\n      steps:\n        - tap: LoginViewController.loginButton\n"),
            post("/api/src/check", kind="scenario", name="x",
                 text="steps:\n  - launch\ninterrupts:\n  - when: { id: Alert.ok }\n    do:\n      - tap: Alert.ok\n"),
            post("/api/src/check", kind="step", name="open-app", text="steps:\n  - use: open-app\n"),
            post("/api/src/check", kind="step", name="helper", text="steps:\n  - launch\n"),
            post("/api/src/check", kind="scenario", name="../bad", text="steps: []\n"),
            post("/api/src/check", kind="nope", name="x", text="steps: []\n"),
        ],
    },
    {
        "name": "src-save",
        "requests": [
            post("/api/src/save", kind="scenario", name="../bad", text="steps: []\n"),
            post("/api/src/save", kind="scenario", name="login", text="steps: []\n", create=True),
            post("/api/src/save", kind="scenario", name="없음", text="steps: []\n"),
            post("/api/src/save", kind="scenario", name="login", text="steps:\n  - launch\n", baseHash="0" * 40),
            post("/api/src/save", kind="scenario", name="new-one", text="title: \"열림\n", create=True),
            post("/api/src/save", kind="scenario", name="new-one", text="title: t\n", create=True),
            post("/api/src/save", kind="scenario", name="new-one",
                 text="title: 새 시나리오\ntags: [smoke]\nsteps:\n  - launch\n  - tap: Nope.id", create=True),
            post("/api/src/save", kind="step", name="new-step", text="steps:\n  - launch\n", create=True),
            get("/api/src", kind="scenario", name="new-one"),
        ],
        "read": ["scenarios/new-one.qa.yml", "steps/new-step.qa.yml", "README.md"],
    },
    {
        "name": "src-save-hash",
        "requests": [
            get("/api/src", kind="scenario", name="home-02"),
            post("/api/src/save", kind="scenario", name="home-02", text="title: 홈 목록\nsteps:\n  - launch\n",
                 baseHash=HOME02_HASH),
            post("/api/src/save", kind="scenario", name="home-02", text="steps: []\n", baseHash=HOME02_HASH),
        ],
        "read": ["scenarios/home-02.qa.yml", "README.md"],
    },
    {
        "name": "steps-and-drafts",
        "files": {k: v for k, v in RUN_FILES.items() if "do-steps" in k},
        "requests": [
            post("/api/do-steps", steps="nope"),
            post("/api/do-steps", steps=["tap: A", " "]),
            post("/api/do-steps", steps=[" tap: LoginViewController.loginButton ", "wait: HomeViewController.titleLabel",
                                          "tap: X"]),
            get("/api/do-steps"),
            post("/api/do-steps/restore", name="없음"),
            post("/api/do-steps/restore", name="2026-12-01_09-00-00"),
            get("/api/do-steps"),
            post("/api/draft", name="잘못된 이름!"),
            post("/api/draft", name="d1", start="no-such"),
            post("/api/draft", name="d1", title="초안", tags=["smoke", "bad tag", "x"], start="open-app"),
            post("/api/draft", name="login"),
            post("/api/draft/save", name="none", text="steps: []\n"),
            post("/api/draft/save", name="d1", text=5),
            post("/api/draft/save", name="d1", text="title: \"열림\n", merged=2, fromLaunch=False),
            post("/api/draft/save", name="d1", text="steps:\n  - launch\n  - tap: Nope.id\n  - repeat:\n      times: 2\n      steps:\n        - tap: A\n", merged="3"),
            post("/api/draft/publish", name="d1"),
            post("/api/draft/verify", name="none"),
        ],
        "read": [".qakit/do-steps.jsonl", ".qakit/drafts/d1.qa.yml", ".qakit/drafts/login.qa.yml"],
    },
    {
        "name": "guards",
        "requests": [
            post("/api/run"),
            post("/api/run", scenarios=["bad name!"], tags=["no good"]),
            post("/api/job/stop"),
            post("/api/touch", kind="tap", x="a"),
            post("/api/touch", kind="swipe", x=0.1, y=0.2),
            post("/api/touch", kind="press"),
            post("/api/do", step=""),
            post("/api/do", step="x" * 2001),
            post("/api/record/stop"),
            post("/api/ai/stop"),
            post("/api/ai/chat/new"),
            post("/api/ai/start", goal=""),
            post("/api/ai/start", goal="g", name="Bad_Name"),
            post("/api/ai/start", goal="g", start="no-such"),
            post("/api/ai/start", goal="g", fromSession="2026-12-01/x"),
            post("/api/ai/chat", message=""),
            post("/api/nope"),
            get("/api/job"),
            get("/api/job", **{"from": "3"}),
            get("/api/busy"),
            get("/api/record"),
            get("/api/ai/job"),
            get("/api/nope"),
        ],
    },
    {
        "name": "worktree-config",
        "requests": [
            get("/api/worktree"),
            post("/api/worktree/config", base="bad branch"),
            post("/api/worktree/config", mode="sometimes"),
            post("/api/worktree/config", base="develop", mode="warn"),
            post("/api/worktree/config", mode="auto"),
            post("/api/worktree/update", base="bad branch"),
        ],
        "read": ["qakit.yml"],
    },
    {
        "name": "workspaces",
        "files": {
            "home/.qakit/workspaces.json": json.dumps({
                "{TMP}/work/other": {"name": "other", "platform": "android", "last": "2026-12-01T09:00:00"},
                "{TMP}/work/gone": {"name": "gone", "platform": "ios", "last": "2026-12-02T09:00:00"},
                "{TMP}/work/ios-run/QA": {"name": "demo", "platform": "ios", "build": "debug", "last": "2026-11-01T09:00:00"},
            }, ensure_ascii=False),
            "work/other/qakit.yml": "name: other\nplatform: android\napp:\n  package: com.example.other\n",
        },
        "requests": [
            get("/api/workspaces"),
            post("/api/workspaces/open", path="{TMP}/work/nowhere"),
            post("/api/workspaces/open", path="{TMP}/work/ios-run/QA"),
        ],
        "read": ["{HOME}/.qakit/workspaces.json"],
    },
]


def main():
    for c in CASES:
        c.setdefault("files", {})
        c.update(ws="ios-run", cwd="QA", fake=FAKE)
    out = {"cases": CASES}
    with open(sys.argv[1], "w", encoding="utf-8") as f:
        json.dump(out, f, ensure_ascii=False, indent=1)
        f.write("\n")


if __name__ == "__main__":
    main()
