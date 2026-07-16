"""Load / validate gittree.toml (types → roots + projects)."""

from __future__ import annotations

import tomllib
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from mcp_gittree.paths import expand_root, require_id


@dataclass(frozen=True)
class TypeRoot:
    name: str
    root: Path


@dataclass(frozen=True)
class ProjectEntry:
    name: str
    type: str
    origin: str
    created_at: str = ""
    notes: str = ""


@dataclass
class AppConfig:
    path: Path
    types: dict[str, TypeRoot] = field(default_factory=dict)
    projects: dict[str, ProjectEntry] = field(default_factory=dict)

    def type_root(self, type_name: str) -> Path:
        key = require_id(type_name, "type")
        if key not in self.types:
            known = ", ".join(sorted(self.types)) or "(none)"
            raise KeyError(f"unknown type {type_name!r}; known: {known}")
        return self.types[key].root

    def project(self, name: str) -> ProjectEntry:
        key = require_id(name, "project")
        if key not in self.projects:
            raise KeyError(f"unknown project {name!r}")
        return self.projects[key]

    def state_db_path(self) -> Path:
        return self.path.parent / "state.db"


def load_config(path: str | Path) -> AppConfig:
    cfg_path = Path(path).expanduser().resolve()
    if not cfg_path.is_file():
        raise FileNotFoundError(f"config not found: {cfg_path}")
    data = tomllib.loads(cfg_path.read_text(encoding="utf-8"))
    types = _parse_types(data)
    if not types:
        raise ValueError("config must define at least one [types.<name>] with root=")
    projects = _parse_projects(data, types)
    return AppConfig(path=cfg_path, types=types, projects=projects)


def _parse_types(data: dict[str, Any]) -> dict[str, TypeRoot]:
    raw = data.get("types") or {}
    if not isinstance(raw, dict):
        raise ValueError("config [types] must be a table")
    out: dict[str, TypeRoot] = {}
    for name, body in raw.items():
        tid = require_id(str(name), "type")
        if not isinstance(body, dict):
            raise ValueError(f"[types.{tid}] must be a table")
        root_s = str(body.get("root") or "").strip()
        if not root_s:
            raise ValueError(f"[types.{tid}] root is required")
        out[tid] = TypeRoot(name=tid, root=expand_root(root_s))
    return out


def _parse_projects(data: dict[str, Any], types: dict[str, TypeRoot]) -> dict[str, ProjectEntry]:
    raw_list = data.get("project") or []
    if isinstance(raw_list, dict):
        raise ValueError("expected [[project]] array, not [project] table")
    out: dict[str, ProjectEntry] = {}
    for item in raw_list:
        if not isinstance(item, dict):
            continue
        name = require_id(str(item.get("name") or "").strip(), "project")
        typ = require_id(str(item.get("type") or "").strip(), "type")
        if typ not in types:
            raise ValueError(f"project {name!r} has unknown type {typ!r}")
        origin = str(item.get("origin") or "").strip()
        if not origin:
            raise ValueError(f"project {name!r} missing origin (git URL required)")
        out[name] = ProjectEntry(
            name=name,
            type=typ,
            origin=origin,
            created_at=str(item.get("created_at") or "").strip(),
            notes=str(item.get("notes") or "").strip(),
        )
    return out
