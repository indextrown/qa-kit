#!/usr/bin/python3
"""골든 비교용 가짜 도구 (xcrun · simslim · adb · emulator · sdkmanager · avdmanager · xcodebuild).

부른 이름(argv[0]의 파일 이름)으로 무엇을 흉내 낼지 정한다. 상태는 $QAKIT_FAKE_DIR/state.json(케이스의 "fake"),
부른 명령은 $QAKIT_FAKE_DIR/calls.log에 한 줄씩 JSON으로 남긴다 — 파이썬과 Rust가 같은 명령을 같은 순서로 부르는지 본다.

- xcrun simctl list|create|rename|delete|boot|bootstatus|get_app_container: state["simctl"] 기기 목록을 읽고 고친다
- xcrun devicectl list devices --json-output <파일>: state["devicectl"]을 그 파일에 쓴다
- simslim on <udid>: state["slim_fail"]이면 실패, 아니면 그 기기를 Booted로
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
    text = " ".join(ARGS)
    for rule in state.get("tools", {}).get(name, []):
        if rule["args"] == text or (rule.get("prefix") and text.startswith(rule["args"])):
            done(rule.get("out", ""), rule.get("err", ""), rule.get("code", 0))
    done(err=f"fake {name}: 규칙 없음: {text}\n", code=97)


if NAME == "xcrun":
    xcrun()
elif NAME == "simslim":
    simslim()
else:
    rules(NAME)
