"""--slim: SimSlim으로 백그라운드 서비스를 끈 슬림 전용 시뮬레이터 (docs/02_sim-slim R1~R5, R7).
시뮬레이터 없이 돈다 — xcrun simctl·simslim을 가짜 run()으로 바꾸고, 그 안의 기기 목록만 고친다."""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from helpers import load_qakit, make_workspace

q = load_qakit()

STOCK = "AAAAAAAA-0000-0000-0000-000000000001"
DEVICE_TYPE = "com.apple.CoreSimulator.SimDeviceType.iPhone-17"
RUNTIME = "com.apple.CoreSimulator.SimRuntime.iOS-26-5"


class FakeSim:
    """xcrun simctl list·create·rename·delete·boot·bootstatus와 simslim on을 흉내 낸다. 부른 명령은 calls에 남는다."""

    def __init__(self, runtime=RUNTIME, slim_ok=True, booted_after_on=True):
        self.devices = {runtime: [{"udid": STOCK, "name": "iPhone 17", "state": "Shutdown",
                                   "deviceTypeIdentifier": DEVICE_TYPE, "isAvailable": True}]}
        self.runtime = runtime
        self.slim_ok = slim_ok
        self.booted_after_on = booted_after_on
        self.calls = []
        self.created = 0

    def add(self, name, udid, state="Shutdown", runtime=None):
        self.devices.setdefault(runtime or self.runtime, []).append(
            {"udid": udid, "name": name, "state": state, "deviceTypeIdentifier": DEVICE_TYPE, "isAvailable": True})

    def find(self, udid):
        for devs in self.devices.values():
            for d in devs:
                if d["udid"] == udid:
                    return d
        return None

    def names(self):
        return [d["name"] for devs in self.devices.values() for d in devs]

    def run(self, cmd, check=True, capture=True, cwd=None, env=None, timeout=None):
        cmd = [str(c) for c in cmd]
        self.calls.append(cmd)
        out, code = "", 0
        if cmd[:3] == ["xcrun", "simctl", "list"]:
            out = json.dumps({"devices": self.devices})
        elif cmd[:3] == ["xcrun", "simctl", "create"]:
            self.created += 1
            udid = f"BBBBBBBB-0000-0000-0000-{self.created:012d}"
            self.devices.setdefault(cmd[5], []).append(
                {"udid": udid, "name": cmd[3], "state": "Shutdown", "deviceTypeIdentifier": cmd[4], "isAvailable": True})
            out = udid + "\n"
        elif cmd[:3] == ["xcrun", "simctl", "rename"]:
            self.find(cmd[3])["name"] = cmd[4]
        elif cmd[:3] == ["xcrun", "simctl", "delete"]:
            for devs in self.devices.values():
                devs[:] = [d for d in devs if d["udid"] != cmd[3]]
        elif cmd[:3] == ["xcrun", "simctl", "boot"]:
            self.find(cmd[3])["state"] = "Booted"
        elif cmd[:3] == ["xcrun", "simctl", "bootstatus"]:
            pass
        elif cmd[:2] == ["simslim", "on"]:
            if self.slim_ok:
                if self.booted_after_on:
                    self.find(cmd[2])["state"] = "Booted"
            else:
                out, code = "simslim: boot timed out", 1
        else:
            raise AssertionError(f"모르는 명령: {cmd}")
        result = subprocess.CompletedProcess(cmd, code, stdout=out)
        if check and code != 0:
            q.fail(f"명령 실패 ({code}): {' '.join(cmd[:4])} ...\n{out}")
        return result

    def touched_stock(self):
        return [c for c in self.calls if STOCK in c]

    def ran(self, *prefix):
        return [c for c in self.calls if c[:len(prefix)] == list(prefix)]


class SlimBase(unittest.TestCase):
    def setUp(self):
        self.saved = {k: getattr(q, k) for k in ("SLIM_ARG", "DEVICE_ARG", "FAIL_CODE")}
        self.saved_booted = dict(q.BOOTED)
        q.SLIM_ARG, q.DEVICE_ARG, q.FAIL_CODE = False, None, 1
        q.BOOTED.clear()
        home = tempfile.TemporaryDirectory()   # 잠금 파일(~/.qakit/locks)을 진짜 홈에 만들지 않게
        self.addCleanup(home.cleanup)
        patcher = mock.patch.dict(os.environ, {"HOME": home.name})
        patcher.start()
        self.addCleanup(patcher.stop)

    def tearDown(self):
        for k, v in self.saved.items():
            setattr(q, k, v)
        q.BOOTED.clear()
        q.BOOTED.update(self.saved_booted)

    def workspace(self, yml=None, slim=True):
        tmp, root = make_workspace()
        self.addCleanup(tmp.cleanup)
        if yml:
            (root / "qakit.yml").write_text(yml, encoding="utf-8")
        q.SLIM_ARG = slim
        return q.find_workspace(str(root))

    def exit_code(self, fn, *args):
        with self.assertRaises(SystemExit) as cm, mock.patch("sys.stderr"):
            fn(*args)
        return cm.exception.code


class Option(SlimBase):
    """R1: --slim은 명령 앞뒤 어디에 써도 받고, 안 쓰면 꺼져 있다."""

    def parse(self, *argv):
        with mock.patch.object(q, "cmd_history") as cmd, mock.patch.object(sys, "argv", ["qakit", *argv]):
            q.main()
        cmd.assert_called_once()
        return q.SLIM_ARG

    def test_before_command(self):
        self.assertTrue(self.parse("--slim", "history"))

    def test_after_command(self):
        self.assertTrue(self.parse("history", "--slim"))

    def test_absent(self):
        self.assertFalse(self.parse("history"))


class Workspace(SlimBase):
    """R1 · R5 · R7: 작업공간의 시뮬레이터 이름과 설치 기록 이름이 바뀌고, 맞지 않는 조합은 기기 목록을 띄우기 전에 멈춘다."""

    def test_names(self):
        with mock.patch.object(q, "run", side_effect=AssertionError("이름만 바꿀 때는 simctl을 부르지 않는다")):
            ws = self.workspace()
        self.assertTrue(ws.slim)
        self.assertEqual(ws.stock_simulator, "iPhone 17")
        self.assertEqual(ws.simulator, "iPhone 17 (qakit slim)")
        self.assertEqual(ws.state_name, "installed-slim")

    def test_without_option(self):
        ws = self.workspace(slim=False)
        self.assertFalse(ws.slim)
        self.assertEqual(ws.simulator, "iPhone 17")
        self.assertEqual(ws.state_name, "installed")

    def test_udid_in_config_uses_device_name(self):
        sim = FakeSim()
        yml = f"name: demo\napp:\n  bundleId: com.example.demo\nsimulator: {STOCK}\n"
        with mock.patch.object(q, "run", side_effect=sim.run):
            ws = self.workspace(yml)
        self.assertEqual(ws.simulator, "iPhone 17 (qakit slim)")

    def test_android_stops(self):
        tmp, root = make_workspace()
        self.addCleanup(tmp.cleanup)
        (root / "qakit.yml").write_text("name: demo\nplatform: android\napp:\n  packageName: com.example.demo\n",
                                        encoding="utf-8")
        q.SLIM_ARG = True
        self.assertEqual(self.exit_code(q.find_workspace, str(root)), 1)

    def test_device_stops_before_choosing(self):
        tmp, root = make_workspace()
        self.addCleanup(tmp.cleanup)
        q.SLIM_ARG, q.DEVICE_ARG = True, "select"
        with mock.patch.object(q, "choose_device", side_effect=AssertionError("기기 목록을 띄우면 안 된다")):
            self.assertEqual(self.exit_code(q.find_workspace, str(root)), 1)


class Create(SlimBase):
    """R2 · R3 · R5 · R7: 슬림 시뮬레이터 만들기와 다시 쓰기."""

    def boot(self, sim, which="/opt/homebrew/bin/simslim", ws=None):
        ws = ws or self.workspace()
        with mock.patch.object(q, "run", side_effect=sim.run), \
                mock.patch.object(q.shutil, "which", return_value=which), mock.patch("sys.stdout"):
            return ws, q._ensure_booted(ws)

    def test_creates_then_applies_then_renames(self):
        sim = FakeSim()
        ws = self.workspace()
        ws.state_dir.mkdir(exist_ok=True)
        (ws.state_dir / "installed-slim.json").write_text("{}")
        (ws.state_dir / "installed-release-slim.json").write_text("{}")
        (ws.state_dir / "installed.json").write_text("{}")
        _, udid = self.boot(sim, ws=ws)
        order = [c[:3] for c in sim.calls if c[:3] in (["xcrun", "simctl", "create"], ["simslim", "on", udid],
                                                      ["xcrun", "simctl", "rename"])]
        self.assertEqual(order, [["xcrun", "simctl", "create"], ["simslim", "on", udid], ["xcrun", "simctl", "rename"]])
        create = sim.ran("xcrun", "simctl", "create")[0]
        self.assertEqual(create[3], "iPhone 17 (qakit slim 만드는 중)")
        self.assertEqual(create[4:], [DEVICE_TYPE, RUNTIME])
        self.assertEqual(sim.find(udid)["name"], "iPhone 17 (qakit slim)")
        self.assertEqual(sim.touched_stock(), [], "기본 시뮬레이터는 부팅·변경하지 않는다")
        self.assertFalse((ws.state_dir / "installed-slim.json").exists(), "새 슬림 시뮬레이터에는 앱이 없다")
        self.assertFalse((ws.state_dir / "installed-release-slim.json").exists())
        self.assertTrue((ws.state_dir / "installed.json").exists(), "기본 시뮬레이터 설치 기록은 그대로")

    def test_reads_state_again_after_creating(self):
        sim = FakeSim(booted_after_on=True)
        _, udid = self.boot(sim)
        self.assertEqual(sim.ran("xcrun", "simctl", "boot"), [], "simslim on이 켜 둔 기기는 다시 부팅하지 않는다")
        sim = FakeSim(booted_after_on=False)
        _, udid = self.boot(sim)
        self.assertEqual(sim.ran("xcrun", "simctl", "boot"), [["xcrun", "simctl", "boot", udid]])

    def test_reuses_existing(self):
        sim = FakeSim()
        sim.add("iPhone 17 (qakit slim)", "CCCCCCCC-0000-0000-0000-000000000001")
        _, udid = self.boot(sim)
        self.assertEqual(udid, "CCCCCCCC-0000-0000-0000-000000000001")
        self.assertEqual(sim.ran("xcrun", "simctl", "create"), [])
        self.assertEqual(sim.ran("simslim"), [])

    def test_removes_leftover_temp(self):
        sim = FakeSim()
        sim.add("iPhone 17 (qakit slim 만드는 중)", "DDDDDDDD-0000-0000-0000-000000000001")
        _, udid = self.boot(sim)
        self.assertIn(["xcrun", "simctl", "delete", "DDDDDDDD-0000-0000-0000-000000000001"], sim.calls)
        self.assertNotIn("iPhone 17 (qakit slim 만드는 중)", sim.names())
        self.assertEqual(sim.find(udid)["name"], "iPhone 17 (qakit slim)")

    def test_simslim_missing(self):
        sim = FakeSim()
        ws = self.workspace()
        with mock.patch.object(q, "run", side_effect=sim.run), mock.patch.object(q.shutil, "which", return_value=None):
            self.assertEqual(self.exit_code(q._ensure_booted, ws), 1)
        self.assertEqual(sim.ran("xcrun", "simctl", "create"), [])

    def test_old_runtime(self):
        sim = FakeSim(runtime="com.apple.CoreSimulator.SimRuntime.iOS-18-3")
        ws = self.workspace()
        with mock.patch.object(q, "run", side_effect=sim.run), \
                mock.patch.object(q.shutil, "which", return_value="/opt/homebrew/bin/simslim"):
            self.assertEqual(self.exit_code(q._ensure_booted, ws), 1)
        self.assertEqual(sim.ran("xcrun", "simctl", "create"), [])

    def test_simslim_failure_deletes(self):
        sim = FakeSim(slim_ok=False)
        ws = self.workspace()
        with mock.patch.object(q, "run", side_effect=sim.run), \
                mock.patch.object(q.shutil, "which", return_value="/opt/homebrew/bin/simslim"), mock.patch("sys.stdout"):
            self.assertEqual(self.exit_code(q._ensure_booted, ws), 1)
        created = sim.ran("xcrun", "simctl", "create")
        self.assertEqual(len(created), 1)
        self.assertEqual(len(sim.ran("xcrun", "simctl", "delete")), 1)
        self.assertEqual(sim.ran("xcrun", "simctl", "rename"), [])
        self.assertEqual(sim.names(), ["iPhone 17"], "슬림 시뮬레이터가 남지 않는다")


class Stock(SlimBase):
    """R4: --slim이 없으면 지금과 같다 — simslim을 부르지 않는다."""

    def test_stock_boot(self):
        sim = FakeSim()
        ws = self.workspace(slim=False)
        which = mock.Mock(side_effect=AssertionError("simslim을 찾으면 안 된다"))
        with mock.patch.object(q, "run", side_effect=sim.run), mock.patch.object(q.shutil, "which", which), \
                mock.patch("sys.stdout"):
            udid = q._ensure_booted(ws)
        self.assertEqual(udid, STOCK)
        self.assertEqual(sim.ran("simslim"), [])
        self.assertEqual(sim.ran("xcrun", "simctl", "create"), [])

    def test_missing_stock_fails_like_before(self):
        sim = FakeSim()
        ws = self.workspace("name: demo\napp:\n  bundleId: com.example.demo\nsimulator: iPhone 99\n", slim=False)
        with mock.patch.object(q, "run", side_effect=sim.run):
            self.assertEqual(self.exit_code(q._ensure_booted, ws), 1)
        self.assertEqual(sim.ran("xcrun", "simctl", "create"), [])


if __name__ == "__main__":
    unittest.main()
