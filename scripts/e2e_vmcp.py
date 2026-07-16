#!/usr/bin/env python3
"""e2e smoke for vmcp / direct tool chain.

If VMCP_URL / MCP endpoint is unset, runs an in-process tool chain (CI-friendly).
When MCP_GITTREE_E2E_VMCP=1 and a gateway is available, extend to real tools/call.
"""

from __future__ import annotations

import json
import os
import sys
import tempfile
import textwrap
from pathlib import Path

# Ensure package import when run as script
ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "python"))


def run_inprocess() -> dict:
    from mcp_gittree import server
    from mcp_gittree_git import GitService

    tmp = Path(tempfile.mkdtemp(prefix="gittree-e2e-"))
    work = tmp / "work"
    work.mkdir()
    cfg = tmp / "gittree.toml"
    cfg.write_text(
        textwrap.dedent(
            f"""
            [types.work]
            root = "{work}"
            [types.pet]
            root = "{tmp / "pet"}"
            [types.research]
            root = "{tmp / "research"}"
            """
        ),
        encoding="utf-8",
    )
    (tmp / "pet").mkdir()
    (tmp / "research").mkdir()

    git = GitService()
    upstream = tmp / "up.git"
    git.init_bare(str(upstream))
    url = f"file://{upstream.resolve()}"

    server._registry = None
    server._sessions = None
    server._git = None
    server.configure(cfg)

    report: dict = {"mode": "inprocess", "steps": {}}
    sid = server.create_session()["session_id"]
    report["steps"]["create_session"] = {"session_id": sid}
    add = server.add_project("e2e", url, "work")
    report["steps"]["add_project"] = add
    if add.get("error"):
        report["failed_at"] = "add_project"
        return report
    ws = server.new_workspace(sid, "e2e", "main")
    report["steps"]["new_workspace"] = ws
    if ws.get("error"):
        report["failed_at"] = "new_workspace"
        return report
    cur = server.set_current_workspace(sid, "e2e", "main")
    report["steps"]["set_current_workspace"] = cur
    listed = server.list_workspace("e2e", session_id=sid)
    report["steps"]["list_workspace"] = listed
    fetch = server.check_fetch_project("e2e")
    report["steps"]["check_fetch_project"] = fetch
    fall = server.fetch_all_projects()
    report["steps"]["fetch_all_projects"] = fall
    report["ok"] = True
    report["tmp"] = str(tmp)
    return report


def main() -> int:
    if os.environ.get("MCP_GITTREE_E2E_VMCP") == "1":
        # Placeholder for real vmcp client — fall back until gateway wired in CI.
        print("MCP_GITTREE_E2E_VMCP=1: using in-process chain (gateway hook TBD)", file=sys.stderr)
    report = run_inprocess()
    print(json.dumps(report, indent=2))
    return 0 if report.get("ok") else 1


if __name__ == "__main__":
    raise SystemExit(main())
