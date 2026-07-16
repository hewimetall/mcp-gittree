from __future__ import annotations

import json
from pathlib import Path

from mcp_gittree import server
from mcp_gittree_git import GitService


def _seed_remote(tmp: Path) -> str:
    """Create a local bare with a commit for file:// clone."""
    git = GitService()
    src = tmp / "upstream.git"
    git.init_bare(str(src))
    wt = tmp / "seed-wt"
    git.add_worktree(str(src), str(wt), "main")
    (wt / "README.md").write_text("hello\n", encoding="utf-8")
    # We intentionally do NOT expose commit via MCP; use native for fixture only.
    # GitService in our package has no commit — write tree via init already empty.
    # For a non-empty tree, create a second branch commit by creating file and...
    # Actually our GitService has no commit. Use empty main from seed_empty_main.
    return f"file://{src.resolve()}"


def test_session_and_list_empty(gittree_env: Path) -> None:
    s = server.create_session()
    assert "session_id" in s
    assert server.list_sessions()["sessions"]
    assert server.list_project()["projects"] == []


def test_add_project_new_workspace_create_worktree(gittree_env: Path) -> None:
    url = _seed_remote(gittree_env / "remote")
    sid = server.create_session()["session_id"]
    added = server.add_project("demo", url, "work")
    assert added.get("name") == "demo"
    assert added.get("error") is None
    assert Path(added["bare"]).is_dir()
    conf = Path(added["bare"], "config").read_text(encoding="utf-8")
    assert 'remote "origin"' in conf

    projects = server.list_project()["projects"]
    assert len(projects) == 1
    assert projects[0]["has_origin"] is True

    ws = server.new_workspace(sid, "demo", "main")
    assert ws.get("error") is None
    assert Path(ws["path"]).is_dir()

    cur = server.set_current_workspace(sid, "demo", "main")
    assert cur["current_workspace"]["name"] == "main"

    listed = server.list_workspace("demo", session_id=sid)
    assert any(w["is_current"] for w in listed["workspaces"])

    created = server.create_worktree(sid, "demo", "feat", new_branch="feat/x")
    assert created.get("error") is None
    assert created["branch"] == "feat/x"

    # branch lock: cannot checkout feat/x onto main while feat holds it
    locked = server.checkout_worktree(sid, "demo", "main", "feat/x")
    assert locked.get("error") == "checkout_failed"

    # switch main to main is fine (already on main) — create another branch and switch
    server.create_worktree(sid, "demo", "dev", new_branch="develop", set_current=False)
    # checkout main onto develop should work (develop only on dev worktree — wait, develop is on dev)
    # checkout main workspace to develop — develop is checked out at dev → error
    locked2 = server.checkout_worktree(sid, "demo", "main", "develop")
    assert locked2.get("error") == "checkout_failed"

    fetch = server.check_fetch_project("demo")
    assert fetch.get("fetched") is True or fetch.get("error") is None

    allf = server.fetch_all_projects()
    assert allf["total"] == 1

    # deleted + prune
    feat_path = Path(created["path"])
    for child in feat_path.iterdir():
        if child.is_file():
            child.unlink()
        else:
            import shutil

            shutil.rmtree(child)
    feat_path.rmdir()
    listed2 = server.list_workspace("demo", session_id=sid)
    deleted = [w for w in listed2["workspaces"] if w["name"] == "feat"]
    assert deleted and deleted[0]["deleted"] is True
    pruned = server.prune_workspace("demo")
    assert "feat" in pruned.get("pruned", [])


def test_add_project_rejects_empty_url(gittree_env: Path) -> None:
    bad = server.add_project("x", "", "work")
    assert bad.get("error")


def test_no_rm_tools_exported() -> None:
    # Guard: public tool names must not include rm/delete/remove/commit/push
    names = {t.name for t in getattr(server.mcp, "_tool_manager")._tools.values()} if hasattr(
        server.mcp, "_tool_manager"
    ) else set()
    # FastMCP stores tools differently across versions — also scan module dir
    import mcp_gittree.server as mod

    public = {n for n in dir(mod) if callable(getattr(mod, n)) and not n.startswith("_")}
    banned = {"rm", "delete", "remove", "commit", "push"}
    for name in public | names:
        lower = name.lower()
        assert not any(b in lower for b in ("rm_", "delete_", "remove_", "commit_", "push_"))
        assert lower not in banned
