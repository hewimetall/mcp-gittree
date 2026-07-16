#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
uv run pytest --cov=mcp_gittree --cov-report=term-missing --cov-report=json:coverage-py.json
python3 - <<'PY'
import json, statistics, sys
from pathlib import Path
data = json.loads(Path("coverage-py.json").read_text())
files = []
for f, meta in data.get("files", {}).items():
    s = meta.get("summary", {})
    covered = s.get("covered_lines", 0)
    total = s.get("num_statements", 0)
    if total == 0:
        continue
    files.append(100.0 * covered / total)
if not files:
    print("no coverage data", file=sys.stderr)
    sys.exit(1)
med = statistics.median(files)
print(f"python median line coverage: {med:.2f}% over {len(files)} files")
if med < 93.0:
    print("FAIL: median < 93%", file=sys.stderr)
    sys.exit(1)
print("OK")
PY
