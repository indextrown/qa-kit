"""골든 기록용: 파이썬 `qakit ui` 서버를 띄워 `/api/*` 응답을 JSON으로 낸다 (6단계 화면용 core API 비교, 10단계에서 지움).

  py_ui.py <작업공간> <요청 JSON 파일>

요청 파일은 [{"method": "GET"|"POST", "path": "/api/...", "query": {...}, "body": {...}}, ...] 이다.
서버는 지금 환경(PATH · HOME · 가짜 도구)을 그대로 물려받고, 응답마다 {"status", "body"}를 낸다.
본문이 JSON이 아니면 글자 그대로, 이미지처럼 글자가 아니면 {"bytes": 길이}로 낸다.
"""
import json
import os
import re
import signal
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

KIT = Path(__file__).resolve().parent.parent.parent


def main():
    ws, req_file = sys.argv[1], sys.argv[2]
    requests = json.loads(Path(req_file).read_text(encoding="utf-8"))
    proc = subprocess.Popen([sys.executable, str(KIT / "bin" / "qakit"), "-w", ws, "ui", "--no-open"],
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                            text=True, start_new_session=True)
    url = None
    seen = []
    deadline = time.time() + 60
    while time.time() < deadline:
        line = proc.stdout.readline()
        if not line:
            break
        seen.append(line)
        m = re.search(r"(http://127\.0\.0\.1:\d+)/\?token=([\w-]+)", line)
        if m:
            url, token = m.group(1), m.group(2)
            break
    if not url:
        proc.kill()
        sys.stderr.write("qakit ui가 주소를 내지 않음:\n" + "".join(seen) + (proc.stdout.read() or ""))
        sys.exit(1)
    out = []
    try:
        for r in requests:
            q = urllib.parse.urlencode(r.get("query") or {})
            full = url + r["path"] + (f"?{q}" if q else "")
            data = json.dumps(r.get("body") or {}, ensure_ascii=False).encode() if r["method"] == "POST" else None
            req = urllib.request.Request(full, data=data, method=r["method"])
            req.add_header("Cookie", f"qakit_ui={token}")
            if data is not None:
                req.add_header("X-Qakit-UI", "1")
                req.add_header("Content-Type", "application/json")
            try:
                with urllib.request.urlopen(req, timeout=60) as res:
                    status, raw, ctype = res.status, res.read(), res.headers.get("Content-Type") or ""
            except urllib.error.HTTPError as e:
                status, raw, ctype = e.code, e.read(), e.headers.get("Content-Type") or ""
            if ctype.startswith("application/json"):
                body = json.loads(raw)
            elif ctype.startswith("text/"):
                body = raw.decode("utf-8", "replace")
            else:
                body = {"bytes": len(raw), "type": ctype}
            out.append({"status": status, "body": body})
    finally:
        os.killpg(proc.pid, signal.SIGINT)
        try:
            proc.wait(timeout=15)
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
    print(json.dumps(out, ensure_ascii=False))


if __name__ == "__main__":
    main()
