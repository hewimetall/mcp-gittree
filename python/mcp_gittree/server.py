"""FastMCP entrypoint — project / workspace / worktree tools."""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
from typing import Any

from fastmcp import FastMCP

from mcp_gittree.config import AppConfig
from mcp_gittree.paths import project_bare, project_dir, require_id, workspace_dir
from mcp_gittree.prompts import register_prompts
from mcp_gittree.registry import Registry, err
from mcp_gittree.session import SessionStore

mcp = FastMCP("mcp-gittree")
register_prompts(mcp)

_registry: Registry | None = None
_sessions: SessionStore | None = None
_git: Any = None


def configure(config_path: str | Path) -> None:
    global _registry, _sessions
    path = Path(config_path).expanduser().resolve()
    _registry = Registry(path)
    _sessions = SessionStore(_registry.config.state_db_path())


def get_registry() -> Registry:
    if _registry is None:
        cfg = os.environ.get("MCP_GITTREE_CONFIG", "").strip()
        if not cfg:
            raise RuntimeError("config not set; pass --config or MCP_GITTREE_CONFIG")
        configure(cfg)
    assert _registry is not None
    return _registry


def get_sessions() -> SessionStore:
    get_registry()
    assert _sessions is not None
    return _sessions


def get_git() -> Any:
    global _git
    if _git is None:
        from mcp_gittree_git import GitService

        _git = GitService()
    return _git


def _cfg() -> AppConfig:
    return get_registry().config


def _project_paths(project: str) -> tuple[Any, Path, Path]:
    cfg = _cfg()
    entry = cfg.project(project)
    root = cfg.type_root(entry.type)
    bare = project_bare(root, entry.name)
    return entry, root, bare


# ── sessions ───────────────────────────────────────────────────────────────


@mcp.tool()
def create_session(meta: str = "") -> dict[str, Any]:
    """Create a persistent MCP session (sqlite)."""
    return get_sessions().create_session(meta)


@mcp.tool()
def list_sessions() -> dict[str, Any]:
    """List sessions and their current workspace binding."""
    return {"sessions": get_sessions().list_sessions()}


@mcp.tool()
def get_session(session_id: str) -> dict[str, Any]:
    """Read one session."""
    row = get_sessions().get_session(session_id)
    if row is None:
        return err("session_not_found", session_id=session_id)
    return row


@mcp.tool()
def set_current_workspace(
    session_id: str, project: str, name: str
) -> dict[str, Any]:
    """Bind session current workspace so the agent stays in one worktree."""
    try:
        require_id(session_id, "session_id")
        entry, root, _bare = _project_paths(project)
        wt = workspace_dir(root, entry.name, name)
    except (KeyError, ValueError) as exc:
        return err("invalid_args", detail=str(exc))
    if not wt.is_dir():
        return err("workspace_not_found", project=entry.name, name=name, path=str(wt))
    try:
        return get_sessions().set_current_workspace(
            session_id, entry.name, name, str(wt.resolve())
        )
    except KeyError:
        return err("session_not_found", session_id=session_id)


# ── projects ───────────────────────────────────────────────────────────────


@mcp.tool()
def list_project() -> dict[str, Any]:
    """List projects from config.toml with bare/origin status."""
    reg = get_registry()
    cfg = reg.config
    out = []
    for p in reg.list_projects():
        root = cfg.type_root(p.type)
        bare = project_bare(root, p.name)
        has_origin = False
        if bare.is_dir():
            try:
                # origin present if config has remote.origin.url — probe via ensure fails closed
                has_origin = (bare / "config").is_file() and "remote \"origin\"" in (
                    bare / "config"
                ).read_text(encoding="utf-8", errors="ignore")
            except OSError:
                has_origin = False
        out.append(
            {
                "name": p.name,
                "type": p.type,
                "origin": p.origin,
                "root": str(root),
                "bare": str(bare),
                "bare_exists": bare.is_dir(),
                "has_origin": has_origin,
                "created_at": p.created_at,
                "notes": p.notes,
            }
        )
    return {"projects": out}


@mcp.tool()
def add_project(name: str, git_url: str, type: str, notes: str = "") -> dict[str, Any]:
    """Clone git URL into {type.root}/{name}/.bare and register in config.toml."""
    reg = get_registry()
    try:
        name = require_id(name, "project")
        type_name = require_id(type, "type")
    except ValueError as exc:
        return err("invalid_id", detail=str(exc))
    cfg = reg.config
    try:
        root = cfg.type_root(type_name)
    except KeyError as exc:
        return err("unknown_type", detail=str(exc))
    if name in cfg.projects:
        return err("project_exists", name=name)
    pdir = project_dir(root, name)
    bare = project_bare(root, name)
    if pdir.exists() and any(pdir.iterdir()):
        return err("path_exists", path=str(pdir))
    pdir.mkdir(parents=True, exist_ok=True)
    git = get_git()
    try:
        git.clone_bare(git_url, str(bare))
        git.ensure_origin(str(bare), git_url)
        git.ensure_fetch_refspec(str(bare))
        head = git.ensure_head_branch(str(bare))
    except Exception as exc:
        return err("clone_failed", detail=str(exc), bare=str(bare))
    # Verify origin invariant
    conf = (bare / "config").read_text(encoding="utf-8", errors="ignore")
    if 'remote "origin"' not in conf:
        return err("origin_missing", bare=str(bare))
    try:
        entry = reg.add_project(name, git_url, type_name, notes=notes)
    except Exception as exc:
        return err("registry_write_failed", detail=str(exc))
    return {
        "name": entry.name,
        "type": entry.type,
        "origin": entry.origin,
        "bare": str(bare),
        "head_branch": head,
        "created_at": entry.created_at,
    }


@mcp.tool()
def check_fetch_project(name: str) -> dict[str, Any]:
    """Fetch origin for a single project (gix)."""
    try:
        _entry, _root, bare = _project_paths(name)
    except (KeyError, ValueError) as exc:
        return err("invalid_project", detail=str(exc))
    if not bare.is_dir():
        return err("bare_not_found", name=name, bare=str(bare))
    try:
        raw = get_git().fetch_origin(str(bare))
        outcome = json.loads(raw) if isinstance(raw, str) else raw
    except Exception as exc:
        return err("fetch_failed", name=name, detail=str(exc))
    return {"name": name, "fetched": True, "bare": str(bare), **outcome}


@mcp.tool()
def fetch_all_projects() -> dict[str, Any]:
    """Fetch origin for every registered project (gix)."""
    results = []
    for p in get_registry().list_projects():
        results.append(check_fetch_project(p.name))
    ok = sum(1 for r in results if r.get("fetched"))
    return {"fetched": ok, "total": len(results), "results": results}


# ── workspaces / worktrees ─────────────────────────────────────────────────


@mcp.tool()
def list_workspace(project: str, session_id: str = "") -> dict[str, Any]:
    """List git worktrees for a project; includes deleted + is_current."""
    try:
        entry, _root, bare = _project_paths(project)
    except (KeyError, ValueError) as exc:
        return err("invalid_project", detail=str(exc))
    if not bare.is_dir():
        return err("bare_not_found", name=project, bare=str(bare))
    try:
        raw = get_git().list_worktrees(str(bare))
        items = json.loads(raw) if isinstance(raw, str) else raw
    except Exception as exc:
        return err("list_failed", detail=str(exc))
    current_name = None
    if session_id:
        sess = get_sessions().get_session(session_id)
        if sess and sess.get("current_workspace"):
            cw = sess["current_workspace"]
            if cw.get("project") == entry.name:
                current_name = cw.get("name")
    workspaces = []
    for it in items:
        workspaces.append(
            {
                "name": it.get("name"),
                "path": it.get("path"),
                "branch": it.get("branch"),
                "deleted": bool(it.get("deleted")),
                "is_current": bool(current_name and it.get("name") == current_name),
            }
        )
    return {"project": entry.name, "workspaces": workspaces}


@mcp.tool()
def new_workspace(
    session_id: str,
    project: str,
    name: str,
    ref: str = "HEAD",
    set_current: bool = True,
) -> dict[str, Any]:
    """Create workspace checkout on an existing ref (default HEAD)."""
    try:
        require_id(name, "workspace")
        entry, root, bare = _project_paths(project)
    except (KeyError, ValueError) as exc:
        return err("invalid_args", detail=str(exc))
    if get_sessions().get_session(session_id) is None:
        return err("session_not_found", session_id=session_id)
    if not bare.is_dir():
        return err("bare_not_found", name=project)
    wt = workspace_dir(root, entry.name, name)
    if wt.exists():
        return err("workspace_exists", path=str(wt))
    try:
        path = get_git().add_worktree(str(bare), str(wt), ref or "HEAD")
    except Exception as exc:
        return err("worktree_failed", detail=str(exc))
    result: dict[str, Any] = {
        "project": entry.name,
        "name": name,
        "path": path,
        "ref": ref or "HEAD",
    }
    if set_current:
        get_sessions().set_current_workspace(session_id, entry.name, name, path)
        result["current"] = True
    return result


@mcp.tool()
def create_worktree(
    session_id: str,
    project: str,
    name: str,
    new_branch: str,
    from_ref: str = "HEAD",
    set_current: bool = True,
) -> dict[str, Any]:
    """Create a new branch and worktree/workspace directory."""
    try:
        require_id(name, "workspace")
        entry, root, bare = _project_paths(project)
        for part in new_branch.split("/"):
            require_id(part, "branch")
    except (KeyError, ValueError) as exc:
        return err("invalid_args", detail=str(exc))
    if get_sessions().get_session(session_id) is None:
        return err("session_not_found", session_id=session_id)
    if not bare.is_dir():
        return err("bare_not_found", name=project)
    wt = workspace_dir(root, entry.name, name)
    if wt.exists():
        return err("workspace_exists", path=str(wt))
    git = get_git()
    try:
        git.create_branch(str(bare), new_branch, from_ref or "HEAD")
        path = git.add_worktree(str(bare), str(wt), new_branch)
    except Exception as exc:
        return err("create_worktree_failed", detail=str(exc))
    result: dict[str, Any] = {
        "project": entry.name,
        "name": name,
        "path": path,
        "branch": new_branch,
        "from_ref": from_ref or "HEAD",
    }
    if set_current:
        get_sessions().set_current_workspace(session_id, entry.name, name, path)
        result["current"] = True
    return result


@mcp.tool()
def checkout_worktree(
    session_id: str, project: str, name: str, branch: str
) -> dict[str, Any]:
    """Switch an existing workspace to an existing branch (error if branch locked)."""
    try:
        entry, root, bare = _project_paths(project)
        wt = workspace_dir(root, entry.name, name)
    except (KeyError, ValueError) as exc:
        return err("invalid_args", detail=str(exc))
    if get_sessions().get_session(session_id) is None:
        return err("session_not_found", session_id=session_id)
    if not wt.is_dir():
        return err("workspace_not_found", path=str(wt))
    try:
        get_git().checkout_worktree_branch(str(wt), branch)
    except Exception as exc:
        return err("checkout_failed", detail=str(exc))
    get_sessions().set_current_workspace(session_id, entry.name, name, str(wt.resolve()))
    return {
        "project": entry.name,
        "name": name,
        "path": str(wt.resolve()),
        "branch": branch,
        "current": True,
    }


@mcp.tool()
def prune_workspace(project: str) -> dict[str, Any]:
    """Prune worktree metadata only for deleted workspace directories."""
    try:
        entry, _root, bare = _project_paths(project)
    except (KeyError, ValueError) as exc:
        return err("invalid_project", detail=str(exc))
    if not bare.is_dir():
        return err("bare_not_found", name=project)
    try:
        pruned = get_git().prune_deleted_worktrees(str(bare))
    except Exception as exc:
        return err("prune_failed", detail=str(exc))
    return {"project": entry.name, "pruned": list(pruned)}


def main() -> None:
    parser = argparse.ArgumentParser(prog="mcp-gittree")
    parser.add_argument(
        "--config",
        default=os.environ.get("MCP_GITTREE_CONFIG", ""),
        help="Path to gittree.toml (or set MCP_GITTREE_CONFIG)",
    )
    args, _unknown = parser.parse_known_args()
    if not args.config:
        raise SystemExit("mcp-gittree: --config / MCP_GITTREE_CONFIG is required")
    configure(args.config)
    mcp.run()


if __name__ == "__main__":
    main()
