#!/usr/bin/env python3
"""e2e MCP client smoke for mcp-gittree (vmcp-style tools/call path).

Default: FastMCP ``Client(mcp)`` in-process — same JSON-RPC tool surface a
vmcp gateway would expose.

Remote vmcp / HTTP MCP:
  MCP_GITTREE_MCP_URL=https://…/mcp \\
  MCP_GITTREE_CONFIG=/path/to/gittree.toml \\  # only for local mode
  uv run python scripts/e2e_vmcp.py

Writes report JSON to MCP_GITTREE_E2E_REPORT (default:
``/opt/cursor/artifacts/e2e-vmcp-report.json`` when writable, else cwd).
"""

from __future__ import annotations

import asyncio
import json
import os
import sys
import tempfile
import textwrap
import traceback
from pathlib import Path
from typing import Any

from fastmcp import Client
from mcp_gittree_git import GitService

REPORT: dict[str, Any] = {"mode": "", "steps": [], "ok": False}


def _report_path() -> Path:
    env = os.environ.get("MCP_GITTREE_E2E_REPORT", "").strip()
    if env:
        return Path(env)
    preferred = Path("/opt/cursor/artifacts/e2e-vmcp-report.json")
    if preferred.parent.is_dir() and os.access(preferred.parent, os.W_OK):
        return preferred
    return Path.cwd() / "e2e-vmcp-report.json"


def _log(step: str, payload: Any) -> None:
    REPORT["steps"].append({"step": step, "result": payload})
    print(f"\n=== {step} ===", flush=True)
    print(json.dumps(payload, indent=2, default=str)[:4000], flush=True)


def _unwrap(result: Any) -> Any:
    if hasattr(result, "data") and result.data is not None:
        return result.data
    if hasattr(result, "content"):
        content = result.content
        if isinstance(content, list) and content:
            texts = []
            for block in content:
                text = getattr(block, "text", None)
                if text:
                    texts.append(text)
            if len(texts) == 1:
                try:
                    return json.loads(texts[0])
                except (json.JSONDecodeError, TypeError):
                    return texts[0]
            return texts or content
    return result


async def _call(client: Client, name: str, arguments: dict[str, Any] | None = None) -> Any:
    result = await client.call_tool(name, arguments or {})
    return _unwrap(result)


def _seed_upstream(tmp: Path) -> str:
    git = GitService()
    upstream = tmp / "upstream.git"
    git.init_bare(str(upstream))
    return f"file://{upstream.resolve()}"


def _prepare_local_config() -> tuple[Path, str]:
    tmp = Path(tempfile.mkdtemp(prefix="gittree-e2e-vmcp-"))
    for name in ("work", "pet", "research"):
        (tmp / name).mkdir()
    cfg = tmp / "gittree.toml"
    cfg.write_text(
        textwrap.dedent(
            f"""
            [types.work]
            root = "{tmp / "work"}"
            [types.pet]
            root = "{tmp / "pet"}"
            [types.research]
            root = "{tmp / "research"}"
            """
        ).strip()
        + "\n",
        encoding="utf-8",
    )
    url = _seed_upstream(tmp)
    return cfg, url


async def run_client(client: Client, git_url: str) -> bool:
    tools = await client.list_tools()
    names = sorted(t.name for t in tools)
    _log("list_tools", {"count": len(names), "tools": names})
    required = {
        "create_session",
        "list_project",
        "add_project",
        "new_workspace",
        "set_current_workspace",
        "list_workspace",
        "create_worktree",
        "checkout_worktree",
        "check_fetch_project",
        "fetch_all_projects",
        "prune_workspace",
    }
    missing = sorted(required - set(names))
    if missing:
        _log("missing_tools", missing)
        REPORT["failed_at"] = "list_tools"
        return False

    prompts = await client.list_prompts()
    _log("list_prompts", {"prompts": [p.name for p in prompts]})

    created = await _call(client, "create_session", {"meta": "e2e-vmcp"})
    _log("create_session", created)
    if not isinstance(created, dict) or "session_id" not in created:
        REPORT["failed_at"] = "create_session"
        return False
    sid = created["session_id"]

    added = await _call(
        client,
        "add_project",
        {"name": "e2e", "git_url": git_url, "type": "work"},
    )
    _log("add_project", added)
    if isinstance(added, dict) and added.get("error"):
        REPORT["failed_at"] = "add_project"
        return False

    ws = await _call(
        client,
        "new_workspace",
        {"session_id": sid, "project": "e2e", "name": "main"},
    )
    _log("new_workspace", ws)
    if isinstance(ws, dict) and ws.get("error"):
        REPORT["failed_at"] = "new_workspace"
        return False

    cur = await _call(
        client,
        "set_current_workspace",
        {"session_id": sid, "project": "e2e", "name": "main"},
    )
    _log("set_current_workspace", cur)
    if isinstance(cur, dict) and cur.get("error"):
        REPORT["failed_at"] = "set_current_workspace"
        return False

    listed = await _call(
        client, "list_workspace", {"project": "e2e", "session_id": sid}
    )
    _log("list_workspace", listed)
    if not isinstance(listed, dict) or "workspaces" not in listed:
        REPORT["failed_at"] = "list_workspace"
        return False
    if not any(w.get("is_current") for w in listed["workspaces"]):
        REPORT["failed_at"] = "is_current"
        _log("is_current_missing", listed)
        return False

    created_wt = await _call(
        client,
        "create_worktree",
        {
            "session_id": sid,
            "project": "e2e",
            "name": "feat",
            "new_branch": "feat/e2e",
            "set_current": False,
        },
    )
    _log("create_worktree", created_wt)
    if isinstance(created_wt, dict) and created_wt.get("error"):
        REPORT["failed_at"] = "create_worktree"
        return False

    fetch_one = await _call(client, "check_fetch_project", {"name": "e2e"})
    _log("check_fetch_project", fetch_one)
    if isinstance(fetch_one, dict) and fetch_one.get("error"):
        REPORT["failed_at"] = "check_fetch_project"
        return False

    fetch_all = await _call(client, "fetch_all_projects", {})
    _log("fetch_all_projects", fetch_all)
    if not isinstance(fetch_all, dict) or fetch_all.get("total", 0) < 1:
        REPORT["failed_at"] = "fetch_all_projects"
        return False

    projects = await _call(client, "list_project", {})
    _log("list_project", projects)
    return True


async def main() -> int:
    remote = os.environ.get("MCP_GITTREE_MCP_URL", "").strip()
    try:
        if remote:
            REPORT["mode"] = "remote_vmcp"
            REPORT["url"] = remote
            # Remote gateway must already see a configured mcp-gittree.
            # Use a public or pre-seeded project URL via env.
            git_url = os.environ.get("MCP_GITTREE_E2E_GIT_URL", "").strip()
            if not git_url:
                print(
                    "MCP_GITTREE_E2E_GIT_URL required for remote mode",
                    file=sys.stderr,
                )
                return 2
            auth = os.environ.get("MCP_GITTREE_MCP_TOKEN", "").strip() or None
            async with Client(remote, auth=auth) as client:
                ok = await run_client(client, git_url)
        else:
            REPORT["mode"] = "fastmcp_client"
            cfg, git_url = _prepare_local_config()
            os.environ["MCP_GITTREE_CONFIG"] = str(cfg)
            REPORT["config"] = str(cfg)
            REPORT["git_url"] = git_url

            from mcp_gittree import server as server_mod

            server_mod._registry = None
            server_mod._sessions = None
            server_mod._git = None
            server_mod.configure(cfg)

            async with Client(server_mod.mcp) as client:
                ok = await run_client(client, git_url)
    except Exception as exc:
        REPORT["ok"] = False
        REPORT["failed_at"] = "exception"
        REPORT["error"] = str(exc)
        REPORT["traceback"] = traceback.format_exc()
        print(REPORT["traceback"], file=sys.stderr)
        ok = False

    REPORT["ok"] = bool(ok)
    out = _report_path()
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(REPORT, indent=2, default=str) + "\n", encoding="utf-8")
    print(f"\nreport → {out}", flush=True)
    print(json.dumps({"ok": REPORT["ok"], "mode": REPORT["mode"]}, indent=2))
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(asyncio.run(main()))
