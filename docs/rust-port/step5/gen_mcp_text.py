# -*- coding: utf-8 -*-
"""파이썬 qakit의 MCP · AI 고정 글을 Rust 상수 파일로 옮긴다 (한 번 쓰고, 골든으로 같은지 본다)."""
import json, sys
from pathlib import Path
kit = Path(sys.argv[1])
sys.path.insert(0, str(kit / "tests"))
from helpers import load_qakit
q = load_qakit()

def raw(s):
    assert '"###' not in s
    return 'r###"' + s + '"###'

out = ["//! MCP · AI 고정 글 (`85_mcp_ai.py`의 `MCP_INSTRUCTIONS` · `MCP_GUIDE` · `mcp_tools` · `AI_CHAT_SYSTEM` …).",
       "//! 파이썬 글과 한 글자도 다르지 않아야 해요(골든 `tests/golden/mcp`가 봐요).", ""]
for name in ("MCP_INSTRUCTIONS", "MCP_GUIDE", "AI_CHAT_SYSTEM", "AI_SOURCE_GUIDE"):
    out.append(f"pub const {name}: &str = {raw(getattr(q, name))};\n")
out.append("/// 앱 소스를 읽게 할 때 막는 비밀값 파일 꼴 (`AI_SOURCE_DENY`).")
out.append("pub const AI_SOURCE_DENY: [&str; %d] = [%s];\n" % (len(q.AI_SOURCE_DENY), ", ".join(json.dumps(p) for p in q.AI_SOURCE_DENY)))
out.append("/// 도구 목록 (`mcp_tools(direct=False)`)을 `json.dumps`한 글. 직접 터치 모드의 덧붙임은 [`super::mcp::mcp_tools`]가 해요.")
out.append(f"pub const MCP_TOOLS_JSON: &str = {raw(json.dumps(q.mcp_tools(False), ensure_ascii=False))};\n")
out.append("/// 실패 글 → (정규식, 오류 코드, 다음에 할 일) (`FAILURE_CODES`). 파이썬 `$`(끝 또는 마지막 줄바꿈 앞)는 `\\n?\\z`로 옮겼어요.")
rows = []
for pat, code, nxt in q.FAILURE_CODES:
    pat = pat.replace("형식$", r"형식\n?\z")
    rows.append(f"    ({raw(pat)}, {json.dumps(code)}, {json.dumps(nxt, ensure_ascii=False)}),")
out.append("pub const FAILURE_CODES: [(&str, &str, &str); %d] = [\n%s\n];" % (len(rows), "\n".join(rows)))
Path(sys.argv[2]).write_text("\n".join(out) + "\n", encoding="utf-8")
