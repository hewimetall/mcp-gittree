from __future__ import annotations

from pathlib import Path

from mcp_gittree.session import SessionStore


def test_session_current(tmp_path: Path) -> None:
    store = SessionStore(tmp_path / "state.db")
    s = store.create_session("meta")
    sid = s["session_id"]
    assert store.get_session(sid)["current_workspace"] is None
    store.set_current_workspace(sid, "proj", "main", str(tmp_path / "main"))
    row = store.get_session(sid)
    assert row is not None
    assert row["current_workspace"]["name"] == "main"
    assert len(store.list_sessions()) == 1
    store.close()
