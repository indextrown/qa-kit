#!/usr/bin/python3
"""골든 비교용 가짜 도구 (xcrun · simslim · adb · emulator · sdkmanager · avdmanager · xcodebuild).

부른 이름(argv[0]의 파일 이름)으로 무엇을 흉내 낼지 정한다. 상태는 $QAKIT_FAKE_DIR/state.json(케이스의 "fake"),
부른 명령은 $QAKIT_FAKE_DIR/calls.log에 한 줄씩 JSON으로 남긴다 — 파이썬과 Rust가 같은 명령을 같은 순서로 부르는지 본다.

- xcrun simctl list|create|rename|delete|boot|bootstatus|get_app_container: state["simctl"] 기기 목록을 읽고 고친다
- xcrun devicectl list devices --json-output <파일>: state["devicectl"]을 그 파일에 쓴다
- simslim on <udid>: state["slim_fail"]이면 실패, 아니면 그 기기를 Booted로
- xcodebuild(4단계): -version · -list · -showBuildSettings는 state["xcodebuild"] 값, build · build-for-testing ·
  test-without-building은 state["xcodebuild"]의 같은 이름 목록에서 앞의 것을 하나씩 꺼내 결과 폴더 · 앱 · 파일을 만든다.
  test_serve면 상주 실행기처럼 HTTP 서버가 되어 state["serve"]의 응답을 차례로 돌려준다
- xcrun xcresulttool: test-without-building이 결과 폴더에 남긴 fake.json을 읽는다
- xcodegen · sysctl · gradlew: 프로젝트 · 아키텍처 · APK를 흉내 낸다
- 그 밖(adb 등): state["tools"][이름]의 규칙 {"args": "인자 문자열", "out", "err", "code"} 중 처음 맞는 것
"""
import json
import os
import sys
from pathlib import Path

FAKE = Path(os.environ["QAKIT_FAKE_DIR"])
STATE_FILE = FAKE / "state.json"
NAME = Path(sys.argv[0]).name
ARGS = sys.argv[1:]

state = json.loads(STATE_FILE.read_text(encoding="utf-8")) if STATE_FILE.exists() else {}
with open(FAKE / "calls.log", "a", encoding="utf-8") as log:
    log.write(json.dumps([NAME, *ARGS], ensure_ascii=False) + "\n")


def save():
    STATE_FILE.write_text(json.dumps(state, ensure_ascii=False, indent=1), encoding="utf-8")


def device(udid):
    for devices in state.get("simctl", {}).values():
        for d in devices:
            if d["udid"] == udid:
                return d
    return None


def log_call(row):
    with open(FAKE / "calls.log", "a", encoding="utf-8") as f:
        f.write(json.dumps(row, ensure_ascii=False) + "\n")


def arg_after(flag, default=None):
    return ARGS[ARGS.index(flag) + 1] if flag in ARGS else default


def take(key):
    """state["xcodebuild"][key] 목록에서 앞의 것을 하나 꺼낸다 (없으면 빈 dict)."""
    queue = state.setdefault("xcodebuild", {}).get(key) or []
    entry = queue.pop(0) if queue else {}
    save()
    return entry


def done(out="", err="", code=0):
    if out:
        sys.stdout.write(out)
    if err:
        sys.stderr.write(err)
    sys.exit(code)


def xcrun():
    sims = state.setdefault("simctl", {})
    if ARGS[:2] == ["simctl", "list"]:
        done(json.dumps({"devices": sims}, ensure_ascii=False) + "\n")
    if ARGS[:2] == ["simctl", "create"]:
        state["created"] = state.get("created", 0) + 1
        udid = f"BBBBBBBB-0000-0000-0000-{state['created']:012d}"
        sims.setdefault(ARGS[4], []).append({"udid": udid, "name": ARGS[2], "state": "Shutdown",
                                             "deviceTypeIdentifier": ARGS[3], "isAvailable": True})
        save()
        done("Created\n" + udid + "\n")
    if ARGS[:2] == ["simctl", "rename"]:
        device(ARGS[2])["name"] = ARGS[3]
        save()
        done()
    if ARGS[:2] == ["simctl", "delete"]:
        for devices in sims.values():
            devices[:] = [d for d in devices if d["udid"] != ARGS[2]]
        save()
        done()
    if ARGS[:2] == ["simctl", "boot"]:
        device(ARGS[2])["state"] = "Booted"
        save()
        done()
    if ARGS[:2] == ["simctl", "bootstatus"]:
        done("Device already booted\n")
    if ARGS[:2] == ["simctl", "get_app_container"]:
        if ARGS[3] in state.get("apps", {}).get(ARGS[2], []):
            done(f"/fake/containers/{ARGS[3]}.app\n")
        done(err="An error was encountered processing the command (code=2)\n", code=2)
    if ARGS[:4] == ["xcresulttool", "get", "test-results", "tests"]:
        f = Path(arg_after("--path")) / "fake.json"
        if not f.exists():
            done(err="Error: result bundle not found\n", code=1)
        done(json.dumps(json.loads(f.read_text(encoding="utf-8")).get("tests", {}), ensure_ascii=False) + "\n")
    if ARGS[:4] == ["xcresulttool", "get", "test-results", "activities"]:
        f = Path(arg_after("--path")) / "fake.json"
        acts = json.loads(f.read_text(encoding="utf-8")).get("activities", {}) if f.exists() else {}
        if arg_after("--test-id") not in acts:
            done(err="Error: no activities\n", code=1)
        done(json.dumps(acts[arg_after("--test-id")], ensure_ascii=False) + "\n")
    if ARGS[:3] == ["xcresulttool", "export", "attachments"]:
        f = Path(arg_after("--path")) / "fake.json"
        dest = Path(arg_after("--output-path"))
        entries = json.loads(f.read_text(encoding="utf-8")).get("attachments") if f.exists() else None
        if entries is None:
            done(err="Error: no attachments\n", code=1)
        manifest = []
        for e in entries:
            items = []
            for a in e.get("attachments", []):
                (dest / a["exportedFileName"]).write_text(a.get("content", ""), encoding="utf-8")
                items.append({k: v for k, v in a.items() if k != "content"})
            manifest.append({"testIdentifier": e["testIdentifier"], "attachments": items})
        (dest / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False), encoding="utf-8")
        done()
    if ARGS[:1] == ["simctl"] and ARGS[1:2] and ARGS[1] in ("install", "uninstall", "terminate", "keychain", "privacy", "io"):
        match_rule("xcrun")
        done()
    if ARGS[:3] == ["devicectl", "list", "devices"]:
        out = ARGS[ARGS.index("--json-output") + 1]
        Path(out).write_text(json.dumps(state.get("devicectl", {}), ensure_ascii=False), encoding="utf-8")
        done()
    rules(NAME)


def simslim():
    if ARGS[:1] == ["on"]:
        if state.get("slim_fail"):
            done("simslim: boot timed out\n", code=1)
        d = device(ARGS[1])
        d["state"] = "Booted"
        save()
        done(f"SimSlim on: {ARGS[1]}\n")
    rules(NAME)


def rules(name):
    match_rule(name)
    text = " ".join(ARGS)
    done(err=f"fake {name}: 규칙 없음: {text}\n", code=97)


def write_plist(path, data):
    import plistlib
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "wb") as f:
        plistlib.dump(data, f)


def match_rule(name):
    text = " ".join(ARGS)
    for rule in state.get("tools", {}).get(name, []):
        if rule["args"] == text or (rule.get("prefix") and text.startswith(rule["args"])):
            done(rule.get("out", ""), rule.get("err", ""), rule.get("code", 0))


def xcodebuild():
    match_rule("xcodebuild")
    xb = state.get("xcodebuild", {})
    if "-version" in ARGS:
        done(xb.get("version", "Xcode 26.0\nBuild version 17A324\n"))
    if "-list" in ARGS:
        if "list" not in xb:
            done(err="xcodebuild: error: no project\n", code=66)
        done(json.dumps(xb["list"], ensure_ascii=False) + "\n")
    if "-showBuildSettings" in ARGS:
        out = xb.get("settings", {}).get(arg_after("-scheme"))
        done(out or "", code=0 if out else 65)
    action = ARGS[0]
    if action == "build":
        entry = take("build")
        app = entry.get("app") or xb.get("app")
        if app and entry.get("code", 0) == 0:
            sdk = "iphoneos" if "generic/platform=iOS" in ARGS else "iphonesimulator"
            products = Path(arg_after("-derivedDataPath")) / "Build" / "Products"
            bundle = products / f"{arg_after('-configuration')}-{sdk}" / f"{app['name']}.app"
            write_plist(bundle / "Info.plist", {"CFBundleIdentifier": app["bundle"], "CFBundleExecutable": app["name"]})
        done(entry.get("out", "** BUILD SUCCEEDED **\n"), code=entry.get("code", 0))
    if action == "build-for-testing":
        entry = take("build-for-testing")
        if entry.get("code", 0) == 0:
            products = Path(arg_after("-derivedDataPath")) / "Build" / "Products"
            products.mkdir(parents=True, exist_ok=True)
            (products / "Runner_iphonesimulator.xctestrun").write_text("xctestrun", encoding="utf-8")
        done(entry.get("out", "** TEST BUILD SUCCEEDED **\n"), code=entry.get("code", 0))
    if action == "test-without-building":
        log_call(["env"] + sorted(f"{k}={'<TOKEN>' if k == 'TEST_RUNNER_QA_ARG_SERVE_TOKEN' else v}"
                                  for k, v in os.environ.items() if k.startswith("TEST_RUNNER_")))
        if arg_after("-only-testing", "").endswith("/test_serve"):
            serve(os.environ.get("TEST_RUNNER_QA_ARG_SERVE_STATE"), os.environ["TEST_RUNNER_QA_ARG_SERVE_TOKEN"], None)
        entry = take("test")
        results = os.environ.get("TEST_RUNNER_QA_RESULTS_DIR")
        for rel, content in (entry.get("files") or {}).items():
            target = Path(results) / rel
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(content, encoding="utf-8")
        if "results" in entry:
            bundle = Path(arg_after("-resultBundlePath"))
            bundle.mkdir(parents=True, exist_ok=True)
            (bundle / "fake.json").write_text(json.dumps(entry["results"], ensure_ascii=False), encoding="utf-8")
        done(entry.get("out", ""), code=entry.get("code", 0))
    rules(NAME)


def serve(ready_file, token, port):
    """상주 실행기 흉내: POST마다 state["serve"][경로] 목록에서 앞의 응답을 돌려준다. /stop이나 5초 동안 요청이 없으면 끝."""
    import http.server

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            body = self.rfile.read(int(self.headers.get("Content-Length") or 0)).decode("utf-8")
            ok_token = self.headers.get("X-Qakit-Token") == token
            log_call(["serve", self.path, json.loads(body or "{}"), ok_token])
            current = json.loads(STATE_FILE.read_text(encoding="utf-8")) if STATE_FILE.exists() else {}
            queue = current.setdefault("serve", {}).get(self.path) or []
            res = queue.pop(0) if len(queue) > 1 else (queue[0] if queue else {"ok": True})
            STATE_FILE.write_text(json.dumps(current, ensure_ascii=False, indent=1), encoding="utf-8")
            data = json.dumps(res, ensure_ascii=False).encode("utf-8")
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            if self.path == "/stop":
                self.server.stopping = True

        def log_message(self, *a):
            pass

    import select
    server = http.server.HTTPServer(("127.0.0.1", port or 0), Handler)
    server.stopping = False
    if ready_file:
        Path(ready_file).write_text(json.dumps({"port": server.server_address[1], "token": token}), encoding="utf-8")
    while not server.stopping:
        if not select.select([server.socket], [], [], 5)[0]:
            break
        server.handle_request()
    sys.exit(0)


def xcodegen():
    spec = arg_after("--spec")
    if spec:
        target = Path(arg_after("--project")) / "QAScenarioRunner.xcodeproj"
    else:
        target = Path.cwd() / "QARunner.xcodeproj"
    target.mkdir(parents=True, exist_ok=True)
    (target / "project.pbxproj").write_text("// fake\n", encoding="utf-8")
    done()


def gradlew():
    """./gradlew --console=plain :app:assembleDebug → state["gradle"]: {"out", "code", "apk": {"module", "variant", "id"}}"""
    g = state.get("gradle", {})
    apk = g.get("apk")
    if apk and g.get("code", 0) == 0:
        out = Path.cwd() / Path(*apk["module"].split(":")) / "build" / "outputs" / "apk" / apk["variant"]
        out.mkdir(parents=True, exist_ok=True)
        (out / f"app-{apk['variant']}.apk").write_bytes(b"\0" * 2048)
        (out / "output-metadata.json").write_text(json.dumps({
            "variantName": apk["variant"], "applicationId": apk["id"],
            "elements": [{"outputFile": f"app-{apk['variant']}.apk"}]}), encoding="utf-8")
    done(g.get("out", "BUILD SUCCESSFUL\n"), code=g.get("code", 0))


def adb_serve():
    """adb forward tcp:0 tcp:<기기 포트>는 빈 포트를 정해 기억하고, am instrument는 그 포트에서 상주 실행기가 된다."""
    text = " ".join(ARGS)
    if "forward tcp:0 tcp:" in text:
        import socket
        s = socket.socket()
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
        s.close()
        state.setdefault("forward", {})[ARGS[-1]] = port
        save()
        done(f"{port}\n")
    if "shell am instrument" in text and "com.qakit.runner.ServeTest" in text:
        token = ARGS[ARGS.index("token") + 1]
        serve(None, token, state["forward"]["tcp:7912"])


if NAME == "xcrun":
    xcrun()
elif NAME == "xcodebuild":
    xcodebuild()
elif NAME == "xcodegen":
    xcodegen()
elif NAME == "sysctl":
    done(state.get("sysctl", "1") + "\n")
elif NAME == "gradlew":
    gradlew()
elif NAME == "adb" and ("forward tcp:0" in " ".join(ARGS) or "am instrument" in " ".join(ARGS)):
    adb_serve()
    rules(NAME)
elif NAME == "simslim":
    simslim()
else:
    rules(NAME)
