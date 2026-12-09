#!/usr/bin/env bash
# Drop from an ELF static library what no exported function reaches.
#
# rustc exports every public function of every crate when a library has the `rlib` crate type next to
# `staticlib`, and a static archive has no link step that removes the ones nobody calls. libazul.a held
# about 70 MB of such code (Linux, 2026-12). The shared library drops it at its link.
#
# This joins the archive into one relocatable object with rust-lld and `--gc-sections`. The roots are the
# symbols the shared library exports, which are the C API. Every function stays in a section of its own, so
# a program that links the archive still drops what it does not use, as before. The archive keeps its name.
#
# Usage: prune_staticlib.sh <libazul.a> <libazul.so>
#   <libazul.so> is the shared library built from the same code: its dynamic symbols are the roots.
#
# The archive is replaced only when the symbols of the C API are the same before and after. In any other
# case it stays as it was and the script says why.
set -uo pipefail

A="${1:?usage: prune_staticlib.sh <libazul.a> <libazul.so>}"
SO="${2:?usage: prune_staticlib.sh <libazul.a> <libazul.so>}"

keep() { echo "prune_staticlib: $A is kept as it is: $*"; exit 0; }

SYSROOT="$(rustc --print sysroot)"
HOST="$(rustc -vV | sed -n 's/^host: //p')"
LLD="$SYSROOT/lib/rustlib/$HOST/bin/rust-lld"
[ -x "$LLD" ] || keep "no rust-lld at $LLD"
AR="$SYSROOT/lib/rustlib/$HOST/bin/llvm-ar"
[ -x "$AR" ] || { rustup component add llvm-tools >/dev/null 2>&1 || true; }
[ -x "$AR" ] || AR="$(command -v llvm-ar || true)"
[ -n "$AR" ] || keep "no llvm-ar (the GNU ar cannot index the joined object)"

work="$(mktemp -d "${TMPDIR:-/tmp}/prune-staticlib.XXXXXX")"
trap 'rm -rf "$work"' EXIT

# The C API: what the shared library exports.
nm -D --defined-only "$SO" 2>/dev/null | awk '{print $3}' | sort -u > "$work/roots.txt"
[ "$(wc -l < "$work/roots.txt")" -gt 1000 ] || keep "fewer than 1000 exports in $SO"
sed 's/^/--undefined=/' "$work/roots.txt" > "$work/roots.rsp"

# What the archive defines among them, before.
defined() { nm --defined-only -g "$1" 2>/dev/null | awk '$2 ~ /^[TtWwVvRrDdBb]$/ {print $3}' | sort -u | comm -12 - "$work/roots.txt"; }
defined "$A" > "$work/before.txt"

before_size=$(wc -c < "$A")
"$LLD" -flavor gnu -r --gc-sections --whole-archive "$A" --no-whole-archive @"$work/roots.rsp" \
  -o "$work/joined.o" 2> "$work/lld.err" || { head -n 5 "$work/lld.err"; keep "rust-lld failed"; }
"$AR" rcs "$work/pruned.a" "$work/joined.o" 2> "$work/ar.err" || { head -n 5 "$work/ar.err"; keep "llvm-ar failed"; }
defined "$work/pruned.a" > "$work/after.txt"

if ! cmp -s "$work/before.txt" "$work/after.txt"; then
  diff "$work/before.txt" "$work/after.txt" | head -n 10
  keep "the exported symbols differ ($(wc -l < "$work/before.txt") before, $(wc -l < "$work/after.txt") after)"
fi
after_size=$(wc -c < "$work/pruned.a")
[ "$after_size" -lt "$before_size" ] || keep "the result is not smaller"
cp "$work/pruned.a" "$A"
echo "prune_staticlib: $A $before_size -> $after_size bytes, $(wc -l < "$work/after.txt") C API symbols, all kept"
