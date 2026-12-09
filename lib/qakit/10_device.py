# qakit — 시뮬레이터·실기기
# bin/qakit이 lib/qakit/*.py를 이름 순서대로 한 이름 공간에 읽는다 (따로 import하지 않음).
# ─────────────────────────────── 시뮬레이터 ───────────────────────────────

def simulator_udid(name_or_udid, timeout=None):
    data = json.loads(run(["xcrun", "simctl", "list", "devices", "available", "-j"], timeout=timeout).stdout)
    candidates = []
    for runtime, devices in data["devices"].items():
        if "iOS" not in runtime:
            continue
        for d in devices:
            if d["udid"] == name_or_udid:
                return d["udid"], d["state"]
            if d["name"] == name_or_udid:
                candidates.append((runtime, d))
    if not candidates:
        return None, None
    runtime, d = sorted(candidates, key=lambda c: c[0])[-1]  # 가장 최신 iOS
    return d["udid"], d["state"]


def simulator_info(name_or_udid, timeout=None):
    """simulator_udid와 같은 규칙으로 찾은 기기 → {udid, name, state, deviceType, runtime} 또는 None"""
    data = json.loads(run(["xcrun", "simctl", "list", "devices", "available", "-j"], timeout=timeout).stdout)
    candidates = []
    for runtime, devices in data["devices"].items():
        if "iOS" not in runtime:
            continue
        for d in devices:
            found = {"udid": d["udid"], "name": d["name"], "state": d["state"],
                     "deviceType": d.get("deviceTypeIdentifier"), "runtime": runtime}
            if d["udid"] == name_or_udid:
                return found
            if d["name"] == name_or_udid:
                candidates.append(found)
    return sorted(candidates, key=lambda c: c["runtime"])[-1] if candidates else None


def ios_runtime_version(runtime):
    """com.apple.CoreSimulator.SimRuntime.iOS-26-5 → (26, 5). 모르면 (0, 0)"""
    m = re.search(r"iOS-(\d+)-(\d+)", runtime or "")
    return (int(m.group(1)), int(m.group(2))) if m else (0, 0)


SLIM_MIN_IOS = (18, 5)   # SimSlim 설정이 재부팅 뒤에도 남는 첫 런타임 (README)
SIMSLIM_INSTALL = "brew install mobai-app/tap/simslim"


def ensure_slim_simulator(ws):
    """슬림 시뮬레이터가 없으면 기본 시뮬레이터와 같은 기기 종류·런타임으로 만들고 SimSlim을 적용한다 → (udid, state).
    임시 이름으로 만들고 simslim on이 성공해야 진짜 이름으로 바꾼다 — 중간에 끊겨도 슬림이 아닌 기기를 슬림으로 쓰지 않게.
    기본 시뮬레이터는 부팅하거나 바꾸지 않는다. 두 실행이 동시에 와도 파일 잠금으로 하나만 만든다.
    simslim이 없거나 iOS가 낮으면: --slim을 직접 줬으면 멈추고, 기본(슬림)이면 기본 시뮬레이터로 되돌린다."""
    if not shutil.which("simslim"):
        use_stock_simulator(ws, ("슬림 시뮬레이터에는 SimSlim(simslim 명령)이 필요합니다.", f"{SIMSLIM_INSTALL}  (또는 --no-slim으로 실행)"))
        return simulator_udid(ws.simulator)
    stock = simulator_info(ws.stock_simulator)
    if not stock:
        fail(f"시뮬레이터 '{ws.stock_simulator}'를 찾지 못했습니다.",
             "xcrun simctl list devices available 로 이름을 확인하고 qakit.yml의 simulator를 고치세요.")
    version = ios_runtime_version(stock["runtime"])
    if version < SLIM_MIN_IOS:
        use_stock_simulator(ws, (f"슬림 시뮬레이터는 iOS 18.5 이상에서만 씁니다 (지금 iOS {version[0]}.{version[1]}).",
                                 "그보다 낮으면 재부팅할 때 슬림 설정이 풀립니다. 새 iOS 런타임을 설치하거나 --no-slim으로 실행하세요."))
        return simulator_udid(ws.simulator)
    lock_dir = Path.home() / ".qakit" / "locks"
    lock_dir.mkdir(parents=True, exist_ok=True)
    with open(lock_dir / "slim-create.lock", "a+") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        udid, state = simulator_udid(ws.simulator)
        if udid:   # 기다리는 동안 다른 실행이 만들었다
            return udid, state
        temp = ws.simulator[:-len(SLIM_SUFFIX)] + SLIM_TEMP_SUFFIX
        for _ in range(20):   # 지난번에 만들다 끊긴 것
            left, _state = simulator_udid(temp)
            if not left:
                break
            run(["xcrun", "simctl", "delete", left], check=False)
        info(f"슬림 시뮬레이터 만드는 중 (처음 한 번, 1~2분): {ws.simulator} ← {stock['name']} · {stock['runtime'].split('.')[-1]}")
        new = run(["xcrun", "simctl", "create", temp, stock["deviceType"], stock["runtime"]]).stdout.strip().splitlines()[-1].strip()
        r = run(["simslim", "on", new], check=False)
        if r.returncode != 0:
            run(["xcrun", "simctl", "delete", new], check=False)
            fail(f"SimSlim 적용 실패 ({r.returncode}) → 만든 시뮬레이터를 지웠습니다.\n{(r.stdout or '')[-2000:]}",
                 "simslim on을 직접 돌려 원인을 보거나 --no-slim으로 실행하세요.")
        run(["xcrun", "simctl", "rename", new, ws.simulator])
        for p in ws.state_dir.glob("installed*-slim.json"):   # 새 기기에는 앱이 없다
            p.unlink()
        ok(f"슬림 시뮬레이터 준비: {ws.simulator}")
    return simulator_udid(ws.simulator)   # simslim on이 켜 둔 채로 끝내므로 상태를 다시 읽는다


BOOTED = {}


def ensure_booted(ws):
    """시뮬레이터 udid (꺼져 있으면 부팅). 한 번 실행 안에서는 재사용한다."""
    if ws.platform == "android":   # 안드로이드: 에뮬레이터 serial (꺼져 있으면 띄움)
        key = "android:" + ws.emulator
        if key not in BOOTED:
            BOOTED[key] = android_serial(ws.emulator)
        return BOOTED[key]
    if ws.simulator not in BOOTED:
        BOOTED[ws.simulator] = _ensure_booted(ws)
    return BOOTED[ws.simulator]


def _ensure_booted(ws):
    udid, state = simulator_udid(ws.simulator)
    if not udid and ws.slim:
        udid, state = ensure_slim_simulator(ws)
    if not udid:
        fail(f"시뮬레이터 '{ws.simulator}'를 찾지 못했습니다.",
             "xcrun simctl list devices available 로 이름을 확인하고 qakit.yml의 simulator를 고치세요.")
    if state != "Booted":
        info(f"시뮬레이터 부팅 중: {ws.simulator}")
        run(["xcrun", "simctl", "boot", udid], check=False)
        run(["xcrun", "simctl", "bootstatus", udid, "-b"])
    return udid


@contextlib.contextmanager
def sim_lock(ws, what):
    """시뮬레이터 하나에 qakit 실행은 한 번에 하나만. 두 실행이 같은 앱을 동시에 조작하면 입력이 섞인다.
    다른 실행이 있으면 누가 돌리는지 알려 주고 끝날 때까지 기다린다."""
    udid = ws.device["udid"] if ws.device else ensure_booted(ws)
    lock_dir = Path.home() / ".qakit" / "locks"
    lock_dir.mkdir(parents=True, exist_ok=True)
    path = lock_dir / f"{udid}.lock"
    f = open(path, "a+")
    try:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            f.seek(0)
            holder = f.read().strip() or "다른 qakit 실행"
            warn(f"이 {'기기' if ws.device else '시뮬레이터'}에서 다른 실행이 진행 중입니다 → 끝날 때까지 기다립니다\n   ({holder})")
            fcntl.flock(f, fcntl.LOCK_EX)
            ok("앞선 실행이 끝났습니다. 시작합니다.")
        f.seek(0)
        f.truncate()
        f.write(f"pid {os.getpid()} · {what} · {ws.root} · {datetime.datetime.now():%H:%M:%S} 시작")
        f.flush()
        yield udid
    finally:
        fcntl.flock(f, fcntl.LOCK_UN)
        f.close()


def device_busy(udid):
    """이 기기를 다른 qakit 실행(run·do·build-app)이 쓰는 중인가 — 기다리지 않고 바로 확인. 쓰는 중이면 그 설명 글."""
    path = Path.home() / ".qakit" / "locks" / f"{udid}.lock"
    if not path.exists():
        return None
    with open(path, "a+") as f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            f.seek(0)
            return f.read().strip() or "다른 qakit 실행"
        fcntl.flock(f, fcntl.LOCK_UN)
    return None


def app_installed(udid, bundle_id, timeout=None):
    r = run(["xcrun", "simctl", "get_app_container", udid, bundle_id], check=False, timeout=timeout)
    return r.returncode == 0


# ─────────────────────────────── 실기기 (--device) ───────────────────────────────
# 같은 네트워크(또는 케이블)로 연결된 iPhone/iPad에서 시나리오를 돌린다.
# 시뮬레이터와 다른 점: 앱·실행기를 개발자 팀으로 서명, AutoID dylib을 앱 안(Frameworks/)에 넣고 다시 서명,
# devicectl로 설치. Mac 파일을 읽고 쓸 수 없어 시나리오는 내용째(base64) 넘기고 결과는 테스트 첨부로 받는다.

DEVICE_AUTOID_PATH = "@executable_path/Frameworks/QAAutoID.dylib"


def list_devices():
    """devicectl이 아는 iOS 기기 목록 (페어링된 것)."""
    out = Path(tempfile.mkstemp(suffix=".json")[1])
    try:
        run(["xcrun", "devicectl", "list", "devices", "--json-output", str(out)], check=False)
        data = json.loads(out.read_text() or "{}")
    except (OSError, ValueError):
        data = {}
    finally:
        out.unlink(missing_ok=True)
    devices = []
    for d in (data.get("result") or {}).get("devices", []):
        hw, dp, cp = d.get("hardwareProperties", {}), d.get("deviceProperties", {}), d.get("connectionProperties", {})
        if hw.get("platform") not in ("iOS", "iPadOS") or not hw.get("udid"):
            continue
        state = cp.get("tunnelState") or "unavailable"
        transport = cp.get("transportType")
        devices.append({
            "name": dp.get("name") or hw.get("marketingName") or d.get("identifier"),
            "id": d.get("identifier"), "udid": hw.get("udid"),
            "model": hw.get("marketingName") or "", "os": dp.get("osVersionNumber") or "",
            "state": state, "transport": transport,
            "developerMode": dp.get("developerModeStatus") == "enabled",
            "available": state != "unavailable",
        })
    return devices


def device_status_text(d):
    if not d["available"]:
        return "연결 안 됨"
    if d["state"] == "connected":
        return "케이블 연결됨" if d["transport"] == "wired" else "무선 연결됨"
    return "같은 네트워크 (실행할 때 연결)"


def _last_device_file(ws):
    return ws.state_dir / "device.json"


def pick_from_list(title, rows, start=0):
    """방향키로 고르는 목록. rows = [(글자, 선택 가능)]. 고른 번호 또는 None(취소)."""
    import termios
    import tty
    fd = sys.stdin.fileno()
    old = termios.tcgetattr(fd)
    idx = start if rows[start][1] else next((i for i, r in enumerate(rows) if r[1]), 0)
    out = sys.stdout

    def draw(first):
        if not first:
            out.write(f"\x1b[{len(rows) + 2}F")
        out.write(f"\x1b[J{title}  (↑↓ 이동 · Enter 선택 · Esc 취소)\r\n\r\n")
        for i, (text, enabled) in enumerate(rows):
            if i == idx:
                out.write(f"  \x1b[1;36m❯ {text}\x1b[0m\r\n")
            elif not enabled:
                out.write(f"    \x1b[2m{text}\x1b[0m\r\n")
            else:
                out.write(f"    {text}\r\n")
        out.flush()

    def move(step):
        nonlocal idx
        for _ in range(len(rows)):
            idx = (idx + step) % len(rows)
            if rows[idx][1]:
                return

    try:
        tty.setraw(fd)
        out.write("\x1b[?25l")
        draw(True)
        while True:
            ch = os.read(fd, 1)
            if ch in (b"\r", b"\n"):
                return idx
            if ch in (b"q", b"\x03"):
                return None
            if ch == b"\x1b":
                seq = os.read(fd, 2) if select_ready(fd) else b""
                if seq == b"[A":
                    move(-1)
                elif seq == b"[B":
                    move(1)
                elif not seq:
                    return None
            elif ch in (b"k",):
                move(-1)
            elif ch in (b"j",):
                move(1)
            elif ch.isdigit() and 1 <= int(ch) <= len(rows) and rows[int(ch) - 1][1]:
                idx = int(ch) - 1
            draw(False)
    finally:
        termios.tcsetattr(fd, termios.TCSADRAIN, old)
        out.write("\x1b[?25h")
        out.flush()


def text_width(text):
    """터미널에 보이는 폭 (한글 등 넓은 글자는 2칸)."""
    import unicodedata
    return sum(2 if unicodedata.east_asian_width(c) in "WF" else 1 for c in str(text))


def pad(text, width):
    return str(text) + " " * max(1, width - text_width(text))


def select_ready(fd, timeout=0.05):
    import select
    return bool(select.select([fd], [], [], timeout)[0])


def choose_device(ws, arg):
    """--device 값 → 기기 dict, 또는 None(시뮬레이터). select: 방향키 목록 / last: 지난번 기기 / 이름·UDID."""
    devices = list_devices()
    last = {}
    try:
        last = json.loads(_last_device_file(ws).read_text())
    except (OSError, ValueError):
        pass
    arg = str(arg).strip()
    if arg in ("select", "list", "?"):
        if not (sys.stdin.isatty() and sys.stdout.isatty()):
            listing = "\n   ".join(f"{d['name']}  ({d['model']}, iOS {d['os']}, {device_status_text(d)})" for d in devices)
            fail("--device select는 터미널에서만 고를 수 있습니다.",
                 f'--device "<이름>"으로 지정하세요. 기기 목록:\n   {listing or "(페어링된 기기 없음)"}')
        devices.sort(key=lambda d: (not d["available"], d["udid"] != last.get("udid"), d["name"]))
        ready = [d for d in devices if d["available"]]
        sim = {"name": "시뮬레이터", "model": ws.simulator, "sim": True}
        order = ready + [sim] + [d for d in devices if not d["available"]]   # 연결 안 된 기기는 맨 아래
        name_w = max(text_width(d["name"]) for d in order) + 2
        model_w = max(text_width(d["model"]) for d in order) + 2
        rows = []
        for d in order:
            head = pad(d["name"], name_w) + pad(d["model"], model_w)
            if d.get("sim"):
                rows.append((head + "(qakit.yml의 simulator)", True))
                continue
            tag = "   ← 지난번" if d["udid"] == last.get("udid") else ""
            rows.append((head + pad(f"iOS {d['os']}", 13) + device_status_text(d) + tag, d["available"]))
        devices = order
        choice = pick_from_list("실행할 기기를 고르세요", rows)
        if choice is None:
            fail("취소했습니다.")
        if devices[choice].get("sim"):
            return None
        device = devices[choice]
    elif arg == "last":
        device = next((d for d in devices if d["udid"] == last.get("udid")), None)
        if not device:
            fail("지난번에 고른 기기가 없거나 지금 목록에 없습니다.", "--device select로 고르세요")
    else:
        key = arg.lower()
        matches = [d for d in devices if key in (d["udid"].lower(), (d["id"] or "").lower(), d["name"].lower())]
        matches = matches or [d for d in devices if key in d["name"].lower()]
        if len(matches) != 1:
            listing = "\n   ".join(d["name"] for d in devices) or "(페어링된 기기 없음)"
            fail(f"기기 '{arg}'를 " + ("찾지 못했습니다." if not matches else "하나로 정하지 못했습니다."),
                 f"이름을 정확히 쓰거나 --device select로 고르세요. 기기 목록:\n   {listing}")
        device = matches[0]
    if not device["available"]:
        fail(f"{device['name']}이(가) 연결돼 있지 않습니다.",
             "기기 잠금을 풀고 Mac과 같은 Wi-Fi에 있는지 확인하세요 (처음엔 케이블로 한 번 연결해 Xcode에서 페어링)")
    if not device["developerMode"]:
        fail(f"{device['name']}의 개발자 모드가 꺼져 있습니다.", "기기에서 설정 › 개인정보 보호 및 보안 › 개발자 모드를 켜세요")
    ws.state_dir.mkdir(exist_ok=True)
    _last_device_file(ws).write_text(json.dumps({"udid": device["udid"], "name": device["name"]}, ensure_ascii=False))
    info(f"📱 실기기: {device['name']} ({device['model']}, iOS {device['os']}, {device_status_text(device)})")
    return device


def device_team(ws):
    """서명할 개발자 팀: qakit.yml device.team → 앱 빌드 설정의 DEVELOPMENT_TEAM (기억해 둔다)."""
    cfg = ws.cfg.get("device") or {}
    if isinstance(cfg, dict) and cfg.get("team"):
        return str(cfg["team"])
    cache = ws.state_dir / "device-team.json"
    key = f"{ws.project}|{ws.scheme}|{ws.configuration}"
    try:
        data = json.loads(cache.read_text())
        if data.get("key") == key and data.get("team"):
            return data["team"]
    except (OSError, ValueError):
        pass
    r = run(["xcodebuild", "-showBuildSettings", *project_flag(ws.project), "-scheme", ws.scheme,
             "-configuration", ws.configuration, "-destination", "generic/platform=iOS"], check=False)
    team = next((l.split("=", 1)[1].strip() for l in (r.stdout or "").splitlines()
                 if l.strip().startswith("DEVELOPMENT_TEAM =")), "")
    if not team:
        fail("실기기 서명에 쓸 개발자 팀을 찾지 못했습니다.", "qakit.yml에 device: { team: <팀 ID> }를 적으세요")
    ws.state_dir.mkdir(exist_ok=True)
    cache.write_text(json.dumps({"key": key, "team": team}))
    return team


def signing_certificate_sha1(app_path):
    """앱에 서명한 인증서(맨 앞 인증서)의 SHA-1을 돌려준다. 못 읽으면 None.

    `security find-identity`가 보여 주는 해시와 같은 값이라 `codesign --sign`에 그대로 쓸 수 있다.
    """
    tmp = Path(tempfile.mkdtemp())
    try:
        subprocess.run(["codesign", "-d", f"--extract-certificates={tmp}/cert", str(app_path)],
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        leaf = tmp / "cert0"
        if not leaf.exists():
            return None
        return hashlib.sha1(leaf.read_bytes()).hexdigest().upper()
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


def embed_autoid(app_path, dylib):
    """AutoID dylib을 앱의 Frameworks/에 넣고 앱과 같은 인증서·권한으로 다시 서명한다."""
    r = run(["codesign", "-dvvv", str(app_path)], check=False)
    identity = next((l.split("=", 1)[1] for l in (r.stdout or "").splitlines() if l.startswith("Authority=")), None)
    if not identity:
        fail(f"{app_path.name}의 서명 인증서를 읽지 못했습니다.", "Xcode에서 이 앱을 기기로 한 번 실행해 서명을 확인하세요")
    # 키체인에 같은 이름의 인증서가 둘 이상이면 이름으로는 "ambiguous"로 실패한다.
    # 앱에 실제로 서명한 인증서의 SHA-1으로 지정하면 어느 것인지 정확히 고를 수 있다.
    identity = signing_certificate_sha1(app_path) or identity
    ent = Path(tempfile.mkstemp(suffix=".plist")[1])
    try:
        # stdout만 (stderr의 "Executable=…" 줄이 섞이면 plist가 깨진다)
        ent.write_bytes(subprocess.run(["codesign", "-d", "--entitlements", "-", "--xml", str(app_path)],
                                       stdout=subprocess.PIPE, stderr=subprocess.DEVNULL).stdout or b"")
        fw = app_path / "Frameworks"
        fw.mkdir(exist_ok=True)
        shutil.copy2(dylib, fw / "QAAutoID.dylib")
        run(["codesign", "--force", "--sign", identity, str(fw / "QAAutoID.dylib")])
        sign = ["codesign", "--force", "--sign", identity, "--generate-entitlement-der"]
        if ent.stat().st_size > 0:
            sign += ["--entitlements", str(ent)]
        run(sign + [str(app_path)])
    finally:
        ent.unlink(missing_ok=True)


def device_install(ws, app_path):
    run(["xcrun", "devicectl", "device", "install", "app", "--device", ws.device["id"], str(app_path)])


def device_app_installed(ws):
    r = run(["xcrun", "devicectl", "device", "info", "apps", "--device", ws.device["id"],
             "--bundle-id", ws.bundle_id], check=False)
    return r.returncode == 0 and ws.bundle_id in (r.stdout or "")


def device_app_pid(ws):
    """기기에서 실행 중인 대상 앱의 PID (앱 설치 경로로 찾는다 — 이름이 같은 다른 앱과 구분)."""
    def devicectl_json(*cmd):
        out = Path(tempfile.mkstemp(suffix=".json")[1])
        try:
            run(["xcrun", "devicectl", "device", "info", *cmd, "--device", ws.device["id"],
                 "--json-output", str(out)], check=False)
            return json.loads(out.read_text() or "{}").get("result") or {}
        except (OSError, ValueError):
            return {}
        finally:
            out.unlink(missing_ok=True)
    apps = devicectl_json("apps", "--bundle-id", ws.bundle_id).get("apps") or []
    url = (apps[0].get("url") if apps else "") or ""
    prefix = url.replace("file://", "").rstrip("/").replace("/private/var/", "/var/")
    if not prefix:
        return None
    for p in devicectl_json("processes").get("runningProcesses") or []:
        exe = (p.get("executable") or "").replace("file://", "").replace("/private/var/", "/var/")
        if exe.startswith(prefix + "/"):
            return p.get("processIdentifier")
    return None


def ensure_device_runner(team):
    """시나리오 실행기를 실기기용으로 서명해서 빌드한다 (도구·팀이 바뀌었을 때만)."""
    build = BUILD_DIR / f"scenario-runner-device-{team}"
    h = hashlib.sha1(team.encode())
    for base in (KIT_DIR / "Sources" / "QAKit", KIT_DIR / "ScenarioRunner"):
        for f in sorted(base.rglob("*")):
            if f.is_file() and ".xcodeproj" not in str(f):
                h.update(str(f.relative_to(KIT_DIR)).encode())
                h.update(f.read_bytes())
    h.update(run(["xcodebuild", "-version"], check=False).stdout.encode())
    stamp = build / ".stamp"
    found = list((build / "Build" / "Products").glob("*iphoneos*.xctestrun"))
    if found and stamp.exists() and stamp.read_text() == h.hexdigest():
        return found[0]
    info("시나리오 실행기 빌드 중 (실기기용, 도구가 바뀌었을 때 한 번)...")
    runner = scenario_runner_src()
    run(["xcodegen", "generate", "--quiet", "--spec", str(runner / "project.yml"), "--project", str(runner)])
    r = run(["xcodebuild", "build-for-testing", "-project", str(runner / "QAScenarioRunner.xcodeproj"), "-scheme", "ScenarioTests",
             "-destination", "generic/platform=iOS", "-derivedDataPath", str(build),
             "CODE_SIGNING_ALLOWED=YES", "CODE_SIGN_STYLE=Automatic", f"DEVELOPMENT_TEAM={team}",
             "-allowProvisioningUpdates"], check=False)
    if r.returncode != 0:
        errors = [l for l in (r.stdout or "").splitlines() if "error:" in l]
        fail("시나리오 실행기 빌드 실패 (실기기)", "\n   ".join(dict.fromkeys(errors[:10])))
    stamp.write_text(h.hexdigest())
    return list((build / "Build" / "Products").glob("*iphoneos*.xctestrun"))[0]


def device_file_path(name):
    """실기기 첨부 이름 → 결과 폴더 기준 경로. qakit 첨부가 아니면 None.
    새 형식: qakit-file-<경로 16진수>. 예전 형식: qakit-file:<경로>, 그리고 xcresulttool이 ':'·'/'를 지운 qakit-filedumps<이름>."""
    name = re.sub(r"_\d+_[0-9A-F-]{36}(\.\w+)?$", "", name)   # xcresult가 붙인 꼬리 제거
    if name.endswith(".txt"):
        name = name[:-4]
    m = re.fullmatch(r"qakit-file-([0-9a-f]+)", name)
    if m:
        try:
            rel = bytes.fromhex(m.group(1)).decode("utf-8")
        except ValueError:
            return None
    elif name.startswith("qakit-file:"):
        rel = name[len("qakit-file:"):]
    elif name.startswith("qakit-filedumps"):
        rel = "dumps/" + name[len("qakit-filedumps"):]
    elif name == "qakit-fileui-dump":
        rel = "ui-dump.txt"
    else:
        return None
    return rel if rel.endswith(".txt") else rel + ".txt"


def extract_device_files(ws, xcresult, run_dir):
    """실기기 실행기가 첨부로 남긴 파일(qakit-file-<경로 16진수>)을 결과 폴더로 꺼낸다 (덤프 등)."""
    dest = Path(tempfile.mkdtemp())
    try:
        r = run(["xcrun", "xcresulttool", "export", "attachments", "--path", str(xcresult),
                 "--output-path", str(dest)], check=False)
        manifest = dest / "manifest.json"
        if r.returncode != 0 or not manifest.exists():
            return
        mask = masker(ws.secrets())
        for entry in json.loads(manifest.read_text()):
            for a in entry.get("attachments", []):
                rel = device_file_path(a.get("suggestedHumanReadableName", ""))
                if not rel:
                    continue
                if Path(rel).is_absolute() or ".." in Path(rel).parts:
                    continue
                for target in (ws.results_dir / rel, run_dir / rel):
                    target.parent.mkdir(parents=True, exist_ok=True)
                    target.write_text(mask((dest / a["exportedFileName"]).read_text(encoding="utf-8", errors="replace")),
                                      encoding="utf-8")
    finally:
        shutil.rmtree(dest, ignore_errors=True)




