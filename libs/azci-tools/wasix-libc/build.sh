#!/usr/bin/env bash
# wasix-libc/build.sh: the five sysroots of a line (azlin1, azlin2, ...). Each is the wasix-libc v2026-10-02.1 release sysroot with the libc files replaced by
# ours: the tag plus the patches that the row of the line names, built for that variant with the clang of the wasixcc pin. libc++, libunwind and compiler-rt stay the
# release's, because the patches only add functions, headers and symbols. ingest.sh (build_sysroot) runs it after pin_wasixcc.sh and gives it:
#   AZCI_SYSROOT_SOURCE   the tag archive, its sha256 checked
#   AZCI_SYSROOT_PATCHES  the patch files, one per line, in order, their sha384 checked
#   AZCI_SYSROOT_WORK     an empty folder to build in
#   AZCI_SYSROOT_OUT      where <variant>.tar.gz goes (the layout of the release asset: wasix-sysroot/sysroot/...)
#   WASIXCC_LLVM_LOCATION, WASIXCC_SYSROOT_PREFIX  the pinned LLVM and the release sysroots, from pin_wasixcc.sh
# The packed bytes depend on the LLVM build, GNU tar and gzip: the row pins the digests that Linux x86_64 gives (vps1, GNU tar 1.35, gzip 1.12).
# Each variant also runs `make check-symbols`. The patches carry their lines of expected/, so a symbol that differs stops the build.
set -euo pipefail
umask 002
for v in AZCI_SYSROOT_SOURCE AZCI_SYSROOT_PATCHES AZCI_SYSROOT_WORK AZCI_SYSROOT_OUT WASIXCC_LLVM_LOCATION WASIXCC_SYSROOT_PREFIX; do
  [ -n "${!v:-}" ] || { echo "build.sh: $v is not set" >&2; exit 2; }
done
[ "$(uname -sm)" = "Linux x86_64" ] || { echo "build.sh: the row pins the bytes that the Linux x86_64 LLVM makes, and this machine is $(uname -sm)" >&2; exit 2; }
LL=$WASIXCC_LLVM_LOCATION/bin
W=$AZCI_SYSROOT_WORK
JOBS=${AZCI_JOBS:-$(nproc)}
[ "$JOBS" -le 8 ] || JOBS=8
# name, makefile, PIC, EXNREF_EH: as build32-*.sh of the tag sets them
VARIANTS="sysroot Makefile no no
sysroot-eh Makefile-eh no no
sysroot-ehpic Makefile-eh yes no
sysroot-exnref-eh Makefile-eh no yes
sysroot-exnref-ehpic Makefile-eh yes yes"

src=$W/src
mkdir -p "$src" "$AZCI_SYSROOT_OUT"
tar -xzf "$AZCI_SYSROOT_SOURCE" -C "$src" --strip-components=1
while IFS= read -r p; do
  [ -n "$p" ] || continue
  patch -d "$src" -p1 --forward < "$p" > "$W/patch.log" 2>&1 || { cat "$W/patch.log"; echo "build.sh: $(basename "$p") does not apply" >&2; exit 1; }
  echo "build.sh: applied $(basename "$p")"
done <<< "$AZCI_SYSROOT_PATCHES"

while read -r v mk pic ex; do
  start=$(date +%s)
  mf=(-f "$mk" CC="$LL/clang" PIC="$pic" EXNREF_EH="$ex")
  if ! (cd "$src" && rm -rf sysroot build && env TARGET_ARCH=wasm32 TARGET_OS=wasix make -j"$JOBS" "${mf[@]}" CHECK_SYMBOLS=no < /dev/null) > "$W/build-$v.log" 2>&1; then
    grep -E 'error|Error' "$W/build-$v.log" | head -n 40 || true
    tail -n 20 "$W/build-$v.log"
    echo "build.sh: $v does not build" >&2
    exit 1
  fi
  if ! (cd "$src" && env TARGET_ARCH=wasm32 TARGET_OS=wasix make "${mf[@]}" check-symbols < /dev/null) > "$W/check-$v.log" 2>&1; then
    grep -E '^[-+][^-+]' "$W/check-$v.log" | head -n 40 || true
    echo "build.sh: $v: the symbols differ from expected/" >&2
    exit 1
  fi
  rm -f "$src/sysroot/lib/wasm32-wasi/libc-printscan-long-double.a"
  # the release sysroot with our libc files over it
  dest=$W/patched/$v
  mkdir -p "$dest"
  cp -a "$WASIXCC_SYSROOT_PREFIX/$v/." "$dest/"
  cp -a "$src/sysroot/include/." "$dest/include/"
  cp -a "$src/sysroot/lib/." "$dest/lib/"
  mkdir -p "$dest/share"
  cp -a "$src/sysroot/share/." "$dest/share/"
  # packed in the layout of the release asset, the same bytes on every run
  stage=$W/stage
  rm -rf "$stage"
  mkdir -p "$stage/wasix-sysroot"
  cp -a "$dest" "$stage/wasix-sysroot/sysroot"
  (cd "$stage" && tar --sort=name --owner=0 --group=0 --numeric-owner --mtime='2026-10-02 00:00:00Z' -cf - wasix-sysroot | gzip -n -9 > "$AZCI_SYSROOT_OUT/$v.tar.gz")
  rm -rf "$stage" "$dest"
  echo "build.sh: $v $(sha256sum "$AZCI_SYSROOT_OUT/$v.tar.gz" | cut -d' ' -f1) in $(( $(date +%s) - start )) s"
done <<< "$VARIANTS"
