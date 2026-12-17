"""골든 기록용: 파이썬 qakit이 인자와 qakit.yml을 어떻게 읽는지 JSON으로 낸다 (Rust 이식 비교, 10단계에서 지움).

  py_dump.py parse <qakit 인자...>       argparse 결과(Namespace)를 JSON으로. 명령은 실행하지 않는다
  py_dump.py workspace [<작업공간>]      _find_workspace 결과(Workspace 필드)를 JSON으로. 빌드 종류는 QAKIT_DUMP_BUILD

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


if __name__ == "__main__":
    mode, rest = sys.argv[1], sys.argv[2:]
    if mode == "parse":
        dump_parse(rest)
    elif mode == "workspace":
        dump_workspace(rest[0] if rest else None)
    else:
        sys.exit(f"모르는 모드: {mode}")
