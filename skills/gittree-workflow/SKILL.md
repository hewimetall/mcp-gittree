---
name: gittree-workflow
description: Manage multi-project git bare repos and workspaces via mcp-gittree MCP (session current workspace).
---

# mcp-gittree workflow

Use the **mcp-gittree** MCP server to manage local git projects (bare) and workspaces (linked worktrees).

## Concepts

- **project** — git repo at `{type.root}/{name}/.bare` (always has `origin`)
- **workspace** — physical checkout at `{type.root}/{name}/{workspace}/`
- **worktree** — git linked worktree for that folder
- **current workspace** — bound on the MCP session; work **only** there

## Required config

Server started with `--config gittree.toml` (or `MCP_GITTREE_CONFIG`):

```toml
[types.work]
root = "~/work"

[types.pet]
root = "~/pet"

[types.research]
root = "~/research"
```

`type` on `add_project` must match a `[types.*]` entry.

## Steps

1. `create_session` → keep `session_id`
2. `list_project` (optional) / `add_project(name, git_url, type)` — **git URL only**
3. Create a checkout:
   - existing branch/HEAD → `new_workspace(session_id, project, name, ref?)`
   - new branch → `create_worktree(session_id, project, name, new_branch, from_ref?)`
4. `set_current_workspace(session_id, project, name)`
5. Edit / build / test **only** under `current_workspace.path`
6. Refresh remotes:
   - one project → `check_fetch_project(name)`
   - all → `fetch_all_projects` (separate tool)
7. Ghost dirs (manually deleted) → `list_workspace` (`deleted=true`) → `prune_workspace` (metadata only)

## Rules

- Never call rm/delete/remove/commit/push tools (they do not exist)
- Branch already checked out in another workspace → expect an error
- Do not open sibling workspaces while one is current
- Prefer MCP prompt `gittree_workflow` for the short checklist

See also: `README.md`, `docs/architecture.md`, `examples/gittree.toml`.
