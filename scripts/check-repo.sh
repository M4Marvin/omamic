#!/bin/sh
# Repository invariants that are cheaper to check than to document.
set -eu
cd "$(dirname "$0")/.."

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
fail() { echo "check-repo: $*" >&2; exit 1; }

grep -q "versionName = \"$version\"" android/app/build.gradle.kts || fail "Android versionName != $version"
grep -q "^pkgver=$version$" packaging/aur/PKGBUILD || fail "PKGBUILD pkgver != $version"
grep -q "define AppVersion \"$version\"" packaging/windows/omamic.iss || fail "Inno AppVersion != $version"
grep -q "set(OMAMIC_VERSION \"$version\"" packaging/linux/CMakeLists.txt || fail "CMake OMAMIC_VERSION != $version"
grep -q '@VERSION@' site/index.html || fail "site/index.html lost @VERSION@"
grep -q '@VERSION@' site/install.html || fail "site/install.html lost @VERSION@"

if git ls-files | grep -Eq '^(AUDIT-|CORE-ENGINE-|OMAMIC-CONTEXT\.md$|TEAR-)'; then
  fail "audit/plan dumps belong in history, not the tree"
fi
if [ -n "$(git ls-files docs | grep -v '^docs/vision\.md$' || true)" ]; then
  fail "docs/ must contain only vision.md"
fi
if git grep -n 'm4marvin\.github\.io' -- . ':!site/install.html' 2>/dev/null; then
  fail "stale github.io URL"
fi

python3 - <<'PY'
import pathlib, re, subprocess, sys
files = subprocess.check_output(["git", "ls-files", "*.md"], text=True).split()
missing = []
for name in files:
    text = pathlib.Path(name).read_text(encoding="utf-8")
    for target in re.findall(r'\[[^]]*\]\(([^)#]+)(?:#[^)]*)?\)', text):
        if target.startswith(('http://', 'https://', 'mailto:')):
            continue
        if not (pathlib.Path(name).parent / target).exists():
            missing.append(f"{name}: {target}")
if missing:
    sys.exit("check-repo: broken local markdown links:\n" + "\n".join(missing))
PY

echo "check-repo: OK"
