"""MCP prompts for gittree workflow."""

from __future__ import annotations

from typing import Any


def register_prompts(mcp: Any) -> None:
    @mcp.prompt()
    def gittree_workflow() -> str:
        return (
            "# mcp-gittree workflow\n\n"
            "1. `create_session` — get session_id\n"
            "2. `list_project` / `add_project(name, git_url, type)` — type must exist in config\n"
            "3. `new_workspace(session_id, project, name)` for existing branch/HEAD "
            "OR `create_worktree(..., new_branch=...)` for a new branch\n"
            "4. `set_current_workspace(session_id, project, name)`\n"
            "5. Work **only** inside current workspace path — never sibling worktrees\n"
            "6. `check_fetch_project(name)` for one repo; `fetch_all_projects` for all\n"
            "7. Never rm/delete. Ghost dirs → `list_workspace` (deleted=true) → `prune_workspace`\n"
            "8. Branch already checked out elsewhere → error (expected)\n"
        )
