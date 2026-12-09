"""--slim을 ui · MCP · doctor로 넘기기 (docs/02_sim-slim R6, R8). 시뮬레이터·서버 없이 돈다."""
import io
import json
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from helpers import load_qakit
from test_slim import STOCK, FakeSim, SlimBase

q = load_qakit()


class ChildArgs(SlimBase):
    """R6: qakit이 띄우는 qakit 하위 명령·MCP 설정에 --slim이 붙는다 (작업공간 바꾸기는 빼고)."""

    def test_helper(self):
        self.assertEqual(q.qakit_child_args(self.workspace()), ["--slim"])
        self.assertEqual(q.qakit_child_args(self.workspace(slim=False)), ["--no-slim"])   # 기본이 슬림이라 끈 것을 넘긴다
        q.BUILD_MODE = "release"
        self.addCleanup(setattr, q, "BUILD_MODE", None)
        ws = self.workspace("name: demo\napp:\n  bundleId: com.example.demo\n  release:\n    bundleId: com.example.demo\n"
                            "simulator: iPhone 17\n")
        self.assertEqual(q.qakit_child_args(ws), ["--build", "release", "--slim"])

    def test_ai_mcp_config(self):
        ws = self.workspace()
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        q.ai_command("claude", ws, Path(d.name), "확인", 5)
        cfg = json.loads((Path(d.name) / "mcp.json").read_text(encoding="utf-8"))
        self.assertEqual(cfg["mcpServers"]["qakit"]["args"], ["-w", str(ws.root), "--slim", "mcp"])

    def test_mcp_install(self):
        ws = self.workspace()
        with mock.patch("sys.stdout"):
            q.mcp_install(ws, mock.Mock(claude=True, codex=False))
        cfg = json.loads((ws.root / ".mcp.json").read_text(encoding="utf-8"))
        self.assertEqual(cfg["mcpServers"]["qakit"]["args"], ["-w", str(ws.root), "--slim", "mcp"])

    def test_mcp_runs_qakit_with_slim(self):
        session = q.McpSession(self.workspace())
        seen = []

        def fake_run(cmd, **kw):
            seen.append(cmd)
            return subprocess.CompletedProcess(cmd, 0, stdout="", stderr="")
        with mock.patch.object(q.subprocess, "run", side_effect=fake_run):
            session.qakit("do", "screen")
        self.assertIn("--slim", seen[0])
        self.assertLess(seen[0].index("--slim"), seen[0].index("do"))

    def test_workspace_switch_does_not_pass_slim(self):
        q.SLIM_ARG = True
        (Path.home() / ".qakit").mkdir(parents=True, exist_ok=True)
        seen = []

        def fake_popen(cmd, **kw):
            seen.append(cmd)
            raise RuntimeError("여기서 멈춤")
        with mock.patch.object(q, "_read_json", return_value={}), \
                mock.patch.object(q.subprocess, "Popen", side_effect=fake_popen):
            with self.assertRaises(RuntimeError):
                q.ui_server_for("/tmp/다른-작업공간", "debug")
        self.assertNotIn("--slim", seen[0])


class McpUdid(SlimBase):
    """R6 · D-11: MCP는 시작 때 슬림 시뮬레이터를 만들지 않고, 못 찾으면 다음 호출에서 다시 찾는다."""

    def test_slim_retries(self):
        session = q.McpSession(self.workspace())
        found = mock.Mock(side_effect=[(None, None), ("SLIM-UDID", "Booted")])
        with mock.patch.object(q, "simulator_udid", found), \
                mock.patch.object(q, "simulator_info", side_effect=FileNotFoundError("xcrun")):   # 맥이 아니어도 다시 찾는다
            self.assertIsNone(session.udid)
            self.assertEqual(session.udid, "SLIM-UDID")
        self.assertEqual(found.call_count, 2)

    def test_stock_remembers(self):
        session = q.McpSession(self.workspace(slim=False))
        found = mock.Mock(return_value=(None, None))
        with mock.patch.object(q, "simulator_udid", found):
            self.assertIsNone(session.udid)
            self.assertIsNone(session.udid)
        self.assertEqual(found.call_count, 1, "기본 시뮬레이터는 지금처럼 한 번만 찾는다")


class Doctor(SlimBase):
    """R8: doctor --slim은 SimSlim 설치와 슬림 시뮬레이터 상태를 보여 준다."""

    def doctor(self, sim, ws, which="/opt/homebrew/bin/simslim"):
        rows, out = [], io.StringIO()

        def check(cond, good, bad, hint=None):
            rows.append((bool(cond), good if cond else bad, hint))
        with mock.patch.object(q, "run", side_effect=sim.run), mock.patch.object(q.shutil, "which", return_value=which), \
                mock.patch("sys.stdout", out):
            udid = q.doctor_simulator(ws, check, mock.Mock(), 5)
        return udid, rows, out.getvalue()

    def test_not_created_yet(self):
        udid, rows, out = self.doctor(FakeSim(), self.workspace())
        self.assertIsNone(udid)
        self.assertTrue(all(ok for ok, _, _ in rows), rows)
        self.assertIn("첫 실행 때 만들어요", out)

    def test_ready(self):
        sim = FakeSim()
        sim.add("iPhone 17 (qakit slim)", "CCCCCCCC-0000-0000-0000-000000000001", state="Booted")
        udid, rows, out = self.doctor(sim, self.workspace())
        self.assertEqual(udid, "CCCCCCCC-0000-0000-0000-000000000001")
        self.assertTrue(all(ok for ok, _, _ in rows), rows)
        self.assertTrue(any("iPhone 17 (qakit slim)" in text for _, text, _ in rows), rows)
        self.assertNotIn("런타임", out)

    def test_runtime_differs(self):
        sim = FakeSim()
        sim.add("iPhone 17 (qakit slim)", "CCCCCCCC-0000-0000-0000-000000000001",
                runtime="com.apple.CoreSimulator.SimRuntime.iOS-18-5")
        _, _, out = self.doctor(sim, self.workspace())
        self.assertIn("런타임", out)
        self.assertIn("xcrun simctl delete", out)

    def test_simslim_missing(self):
        _, rows, _ = self.doctor(FakeSim(), self.workspace(), which=None)
        failed = [r for r in rows if not r[0]]
        self.assertEqual(len(failed), 1, rows)
        self.assertIn("brew install mobai-app/tap/simslim", failed[0][2])

    def test_stock_unchanged(self):
        udid, rows, out = self.doctor(FakeSim(), self.workspace(slim=False))
        self.assertEqual(udid, STOCK)
        self.assertEqual(rows, [(True, "시뮬레이터: iPhone 17 (Shutdown)", "xcrun simctl list devices available")])
        self.assertNotIn("SimSlim", out)

    def test_stock_missing_unchanged(self):
        ws = self.workspace("name: demo\napp:\n  bundleId: com.example.demo\nsimulator: iPhone 99\n", slim=False)
        udid, rows, _ = self.doctor(FakeSim(), ws)
        self.assertIsNone(udid)
        self.assertEqual(rows, [(False, "시뮬레이터 'iPhone 99' 없음", "xcrun simctl list devices available")])


if __name__ == "__main__":
    unittest.main()
