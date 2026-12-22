#!/bin/bash
# The php/php-64 8.3.2102 webc with SQLite's NULL fchmod slot filled (the row php of tools.json; the WordPress installer crash),
# and composer as a second command of the package: composer.phar as getcomposer.org publishes it, which lies next to the webc.
# SQLite 3.48.0 built with SQLITE_WASI leaves aSyscall[14] ("fchmod") NULL, and every SQLite temp file on disk calls it:
# "RuntimeError: uninitialized element". patch_fchmod.py points the slot at a function (i32, i32) -> i32 that returns 0, as upstream
# SQLite 3.51.0 does (check-in 4a27581f14). Reported to wasix-org/php as issue 22.
# usage (ingest.sh runs it in the folder of the pinned webc): build.sh WEBC; writes php.webc next to it. Needs $WASMER.
set -eu
IN=$1
HERE=$(cd "$(dirname "$0")" && pwd)
PIN=f201cfa808fb34f2aa284861ab11ea7c7186dde303024f945f13f0b137f9c407
sha() { if command -v sha256sum > /dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }
[ "$(sha "$IN")" = "$PIN" ] || { echo "error: $IN is not the pinned php webc"; exit 1; }
W=$PWD/work
rm -rf "$W"; mkdir -p "$W"
"$WASMER" package unpack --out-dir "$W/pkg" "$IN" > /dev/null
python3 -I "$HERE/patch_fchmod.py" "$W/pkg/modules/php" "$W/php.patched"
mv "$W/php.patched" "$W/pkg/modules/php"
mkdir "$W/pkg/composer"; cp composer.phar "$W/pkg/composer/composer.phar"
sed -i.orig 's|^\[fs\]$|[fs]\n"/composer" = "./composer"|' "$W/pkg/wasmer.toml"; rm "$W/pkg/wasmer.toml.orig"
printf '\n[[command]]\nname = "composer"\nmodule = "php"\nrunner = "https://webc.org/runner/wasi"\n\n[command.annotations.wasi]\natom = "php"\nmain-args = ["/composer/composer.phar"]\n' >> "$W/pkg/wasmer.toml"
# fixed file times: the packer records them, and the output must be the same bytes on every run
python3 -I -c 'import os, sys
for r, ds, fs in os.walk(sys.argv[1]):
    for n in ds + fs: os.utime(os.path.join(r, n), (1750000000, 1750000000), follow_symlinks=False)
os.utime(sys.argv[1], (1750000000, 1750000000))' "$W/pkg"
"$WASMER" package build "$W/pkg" -o "$PWD/php.webc" > /dev/null
rm -rf "$W"
echo "php.webc sha256 $(sha "$PWD/php.webc")"
