#!/usr/bin/env bash
# A stand-in for the linker of a cdylib build. It keeps what rustc hands to the linker, then links as usual.
#   cargo rustc ... -- -C linker=$PWD/scripts/size_analysis/linkwrap.sh
# With the optimized objects kept, link flags can be tried again in a minute, without compiling.
# Environment: LINK_STASH (folder to keep the objects in), REAL_CC (default cc).
set -uo pipefail
STASH="${LINK_STASH:-$PWD/link-stash}"
REAL_CC="${REAL_CC:-cc}"
if printf '%s\n' "$*" | grep -q -e '-shared' && printf '%s\n' "$*" | grep -q 'libazul\.so'; then
  tmp=""
  for a in "$@"; do
    case "$a" in
      @*) f="${a#@}"; [ -f "$f" ] && tmp="$(dirname "$f")" ;;
    esac
  done
  if [ -z "$tmp" ]; then
    tmp="$(printf '%s\n' "$@" | grep -o '/[^ ]*/rustc[A-Za-z0-9]\{6\}' | head -n 1)"
  fi
  rm -rf "$STASH"
  mkdir -p "$STASH/objects"
  if [ -n "$tmp" ] && [ -d "$tmp" ]; then
    cp -r "$tmp"/. "$STASH/objects/"
  fi
  # the crate's own objects sit in target/.../deps and are deleted after the link: keep them too
  for a in "$@"; do
    case "$a" in
      *.rcgu.o) [ -f "$a" ] && cp "$a" "$STASH/objects/" ;;
      @*) f="${a#@}"; [ -f "$f" ] && grep -o '[^" ]*\.rcgu\.o' "$f" | while read -r o; do [ -f "$o" ] && cp "$o" "$STASH/objects/"; done ;;
    esac
  done
  {
    echo "tmp=$tmp"
    echo "pwd=$PWD"
    printf 'arg: %s\n' "$@"
  } > "$STASH/args.txt"
  printf '%s\0' "$@" > "$STASH/args.bin"
  echo "$tmp" > "$STASH/tmpdir.txt"
  du -sh "$STASH/objects" >&2
fi
exec "$REAL_CC" "$@"
