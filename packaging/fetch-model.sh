#!/bin/sh
# Download the models omamic loads at runtime and verify their hashes.
# The single source of truth is packaging/models.json (also read by
# `omamic doctor`); Nix keeps its own SRI copy of the hash in flake.nix.
# Usage: packaging/fetch-model.sh DIR
set -eu
dir=${1:?usage: fetch-model.sh DIR}
manifest="$(dirname "$0")/models.json"
mkdir -p "$dir"
command -v python3 >/dev/null || { echo "fetch-model.sh needs python3 to read $manifest" >&2; exit 1; }
python3 - "$manifest" "$dir" <<'EOF'
import hashlib, json, sys, urllib.request
from pathlib import Path

manifest, dest_dir = Path(sys.argv[1]), Path(sys.argv[2])
models = json.loads(manifest.read_text())
for name, spec in sorted(models.items()):
    file = dest_dir / spec["file"]
    if not file.is_file():
        part = file.with_name(file.name + ".part")
        req = urllib.request.Request(spec["url"], headers={"User-Agent": "omamic-fetch-model"})
        last_error = None
        for _ in range(3):
            try:
                with urllib.request.urlopen(req, timeout=120) as resp, open(part, "wb") as out:
                    while chunk := resp.read(1 << 20):
                        out.write(chunk)
                last_error = None
                break
            except Exception as error:  # retry transient network failures
                last_error = error
        if last_error is not None:
            raise SystemExit(f"{name}: download failed: {last_error}")
        part.replace(file)
    digest = hashlib.sha256(file.read_bytes()).hexdigest()
    status = "OK" if digest == spec["sha256"] else "FAILED"
    print(f"{file}: {status}")
    if status != "OK":
        raise SystemExit(f"{name}: sha256 mismatch (got {digest}, want {spec['sha256']})")
EOF
