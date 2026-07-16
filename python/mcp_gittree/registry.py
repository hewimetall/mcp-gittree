"""Serialized TOML registry writes (single lock + atomic rename)."""

from __future__ import annotations

import os
import tempfile
import threading
from contextlib import suppress
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from mcp_gittree.config import AppConfig, ProjectEntry, load_config
from mcp_gittree.paths import require_id


class Registry:
    """One-writer queue around config.toml [[project]] rows."""

    def __init__(self, config_path: Path) -> None:
        self._path = Path(config_path).resolve()
        self._lock = threading.Lock()
        self._cfg = load_config(self._path)

    @property
    def config(self) -> AppConfig:
        with self._lock:
            return self._cfg

    def reload(self) -> AppConfig:
        with self._lock:
            self._cfg = load_config(self._path)
            return self._cfg

    def list_projects(self) -> list[ProjectEntry]:
        cfg = self.config
        return [cfg.projects[k] for k in sorted(cfg.projects)]

    def add_project(self, name: str, git_url: str, type_name: str, notes: str = "") -> ProjectEntry:
        name = require_id(name, "project")
        type_name = require_id(type_name, "type")
        git_url = (git_url or "").strip()
        if not git_url:
            raise ValueError("git_url is required")
        if not (git_url.startswith("http://") or git_url.startswith("https://") or git_url.startswith("file://")):
            # allow ssh-style git@host:path and git://
            if not (git_url.startswith("git@") or git_url.startswith("git://") or git_url.startswith("ssh://")):
                raise ValueError(f"git_url must be a git URL, got {git_url!r}")

        with self._lock:
            cfg = load_config(self._path)
            if type_name not in cfg.types:
                known = ", ".join(sorted(cfg.types)) or "(none)"
                raise KeyError(f"unknown type {type_name!r}; known: {known}")
            if name in cfg.projects:
                raise FileExistsError(f"project already exists: {name}")
            created = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
            entry = ProjectEntry(
                name=name,
                type=type_name,
                origin=git_url,
                created_at=created,
                notes=notes or "",
            )
            projects = dict(cfg.projects)
            projects[name] = entry
            self._atomic_write(cfg, projects)
            self._cfg = load_config(self._path)
            return entry

    def _atomic_write(self, cfg: AppConfig, projects: dict[str, ProjectEntry]) -> None:
        text = _render_toml(cfg, projects)
        parent = self._path.parent
        parent.mkdir(parents=True, exist_ok=True)
        fd, tmp_name = tempfile.mkstemp(prefix=".gittree-", suffix=".toml", dir=parent)
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as fh:
                fh.write(text)
                fh.flush()
                os.fsync(fh.fileno())
            os.replace(tmp_name, self._path)
        except Exception:
            with suppress(OSError):
                os.unlink(tmp_name)
            raise


def _render_toml(cfg: AppConfig, projects: dict[str, ProjectEntry]) -> str:
    lines: list[str] = [
        "# mcp-gittree config — types define roots; [[project]] is the registry",
        "",
    ]
    for tname in sorted(cfg.types):
        troot = cfg.types[tname]
        # Prefer original-looking home if under home
        root_s = str(troot.root)
        home = str(Path.home())
        if root_s.startswith(home + os.sep):
            root_s = "~" + root_s[len(home) :]
        lines.append(f"[types.{tname}]")
        lines.append(f'root = "{_escape(root_s)}"')
        lines.append("")
    for pname in sorted(projects):
        p = projects[pname]
        lines.append("[[project]]")
        lines.append(f'name = "{_escape(p.name)}"')
        lines.append(f'type = "{_escape(p.type)}"')
        lines.append(f'origin = "{_escape(p.origin)}"')
        if p.created_at:
            lines.append(f'created_at = "{_escape(p.created_at)}"')
        if p.notes:
            lines.append(f'notes = "{_escape(p.notes)}"')
        lines.append("")
    return "\n".join(lines)


def _escape(value: str) -> str:
    return value.replace("\\", "\\\\").replace('"', '\\"')


def err(code: str, **extra: Any) -> dict[str, Any]:
    out: dict[str, Any] = {"error": code}
    out.update(extra)
    return out
