"""iOS 시뮬레이터는 슬림이 기본이고 --no-slim으로 끈다. 슬림을 못 쓰면(simslim 없음 · iOS 18.5 미만)
--slim을 직접 줬을 때만 멈추고, 기본일 때는 기본 시뮬레이터로 실행한다. 시뮬레이터 없이 돈다."""
import io
import sys
import unittest
from unittest import mock

from helpers import load_qakit, make_workspace
from test_slim import STOCK, FakeSim, SlimBase

q = load_qakit()
SIMSLIM = "/opt/homebrew/bin/simslim"
ANDROID = "name: demo\nplatform: android\napp:\n  packageName: com.example.demo\n"


class DefaultBase(SlimBase):
    def default_ws(self, yml=None, which=SIMSLIM):
        """--slim · --no-slim 없이 연 작업공간"""
        tmp, root = make_workspace()
        self.addCleanup(tmp.cleanup)
        if yml:
            (root / "qakit.yml").write_text(yml, encoding="utf-8")
        q.SLIM_ARG = None
        with mock.patch.object(q.shutil, "which", return_value=which):
            return q.find_workspace(str(root))


class Option(DefaultBase):
    def parse(self, *argv):
        with mock.patch.object(q, "cmd_history") as cmd, mock.patch.object(sys, "argv", ["qakit", *argv]):
            q.main()
        cmd.assert_called_once()
        return q.SLIM_ARG

    def test_absent_is_default(self):
        self.assertIsNone(self.parse("history"))

    def test_no_slim_before_and_after(self):
        self.assertIs(self.parse("--no-slim", "history"), False)
        self.assertIs(self.parse("history", "--no-slim"), False)

    def test_slim_still_explicit(self):
        self.assertIs(self.parse("history", "--slim"), True)


class Workspace(DefaultBase):
    def test_ios_default_is_slim(self):
        ws = self.default_ws()
        self.assertTrue(ws.slim)
        self.assertFalse(ws.slim_explicit)
        self.assertEqual(ws.simulator, "iPhone 17 (qakit slim)")
        self.assertEqual(ws.state_name, "installed-slim")

    def test_no_slim(self):
        ws = self.workspace(slim=False)
        self.assertFalse(ws.slim)
        self.assertEqual(ws.simulator, "iPhone 17")

    def test_without_simslim_uses_stock(self):
        ws = self.default_ws(which=None)
        self.assertFalse(ws.slim)
        self.assertEqual(ws.simulator, "iPhone 17")
        self.assertEqual(ws.state_name, "installed")

    def test_android_default_is_not_slim(self):
        ws = self.default_ws(ANDROID)
        self.assertFalse(ws.slim)

    def test_device_default_is_not_slim(self):
        q.DEVICE_ARG = "last"
        with mock.patch.object(q, "choose_device", return_value=None):
            ws = self.default_ws()
        self.assertFalse(ws.slim)
        self.assertEqual(ws.simulator, "iPhone 17")


class Fallback(DefaultBase):
    def boot(self, sim, ws, which=SIMSLIM):
        out = io.StringIO()
        with mock.patch.object(q, "run", side_effect=sim.run), mock.patch.object(q.shutil, "which", return_value=which), \
                mock.patch("sys.stdout", out):
            udid = q._ensure_booted(ws)
        return udid, out.getvalue()

    def test_default_creates_slim(self):
        sim = FakeSim()
        udid, _ = self.boot(sim, self.default_ws())
        self.assertEqual(sim.find(udid)["name"], "iPhone 17 (qakit slim)")

    def test_old_runtime_falls_back(self):
        sim = FakeSim(runtime="com.apple.CoreSimulator.SimRuntime.iOS-18-3")
        ws = self.default_ws()
        udid, out = self.boot(sim, ws)
        self.assertEqual(udid, STOCK)
        self.assertFalse(ws.slim)
        self.assertEqual((ws.simulator, ws.state_name), ("iPhone 17", "installed"))
        self.assertEqual(sim.ran("xcrun", "simctl", "create"), [])
        self.assertIn("기본 시뮬레이터로 실행합니다", out)
        self.assertEqual(q.qakit_child_args(ws), ["--no-slim"], "하위 명령도 기본 시뮬레이터를 쓴다")

    def test_simslim_gone_falls_back(self):
        sim = FakeSim()
        ws = self.default_ws()
        udid, out = self.boot(sim, ws, which=None)
        self.assertEqual(udid, STOCK)
        self.assertIn("brew install mobai-app/tap/simslim", out)
        self.assertEqual(sim.ran("simslim"), [])

    def test_explicit_still_stops(self):
        sim = FakeSim(runtime="com.apple.CoreSimulator.SimRuntime.iOS-18-3")
        ws = self.workspace()
        with mock.patch.object(q, "run", side_effect=sim.run), \
                mock.patch.object(q.shutil, "which", return_value=SIMSLIM), mock.patch("sys.stdout"):
            self.assertEqual(self.exit_code(q._ensure_booted, ws), 1)


class ChildArgs(DefaultBase):
    def test_default_passes_nothing(self):
        self.assertEqual(q.qakit_child_args(self.default_ws()), [])

    def test_explicit_passes_slim(self):
        self.assertEqual(q.qakit_child_args(self.workspace()), ["--slim"])

    def test_android_passes_nothing(self):
        self.assertEqual(q.qakit_child_args(self.default_ws(ANDROID)), [])


class McpOldRuntime(DefaultBase):
    def test_mcp_finds_stock_when_runtime_old(self):
        sim = FakeSim(runtime="com.apple.CoreSimulator.SimRuntime.iOS-18-3")
        session = q.McpSession(self.default_ws())
        with mock.patch.object(q, "run", side_effect=sim.run):
            self.assertEqual(session.udid, STOCK)
        self.assertFalse(session.ws.slim)


class Doctor(DefaultBase):
    def doctor(self, sim, ws, which=SIMSLIM):
        rows, out = [], io.StringIO()

        def check(cond, good, bad, hint=None):
            rows.append((bool(cond), good if cond else bad, hint))
        with mock.patch.object(q, "run", side_effect=sim.run), mock.patch.object(q.shutil, "which", return_value=which), \
                mock.patch("sys.stdout", out):
            udid = q.doctor_simulator(ws, check, mock.Mock(), 5)
        return udid, rows, out.getvalue()

    def test_without_simslim_warns_not_fails(self):
        udid, rows, out = self.doctor(FakeSim(), self.default_ws(which=None), which=None)
        self.assertEqual(udid, STOCK)
        self.assertTrue(all(ok for ok, _, _ in rows), rows)
        self.assertIn("brew install mobai-app/tap/simslim", out)

    def test_no_slim_does_not_warn(self):
        _, _, out = self.doctor(FakeSim(), self.workspace(slim=False), which=None)
        self.assertNotIn("SimSlim", out)

    def test_old_runtime_uses_stock(self):
        sim = FakeSim(runtime="com.apple.CoreSimulator.SimRuntime.iOS-18-3")
        udid, rows, out = self.doctor(sim, self.default_ws())
        self.assertEqual(udid, STOCK)
        self.assertTrue(all(ok for ok, _, _ in rows), rows)
        self.assertIn("18.5", out)


if __name__ == "__main__":
    unittest.main()
