from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor, as_completed
from pathlib import Path

import pytest

from mcp_gittree.config import load_config
from mcp_gittree.paths import require_id
from mcp_gittree.registry import Registry


def test_require_id_rejects_bad() -> None:
    with pytest.raises(ValueError):
        require_id("../x", "project")
    assert require_id("ok_1", "project") == "ok_1"


def test_load_config_requires_types(tmp_path: Path) -> None:
    p = tmp_path / "c.toml"
    p.write_text("[[project]]\nname='a'\ntype='work'\norigin='https://x'\n", encoding="utf-8")
    with pytest.raises(ValueError):
        load_config(p)


def test_registry_queue_concurrent(gittree_env: Path) -> None:
    cfg = gittree_env / "gittree.toml"
    reg = Registry(cfg)

    def add(i: int) -> str:
        # registry write only (no clone) — use private path via add_project which
        # still validates URL; we only test serialization of TOML writes.
        return reg.add_project(f"p{i}", f"https://example.com/r{i}.git", "work").name

    with ThreadPoolExecutor(max_workers=8) as pool:
        futs = [pool.submit(add, i) for i in range(10)]
        names = [f.result() for f in as_completed(futs)]
    assert len(set(names)) == 10
    cfg2 = load_config(cfg)
    assert len(cfg2.projects) == 10


def test_unknown_type(gittree_env: Path) -> None:
    reg = Registry(gittree_env / "gittree.toml")
    with pytest.raises(KeyError):
        reg.add_project("x", "https://example.com/x.git", "nope")
