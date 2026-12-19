#!/usr/bin/env bash
# pin_wasixcc.sh: the toolchain of wasixcc 0.4.7 (its clang, binaryen and wasix-libc sysroots) from release assets pinned by sha256, in place of
# `wasixccenv download-all`, which asks the GitHub API for the newest release of each.
#   . libs/azci-tools/pin_wasixcc.sh; azci_pin_wasixcc <dir>
# It needs pins.sh (azci_platform, azci_check_sha). The layout under <dir> equals what `wasixccenv download-all` makes under ~/.wasixcc
# (src/download.rs of wasixcc 0.4.7): llvm (the archive root), binaryen (the archive minus its top folder), sysroot/<name> (the archive minus
# wasix-sysroot/sysroot). It exports WASIXCC_LLVM_LOCATION, WASIXCC_BINARYEN_LOCATION and WASIXCC_SYSROOT_PREFIX, so wasixcc uses this tree and
# leaves ~/.wasixcc alone. The asset names per machine are the ones wasixcc 0.4.7 picks. Digests: the GitHub release asset digests.
# LLVM 21.1.206 (wasix-org/llvm-project, 2026-08-07), binaryen version_134.a (WebAssembly/binaryen, 2026-12-03), wasix-libc v2026-10-02.1.

AZCI_WASIXCC_LLVM_BASE=https://github.com/wasix-org/llvm-project/releases/download/21.1.206
AZCI_WASIXCC_BINARYEN_BASE=https://github.com/WebAssembly/binaryen/releases/download/version_134.a
AZCI_WASIXCC_SYSROOT_BASE=https://github.com/wasix-org/wasix-libc/releases/download/v2026-10-02.1
AZCI_WASIXCC_SYSROOTS="sysroot ffc1a6f52e81a4945a9df7bb2fee632a051403eb64316b006543ea54cd779c6b
sysroot-eh 9fcd78df833720c5a02c41c4380df1b5eb8977957ffb77caf81f22cb298383ea
sysroot-ehpic ccb4d98d2ee71960e8c425f21be50bc7596ca29bbb7875bbf8bc17fa18fd307e
sysroot-exnref-eh c6fe6b4fd3e9576ed760c83a35f8d38e3d5f29e1b4d2df1af9d065d23278021a
sysroot-exnref-ehpic 02ca061844fc65a4bf02e9fe82adfc93b14f37e4d04cf19d4f270c450fbc5ce8"

# _azci_wasixcc_assets: "<llvm asset> <sha256> <binaryen asset> <sha256>" for this machine, nothing when it has no pin
_azci_wasixcc_assets() {
  case "$(azci_platform)" in
    linux_amd64) echo "LLVM-Linux-x86_64.tar.gz 4066b52816c3382d10c5a7d7cfd6252a5f432459f007c143f07e23bf367c43ea binaryen-version_134.a-x86_64-linux.tar.gz 1d36402f83ccef82f7d53ed5cc4a1f55b73b4e9e141e469397cdcdc33d46f6dd" ;;
    linux_aarch64) echo "LLVM-Linux-aarch64.tar.gz 470a2eb2ad54b3a2f3d9904aeb5f4fa4f4dc96ab9f8a6e903663f63fdb5bbfc3 binaryen-version_134.a-aarch64-linux.tar.gz 9dee1c7735f4aaff2a18bd62b6087147f49dff66e709de436ffa7560a208c4df" ;;
    darwin_arm64) echo "LLVM-MacOS-aarch64.tar.gz 0ca2393e0445928fd6614688625415063fdf7842cf41a29e22e68834e648539b binaryen-version_134.a-arm64-macos.tar.gz 59b85a599916ea2956cf2cd83d7daf26911b3aa695c2102bb1daf39b818d732c" ;;
  esac
}

# _azci_wasixcc_get <url> <sha256> <file>: download once, check the sha256 (a wrong file stops the run)
_azci_wasixcc_get() {
  [ -f "$3" ] || curl -fsSL --retry 5 --retry-all-errors --retry-delay 10 -o "$3" "$1"
  azci_check_sha "$2" "$3" >/dev/null || { echo "pin_wasixcc: $1 does not match its pinned sha256 $2" >&2; return 1; }
}

azci_pin_wasixcc() {
  local dir=$1 assets llvm llvm_sha bin bin_sha name sha
  assets="$(_azci_wasixcc_assets)"
  [ -n "$assets" ] || { echo "pin_wasixcc: no wasixcc toolchain is pinned for $(uname -sm)" >&2; return 2; }
  read -r llvm llvm_sha bin bin_sha <<< "$assets"
  mkdir -p "$dir/dl" "$dir/llvm" "$dir/binaryen" "$dir/sysroot"
  _azci_wasixcc_get "$AZCI_WASIXCC_LLVM_BASE/$llvm" "$llvm_sha" "$dir/dl/$llvm" || return 1
  tar -xzf "$dir/dl/$llvm" -C "$dir/llvm" || return 1
  _azci_wasixcc_get "$AZCI_WASIXCC_BINARYEN_BASE/$bin" "$bin_sha" "$dir/dl/$bin" || return 1
  tar -xzf "$dir/dl/$bin" -C "$dir/binaryen" --strip-components=1 || return 1
  while read -r name sha; do
    mkdir -p "$dir/sysroot/$name"
    _azci_wasixcc_get "$AZCI_WASIXCC_SYSROOT_BASE/$name.tar.gz" "$sha" "$dir/dl/$name.tar.gz" || return 1
    tar -xzf "$dir/dl/$name.tar.gz" -C "$dir/sysroot/$name" --strip-components=2 || return 1
  done <<< "$AZCI_WASIXCC_SYSROOTS"
  [ -x "$dir/llvm/bin/clang" ] && [ -x "$dir/binaryen/bin/wasm-opt" ] && [ -f "$dir/sysroot/sysroot/lib/wasm32-wasi/crt1.o" ] \
    || { echo "pin_wasixcc: the unpacked toolchain in $dir lacks clang, wasm-opt or crt1.o" >&2; return 1; }
  rm -r "${dir:?}/dl" # the archives (about 0.3 to 0.5 GB), once unpacked
  export WASIXCC_LLVM_LOCATION="$dir/llvm" WASIXCC_BINARYEN_LOCATION="$dir/binaryen" WASIXCC_SYSROOT_PREFIX="$dir/sysroot"
  echo "pin_wasixcc: llvm 21.1.206 ($llvm), binaryen version_134.a ($bin), wasix-libc v2026-10-02.1 (5 sysroots) in $dir"
}
