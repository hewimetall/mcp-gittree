#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
if ! command -v cargo-llvm-cov >/dev/null 2>&1; then
  cargo install cargo-llvm-cov --locked || cargo install cargo-llvm-cov
fi
cargo llvm-cov -p mcp-gittree-git --json --output-path coverage-rust.json --summary-only
python3 - <<'PY'
import json, statistics, sys
from pathlib import Path
data = json.loads(Path("coverage-rust.json").read_text())
# cargo-llvm-cov json: data.files or data.data
files_pct = []
root = data.get("data") or data
# llvm-cov export format
for f in (root if isinstance(root, list) else root.get("data", []) if isinstance(root, dict) else []):
    pass
# Prefer summary from cargo-llvm-cov --json which nests under "data"
entries = []
if isinstance(data, dict) and "data" in data:
    for item in data["data"]:
        for f in item.get("files", []):
            summary = f.get("summary", {}).get("lines", {})
            count = summary.get("count", 0)
            covered = summary.get("covered", 0)
            if count:
                entries.append(100.0 * covered / count)
elif isinstance(data, dict) and "files" in data:
    for f, meta in data["files"].items():
        s = meta.get("summary", {})
        total = s.get("lines", s.get("num_statements", 0)) or 0
        covered = s.get("covered_lines", s.get("covered", 0)) or 0
        if isinstance(total, dict):
            count = total.get("count", 0)
            covered = total.get("covered", 0)
            if count:
                entries.append(100.0 * covered / count)
        elif total:
            entries.append(100.0 * covered / total)

if not entries:
    # fallback: parse totals only
    print("WARN: could not parse per-file; checking totals", file=sys.stderr)
    text = Path("coverage-rust.json").read_text()[:500]
    print(text, file=sys.stderr)
    sys.exit(1)
med = statistics.median(entries)
print(f"rust median line coverage: {med:.2f}% over {len(entries)} files")
if med < 93.0:
    print("FAIL: median < 93%", file=sys.stderr)
    sys.exit(1)
print("OK")
PY
