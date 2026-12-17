"""골든 기록용: 파이썬 qakit이 인자와 qakit.yml을 어떻게 읽는지 JSON으로 낸다 (Rust 이식 비교, 10단계에서 지움).

  py_dump.py parse <qakit 인자...>       argparse 결과(Namespace)를 JSON으로. 명령은 실행하지 않는다
  py_dump.py workspace [<작업공간>]      _find_workspace 결과(Workspace 필드)를 JSON으로. 빌드 종류는 QAKIT_DUMP_BUILD
  py_dump.py call <함수> <인자...>       qakit 함수 하나를 불러 결과를 JSON으로 (3단계: 기기 · 슬림 · 도구 모듈 · 안드로이드).
                                         --slim/--no-slim/--device/--secrets는 QAKIT_DUMP_SLIM(1|0)·QAKIT_DUMP_DEVICE·
                                         QAKIT_DUMP_SECRETS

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


def set_globals(q):
    q.BUILD_MODE = os.environ.get("QAKIT_DUMP_BUILD") or None
    slim = os.environ.get("QAKIT_DUMP_SLIM")
    q.SLIM_ARG = None if not slim else slim == "1"
    q.DEVICE_ARG = os.environ.get("QAKIT_DUMP_DEVICE") or None
    q.SECRETS_OVERRIDE = os.environ.get("QAKIT_DUMP_SECRETS") or None


def out(value):
    print(json.dumps(to_json(value), ensure_ascii=False, indent=1))


def call(name, args):
    q = load_qakit()
    set_globals(q)
    st, gi, rd = q.scenario_tools, q.gen_ids, q.qa_readme
    if name == "select":
        ws = q.find_workspace(args[0] if args else None)
        out({k: getattr(ws, k) for k in ("simulator", "slim", "slim_explicit", "stock_simulator", "state_name", "device",
                                         "secrets_path")})
    elif name == "boot":
        ws = q.find_workspace(args[0] if args else None)
        udid = q.ensure_booted(ws)
        files = sorted(p.name for p in ws.state_dir.iterdir()) if ws.state_dir.exists() else []
        out({"udid": udid, "simulator": ws.simulator, "slim": ws.slim, "state_name": ws.state_name, "state_files": files})
    elif name == "lock":
        ws = q.find_workspace(None)
        with q.sim_lock(ws, "golden") as udid:
            holder = (Path.home() / ".qakit" / "locks" / f"{udid}.lock").read_text()
            busy = q.device_busy(udid)
        out({"udid": udid, "holder": holder.split(" · ")[1:3], "busy": busy.split(" · ")[1:3] if busy else None,
             "after": q.device_busy(udid)})
    elif name == "devices":
        out(q.list_devices())
    elif name == "device_file_path":
        out([q.device_file_path(a) for a in args])
    elif name == "app_installed":
        out(q.app_installed(args[0], args[1]))
    elif name == "yaml_all":
        result = {}
        for f in sorted(Path(args[0]).iterdir()):
            try:
                result[f.name] = st.parse_yaml(f.read_text(encoding="utf-8"))
            except st.YamlError as e:
                result[f.name] = {"error": str(e)}
        print(st.to_json(result))
    elif name == "scenario_load":
        try:
            print(st.to_json(st.load_scenario(args[0], Path(args[1]))))
        except st.YamlError as e:
            print(json.dumps({"error": str(e)}, ensure_ascii=False))
    elif name == "scenario_find":
        out(st.find_scenario(Path(args[0]), args[1]))
    elif name == "scenario_check":
        sc = st.load_scenario(args[0], Path(args[1]))
        known = set(filter(None, args[2].split(",")))
        extra = tuple(filter(None, args[3].split(","))) if len(args) > 3 else ()
        collected = st.collect_ids(sc.get("steps", []) + (sc.get("interrupts") or []))
        out({"collected": sorted(collected), "unknown": st.check_ids(sc, known, extra)})
    elif name == "gen_ids":
        srcs = [a for a in args if not a.startswith("--exclude=")]
        excl = [a[len("--exclude="):] for a in args if a.startswith("--exclude=")]
        trees, model, n = gi.build(srcs, excl)
        out({"files": n, "ids": sorted(gi.all_ids(trees)), "types": gi.id_types(trees),
             "swift": gi.render_swift(trees, "golden").splitlines()})
    elif name == "gen_ids_verify":
        trees, model, _ = gi.build([args[0]])
        generated = gi.all_ids(trees)
        matched, missing, external = gi.verify(generated, model, args[1:], gi.id_types(trees))
        out({"matched": matched, "missing": missing, "external": external})
    elif name == "gen_ids_merge":
        trees, _, _ = gi.build([args[0]])
        gi.merge_ids(trees, args[1:])
        out(gi.render_swift(trees, "golden").splitlines())
    elif name == "readme_render":
        print(rd.render(Path(args[0])))
    elif name == "readme_write":
        first = rd.write(args[0], args[1], args[2])
        second = rd.write(args[0], args[1], args[2])
        out([first, second])
        print((Path(args[0]) / "README.md").read_text(encoding="utf-8"), end="")
    elif name == "h264":
        nals, rest = q.h264_nals(bytes.fromhex(args[0]))
        out({"nals": [n.hex() for n in nals], "rest": rest.hex()})
    elif name == "android_grant":
        q.android_grant_permissions(q.find_workspace(None), args[0])
    elif name == "android_keyboard":
        q.android_soft_keyboard(args[0], args[1] == "1")
    elif name == "android_touch":
        out(q.android_touch(args[0], args[1], [float(v) for v in args[3:]], float(args[2])))
    elif name == "android_launch":
        q.android_launch(args[0], args[1], args[2] == "1")
    elif name == "android_avd_tuned":
        out(q.android_avd_tuned(args[0]))
        if len(args) > 1:
            q.android_avd_enable_gpu(args[0])
            out(q.android_avd_config(args[0]).read_text())
    else:
        sys.exit(f"모르는 함수: {name}")


if __name__ == "__main__":
    mode, rest = sys.argv[1], sys.argv[2:]
    if mode == "parse":
        dump_parse(rest)
    elif mode == "workspace":
        dump_workspace(rest[0] if rest else None)
    elif mode == "call":
        call(rest[0], rest[1:])
    else:
        sys.exit(f"모르는 모드: {mode}")
