#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
if ! command -v cargo-llvm-cov >/dev/null 2>&1; then
  cargo install cargo-llvm-cov --locked
fi
rustup component add llvm-tools-preview >/dev/null 2>&1 || true
cargo llvm-cov -p mcp-gittree-git --json --summary-only --output-path coverage-rust.json
python3 - <<'PY'
import json, statistics, sys
from pathlib import Path
data = json.loads(Path("coverage-rust.json").read_text())
entries = []
for item in data.get("data", []):
    for f in item.get("files", []):
        fn = f.get("filename", "")
        if "mcp-gittree-git/src" not in fn:
            continue
        lines = f.get("summary", {}).get("lines", {})
        count = lines.get("count", 0)
        covered = lines.get("covered", 0)
        if count:
            pct = 100.0 * covered / count
            entries.append(pct)
            print(f"{pct:6.2f}% {Path(fn).name}")
if not entries:
    print("no rust coverage entries", file=sys.stderr)
    sys.exit(1)
med = statistics.median(entries)
print(f"rust median line coverage: {med:.2f}% over {len(entries)} files")
if med < 93.0:
    print("FAIL: median < 93%", file=sys.stderr)
    sys.exit(1)
print("OK")
PY
