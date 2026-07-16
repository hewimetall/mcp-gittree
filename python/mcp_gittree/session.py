"""MCP session store — current workspace binding (sqlite3)."""

from __future__ import annotations

import sqlite3
import threading
import uuid
from datetime import datetime, timezone
from pathlib import Path
from typing import Any


def _utc_now() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


class SessionStore:
    def __init__(self, db_path: Path) -> None:
        self._path = Path(db_path)
        self._path.parent.mkdir(parents=True, exist_ok=True)
        self._lock = threading.Lock()
        self._conn = sqlite3.connect(str(self._path), check_same_thread=False)
        self._conn.row_factory = sqlite3.Row
        self._init_schema()

    def _init_schema(self) -> None:
        with self._lock:
            self._conn.executescript(
                """
                CREATE TABLE IF NOT EXISTS sessions (
                    id TEXT PRIMARY KEY,
                    created_at TEXT NOT NULL,
                    meta TEXT NOT NULL DEFAULT ''
                );
                CREATE TABLE IF NOT EXISTS session_current (
                    session_id TEXT PRIMARY KEY,
                    project TEXT NOT NULL,
                    workspace_name TEXT NOT NULL,
                    path TEXT NOT NULL,
                    updated_at TEXT NOT NULL,
                    FOREIGN KEY(session_id) REFERENCES sessions(id)
                );
                """
            )
            self._conn.commit()

    def create_session(self, meta: str = "") -> dict[str, Any]:
        sid = uuid.uuid4().hex
        now = _utc_now()
        with self._lock:
            self._conn.execute(
                "INSERT INTO sessions(id, created_at, meta) VALUES (?, ?, ?)",
                (sid, now, meta or ""),
            )
            self._conn.commit()
        return {"session_id": sid, "created_at": now, "meta": meta or ""}

    def list_sessions(self) -> list[dict[str, Any]]:
        with self._lock:
            rows = self._conn.execute(
                """
                SELECT s.id, s.created_at, s.meta,
                       c.project, c.workspace_name, c.path, c.updated_at
                FROM sessions s
                LEFT JOIN session_current c ON c.session_id = s.id
                ORDER BY s.created_at
                """
            ).fetchall()
        return [_row_session(r) for r in rows]

    def get_session(self, session_id: str) -> dict[str, Any] | None:
        with self._lock:
            row = self._conn.execute(
                """
                SELECT s.id, s.created_at, s.meta,
                       c.project, c.workspace_name, c.path, c.updated_at
                FROM sessions s
                LEFT JOIN session_current c ON c.session_id = s.id
                WHERE s.id = ?
                """,
                (session_id,),
            ).fetchone()
        if row is None:
            return None
        return _row_session(row)

    def set_current_workspace(
        self, session_id: str, project: str, workspace_name: str, path: str
    ) -> dict[str, Any]:
        with self._lock:
            exists = self._conn.execute(
                "SELECT 1 FROM sessions WHERE id = ?", (session_id,)
            ).fetchone()
            if exists is None:
                raise KeyError(f"session_not_found: {session_id}")
            now = _utc_now()
            self._conn.execute(
                """
                INSERT INTO session_current(session_id, project, workspace_name, path, updated_at)
                VALUES (?, ?, ?, ?, ?)
                ON CONFLICT(session_id) DO UPDATE SET
                    project=excluded.project,
                    workspace_name=excluded.workspace_name,
                    path=excluded.path,
                    updated_at=excluded.updated_at
                """,
                (session_id, project, workspace_name, path, now),
            )
            self._conn.commit()
        out = self.get_session(session_id)
        assert out is not None
        return out

    def close(self) -> None:
        with self._lock:
            self._conn.close()


def _row_session(row: sqlite3.Row) -> dict[str, Any]:
    current = None
    if row["project"] is not None:
        current = {
            "project": row["project"],
            "name": row["workspace_name"],
            "path": row["path"],
            "updated_at": row["updated_at"],
        }
    return {
        "session_id": row["id"],
        "created_at": row["created_at"],
        "meta": row["meta"],
        "current_workspace": current,
    }
