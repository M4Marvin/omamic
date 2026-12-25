#!/bin/sh


set -eu
out=$1
version=${2:-$(gh release view --json tagName --jq .tagName)}
version=${version#v}
root=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$out"
cp -R "$root/site/." "$out"
images=$root/fastlane/metadata/android/en-US/images
cp "$images"/*.png "$images"/phoneScreenshots/*.png "$out"
short_sha=$(git -C "$root" rev-parse --short HEAD 2>/dev/null || true)
asset_ver=$version
[ -n "$short_sha" ] && asset_ver="$version-$short_sha"
find "$out" -name '*.html' -exec sed -i -e "s/?v=@VERSION@/?v=$asset_ver/g" -e "s/@VERSION@/$version/g" {} +
