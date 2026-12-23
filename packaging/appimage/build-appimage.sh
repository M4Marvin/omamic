#!/bin/sh
# Build an omamic AppImage from a Linux release tarball.
# Usage: build-appimage.sh <x86_64|aarch64> <omamic-VERSION-linux-ARCH.tar.gz> <out-dir> <appimagetool>
set -eu
arch="${1:?arch}"
tarball="${2:?tarball}"
outdir="${3:?outdir}"
tool="${4:?appimagetool}"
runtime="${5:-}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
[ -f "$tarball" ] || { echo "missing tarball: $tarball" >&2; exit 1; }
[ -x "$tool" ] || { echo "appimagetool is not executable: $tool" >&2; exit 1; }
version="$(basename "$tarball" | sed -n 's/^omamic-\([^-]*\)-linux-.*\.tar\.gz$/\1/p')"
[ -n "$version" ] || { echo "cannot derive version from $tarball" >&2; exit 1; }
case "$arch" in
  x86_64|aarch64) ;;
  *) echo "unsupported arch: $arch" >&2; exit 1 ;;
esac
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
tar -C "$work" -xzf "$tarball"
pkg="$work/omamic-$version-linux-$arch"
[ -x "$pkg/bin/omamic" ] || { echo "missing binary in $pkg" >&2; exit 1; }
appdir="$work/AppDir"
mkdir -p "$appdir/usr/bin" "$appdir/usr/share"
cp "$pkg/bin/omamic" "$appdir/usr/bin/omamic"
cp -R "$pkg/share/omamic" "$appdir/usr/share/omamic"
cp -R "$pkg/share/licenses" "$appdir/usr/share/licenses"
cp "$root/docs/brand/omamic-icon-512.png" "$appdir/omamic.png"
cp "$root/packaging/appimage/omamic.desktop" "$appdir/omamic.desktop"
cp "$root/packaging/appimage/AppRun" "$appdir/AppRun"
chmod +x "$appdir/AppRun"
mkdir -p "$outdir"
if [ -n "$runtime" ]; then
  [ -f "$runtime" ] || { echo "missing runtime: $runtime" >&2; exit 1; }
  ARCH="$arch" "$tool" --no-appstream --runtime-file "$runtime" "$appdir" "$outdir/omamic-$version-linux-$arch.AppImage"
else
  ARCH="$arch" "$tool" --no-appstream "$appdir" "$outdir/omamic-$version-linux-$arch.AppImage"
fi
