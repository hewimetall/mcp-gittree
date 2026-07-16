"""Safe id validation and path helpers."""

from __future__ import annotations

import re
from pathlib import Path

_SAFE_ID = re.compile(r"^[a-zA-Z0-9._-]{1,128}$")


def require_id(value: str, kind: str = "id") -> str:
    if not _SAFE_ID.match(value or ""):
        raise ValueError(f"invalid {kind}: {value!r}")
    return value


def expand_root(root: str | Path) -> Path:
    return Path(root).expanduser().resolve()


def project_dir(type_root: Path, project: str) -> Path:
    return type_root / require_id(project, "project")


def project_bare(type_root: Path, project: str) -> Path:
    return project_dir(type_root, project) / ".bare"


def workspace_dir(type_root: Path, project: str, name: str) -> Path:
    return project_dir(type_root, project) / require_id(name, "workspace")
