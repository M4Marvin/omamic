#!/bin/sh
# Fails when the Android versionCode is not safe for the next release.

set -eu

current_version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -1)
current_code=$(sed -n 's/.*versionCode = \([0-9][0-9]*\).*/\1/p' android/app/build.gradle.kts | head -1)

[ -n "$current_version" ] || { echo "missing workspace version in Cargo.toml"; exit 1; }
[ -n "$current_code" ] || { echo "missing versionCode in android/app/build.gradle.kts"; exit 1; }

previous_tag=$(git describe --tags --abbrev=0 --exclude='*-*' HEAD^ 2>/dev/null || true)
[ -n "$previous_tag" ] || exit 0

previous_version=$(git show "$previous_tag:Cargo.toml" | sed -n 's/^version = "\(.*\)"$/\1/p' | head -1)
previous_code=$(git show "$previous_tag:android/app/build.gradle.kts" | sed -n 's/.*versionCode = \([0-9][0-9]*\).*/\1/p' | head -1)

[ -n "$previous_version" ] && [ -n "$previous_code" ] || exit 0

[ "$current_code" -ge "$previous_code" ] || {
    echo "versionCode $current_code is lower than $previous_code at $previous_tag"; exit 1; }

if [ "$current_version" != "$previous_version" ]; then
    [ "$current_code" -gt "$previous_code" ] || {
        echo "version $current_version needs a versionCode above $previous_code (from $previous_tag)"; exit 1; }
fi
