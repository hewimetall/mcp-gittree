from __future__ import annotations

import textwrap
from pathlib import Path

import pytest

from mcp_gittree import server


@pytest.fixture()
def gittree_env(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    work = tmp_path / "work"
    pet = tmp_path / "pet"
    research = tmp_path / "research"
    for d in (work, pet, research):
        d.mkdir()
    cfg = tmp_path / "gittree.toml"
    cfg.write_text(
        textwrap.dedent(
            f"""
            [types.work]
            root = "{work}"

            [types.pet]
            root = "{pet}"

            [types.research]
            root = "{research}"
            """
        ).strip()
        + "\n",
        encoding="utf-8",
    )
    monkeypatch.setenv("MCP_GITTREE_CONFIG", str(cfg))
    server._registry = None
    server._sessions = None
    server._git = None
    server.configure(cfg)
    return tmp_path
