# mcp-gittree architecture

See the plan decisions: FastMCP (Python) + `mcp-gittree-git` (gix/PyO3).

- Config TOML (`--config`): `[types.*].root` + `[[project]]`
- Registry writes: single lock + atomic rename
- Sessions: `state.db` (sqlite3) beside config — `current_workspace`
- Git: no CLI, no commit, no push; origin + fetch refspec required after clone
