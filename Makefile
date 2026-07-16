.PHONY: develop test test-rust cov-py cov-rust e2e-vmcp fmt

develop:
	uv sync --all-packages
	cd packages/mcp-gittree-git && uv run maturin develop

test:
	uv run pytest -q

test-rust:
	cargo test -p mcp-gittree-git

cov-py:
	bash scripts/python-coverage.sh

cov-rust:
	bash scripts/rust-coverage.sh

e2e-vmcp:
	uv run python scripts/e2e_vmcp.py

fmt:
	cargo fmt -p mcp-gittree-git
	uv run ruff format python tests
	uv run ruff check --fix python tests || true
