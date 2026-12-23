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

# The lines of patched sysroots: the same clang and binaryen, and the sysroots of wasix-libc v2026-10-02.1 with our patches (wasix-libc/patches,
# built by wasix-libc/build.sh). azlin1 is patches 0001-0010 (store row wasix-sysroot-azlin1), azlin2 adds 0011, time zones (wasix-sysroot-azlin2),
# azlin3 adds 0012, statvfs and statfs of a pseudo file system (wasix-sysroot-azlin3),
# azlin4 adds 0013, signal delivery without SIG_IGN calls or a null default handler (wasix-sysroot-azlin4),
# azlin7 adds 0014-0033: IFTODT, getpriority/setpriority/nice, chmod checks its target, AF_UNIX address length, default actions end by the
# signal, setitimer/alarm, kill and epoll_ctl give -1 and errno, posix_spawn with a null attr, five upstream fixes (relative paths per thread,
# clang 22, XSI signal calls, futex timeout 0) and their tests (wasix-sysroot-azlin7; azlin5 and azlin6 were builds without a row),
# azlin8 adds 0034: a child of system(), execv() and execl() gets the environment as it is now (wasix-sysroot-azlin8),
# azlin9 adds 0035-0063: what our engine can do and stock Wasmer cannot (real modes, owners and ids, access, an end by a signal, EINTR, sessions,
# file locks, statfs, AF_UNIX names, fchdir), and libc faults: getcwd, poll and select, sigsuspend, epoll data, linkat, the umask of a started program, its name, the blocks of a file (wasix-sysroot-azlin9),
# azlin10 adds 0064-0069: shared memory (mmap, System V) and the call stack from the engine, fork beside exceptions (wasix-sysroot-azlin10). A line is
# pinned by its four AZCI_WASIXCC_<LINE>_* values.
# The store keeps the five sysroots of a line as one tar (wasix-libc/bundle.py, top folder = the row name), read from the tools store in parts of
# 1 MiB; its sha256 and then each sysroot's are checked. A row of tools.json takes a line with "wasixcc_pin": "<line>"; the other rows keep
# the release sysroots above.
#   azci_pin_wasixcc_line <line> <dir>   (after azci_pin_wasixcc) fills <dir>/sysroot/<name> and exports AZCI_WASIXCC_<LINE>_PREFIX=<dir>/sysroot
# Programs built with azlin1 to azlin8 run on stock Wasmer: those patches add no import. A program built with azlin9 needs the engine of the row
# wasmer from azci-engine-16 on; an older one refuses it when it starts: unknown import wasix_32v1.<call>.
AZCI_WASIXCC_AZLIN1_BLOB=https://tools.azlin.io/v1/blobs/sha384-cba6c00b468702298742ef76a8c9982d19a85dab7ea31ad72ad38f21664479289cb71b00a728961e4108324604ee3594
AZCI_WASIXCC_AZLIN1_SHA256=fd066883049f4707a30cf15fc066557c914e904c31656a7d24c9450711526306
AZCI_WASIXCC_AZLIN1_SIZE=30156800
AZCI_WASIXCC_AZLIN1_SYSROOTS="sysroot 342faddf8987c1279ac9a48095560f68d8853a6c6473bb4c14e980e0dcbfebce
sysroot-eh e5a77a9609cc06b6d1439000e968d1cb91c8dba3be0cedc9473a81e6d044729b
sysroot-ehpic 6117f67d0c20913e5539db80ac4964e2b3bb9356d2acd998f8df1afe5d34b921
sysroot-exnref-eh 30cb7563374057143f4cf4edb426f2076c59b367c2e6e2e1cdcef1b39b5f9dcd
sysroot-exnref-ehpic b69a277bad62b888eda37f2756cb2b391d980ca515ee530960b58e49fe190d80"
AZCI_WASIXCC_AZLIN2_BLOB=https://tools.azlin.io/v1/blobs/sha384-f800c57208fd4d37d8db698f4f1993349d74d8251ae6af7b19e70d9ce3b9b8328942d74822901513786c998e40183d17
AZCI_WASIXCC_AZLIN2_SHA256=bc06e4b3d3f05159d1d3eb43b4032206fc5ef2721184f5632f28cd68e4723840
AZCI_WASIXCC_AZLIN2_SIZE=30177280
AZCI_WASIXCC_AZLIN2_SYSROOTS="sysroot ffb12363b6e98bf7403bcee5f3f9d8acf5f36a697962527dd2be97c4b6554560
sysroot-eh 550190149c64fdefe91032cac5f733a66ca78f8ea1ab0d100b73a1a1392318cd
sysroot-ehpic 5cc8adb08ffb020bf546b1f6a473364d8511ea236298ab859804af9bf0471b8d
sysroot-exnref-eh f1a67453bc41ccda03a7d72836ff3c1c6b089df10d25b398eea4e7a365876e95
sysroot-exnref-ehpic 8850bf1e0643496cfc0447ee40c40612474a1b3bf1376c9fd86c88961fa737f8"
AZCI_WASIXCC_AZLIN3_BLOB=https://tools.azlin.io/v1/blobs/sha384-57d354c9be65c06437d0ed56faaeac6f02f2a179898c68b208f14e0f9d6ef963ab85d4dcaa97f16adec1b750a577d69f
AZCI_WASIXCC_AZLIN3_SHA256=c6d2e2240f3ac0dc6e08ccafd2ad5e1ec19bad9cd5fd54a7e4fd63a9a0414451
AZCI_WASIXCC_AZLIN3_SIZE=30177280
AZCI_WASIXCC_AZLIN3_SYSROOTS="sysroot 68b0b22e047303a002c4f77367953249827e67fa49527310c24fd3a972c7c7ad
sysroot-eh aac38141dcdc5af0f0112cc9143015e2f94b7bca46668994d2020be6b856e71e
sysroot-ehpic 64d94f48f2ddca575e5fb77329b7bc869b78287637888fe41979893731e28959
sysroot-exnref-eh 92ecaf699b6f3e4cdea2a70d73b198f9e6ca884eec6b4c9cdcfe0b95cdd055d4
sysroot-exnref-ehpic e05ccf414e35e068139a84bb9d38e6eb54722fbb71738b9e0d9ddba4fcacd8da"
AZCI_WASIXCC_AZLIN4_BLOB=https://tools.azlin.io/v1/blobs/sha384-367d946ee761b3f1ed7b6184cca5a4699d6ce59afbcd4367a06615844b7ad6b6b5f21d00dbb2c76c0a81a8b86bc205cb
AZCI_WASIXCC_AZLIN4_SHA256=f1ec283d85f427fc28ea310d31ec81a07ea4a4adecc3e60a73df10f97690b03f
AZCI_WASIXCC_AZLIN4_SIZE=30177280
AZCI_WASIXCC_AZLIN4_SYSROOTS="sysroot a52381798c8e72662c100e9d678654d6f22d3f83a8f321745b346a24ecb8458f
sysroot-eh b13bafbe3791b7fd3ff8a93267c0ee21959cf525c2fe06e50154115ce91b5a2d
sysroot-ehpic 19f02021933e7d6ac82d9d21d89aadece0bacfa29368720827522b0b07ccb1be
sysroot-exnref-eh 60871fb63b9507bae1a0d7854818f31e5127a123eabe4301282a9a86382f92dd
sysroot-exnref-ehpic b6186d96eec5081bb1dfd9f15837ebd232f2c3164aa0ef250bd4a0687f675c01"
AZCI_WASIXCC_AZLIN7_BLOB=https://tools.azlin.io/v1/blobs/sha384-f3249018a64018f90a9149ac669e8e21eabf31957252b4cee60b50296bef34a65b3adca3f9b8f1e606c1094b792368a8
AZCI_WASIXCC_AZLIN7_SHA256=4f58829f6c5811b7d3113724e50c8c81a1d8622a754cc7aa0a1582ae402f6824
AZCI_WASIXCC_AZLIN7_SIZE=30187520
AZCI_WASIXCC_AZLIN7_SYSROOTS="sysroot 0aaf9561aa39e5e16228a6d4b4d7adcdd51ceb89e9da895f6e5a475a78ef124b
sysroot-eh 7ef98924048a4ba4fa5e6d73ad4bd48aaed17acdd37f749259d67bafe2c60d9f
sysroot-ehpic 36a3955ebf6aa281ca44559c23f719583d277b914b8ed3582c49f9e61b4a1626
sysroot-exnref-eh c9302878b2d32a3bfa98ccd2d3e5534b4586590fc4f9eac03b6b32f6c0f77a17
sysroot-exnref-ehpic e22488880351b5023b6e3873d37c8fc09af25a9bd6f6e263521a5fc640b1b9ee"
AZCI_WASIXCC_AZLIN8_BLOB=https://tools.azlin.io/v1/blobs/sha384-2361416b49e397beca57cbde7abb69d1f6ac94e830ab5a58c7c1623b1e16a188e6bc2be1722a577916bc2c2079d6f21f
AZCI_WASIXCC_AZLIN8_SHA256=6b5d15aaca95f30ece38ce054ec0ac63c7a4201fcd22138fc955663433cd3118
AZCI_WASIXCC_AZLIN8_SIZE=30187520
AZCI_WASIXCC_AZLIN8_SYSROOTS="sysroot c01296c4dc962885e8769c303c05b87fc762fcd60bac713a2d3a9bad034de185
sysroot-eh 3ef8a699afd9afd882faf5918222121a937a519be0957c2fc72cba625b1dd0ec
sysroot-ehpic 6614d44090061bcd9859693b385caaecfeb52218d3ea40293f7027010ad5837c
sysroot-exnref-eh aedf34614e4e1bc5d435c379b9c3320a31a67f8b2c6ae5e10003a69c7da35eb1
sysroot-exnref-ehpic a2ab5931ccde41787bbbf5123899fcd9fc18e39961f827d8689ff46216687dfc"
AZCI_WASIXCC_AZLIN9_BLOB=https://tools.azlin.io/v1/blobs/sha384-af0a9dfb69832e419b72d531d14b563145ae7203ac827fe4d084d161f47ff4a1a3f3a04ac63f59893cffb684f8f22edf
AZCI_WASIXCC_AZLIN9_SHA256=5f25a1f4adac2ffee43fc4e5ae17dd310fdbc727a88dd80cca39d2c4211d386b
AZCI_WASIXCC_AZLIN9_SIZE=30248960
AZCI_WASIXCC_AZLIN9_SYSROOTS="sysroot 22607a8761ecf64a030e23a3d5939208227835de9cd925a6590e92ffb1e17299
sysroot-eh ebb8b28bd9a48f2dbc2f106f8ce5202f37c88968352644e9fd59eb1541b6d6a9
sysroot-ehpic 11ddff49d8a775cfbef41713824ca99847af92866a2d249bd8b60f76d5066e88
sysroot-exnref-eh 7ad32daaa2a76d46bb8331ee00df2ae32ffda7fcc60b19bcdc9d433956649364
sysroot-exnref-ehpic a4dcd1c26bd67d49f34a655753111b29e4987544b58424abebabd4548f6556a1"
AZCI_WASIXCC_AZLIN10_BLOB=https://tools.azlin.io/v1/blobs/sha384-ab0826d640d007816257f08d2b240334e5be31d9a4d8cc021bc6e41b783e8f9ef3849311164cfc55b37840e021853d63
AZCI_WASIXCC_AZLIN10_SHA256=2b239430d28826979b81438393d86d233f8d1b68b25dcc242a1b62beb132ac6c
AZCI_WASIXCC_AZLIN10_SIZE=30248960
AZCI_WASIXCC_AZLIN10_SYSROOTS="sysroot 46655124cbebcfd24b07c086e1e1fd35f6a7a1f579315f7b16b3f8e21ddba277
sysroot-eh c31c1c7e6fd9fae63026b4634866cee38a60879fdce0eefd990f2cf5e235b516
sysroot-ehpic 1fb81c0c4ef57cb89fef3aa76bd3457f78e2cb8c3495de1e7593951fa1392785
sysroot-exnref-eh b2c79ecc5a6a13b5218da99ef748cbb19b2a0d603912bab1dc2244ffbb179cb5
sysroot-exnref-ehpic d2506cc9acae0e8880daf81b64ad8626df10b399611e54d1585778368c69ad15"

azci_pin_wasixcc_line() {
  local line=$1 dir=$2 key blob sha256 size sysroots top tar first last name sha
  key=AZCI_WASIXCC_$(printf %s "$line" | tr a-z A-Z)
  case "$line" in azlin[0-9]*) ;; *) key= ;; esac
  sha256=${key}_SHA256
  [ -n "$key" ] && [ -n "${!sha256:-}" ] || { echo "pin_wasixcc: no line $line is pinned" >&2; return 2; }
  blob=${key}_BLOB sha256=${key}_SHA256 size=${key}_SIZE sysroots=${key}_SYSROOTS
  blob=${!blob} sha256=${!sha256} size=${!size} sysroots=${!sysroots}
  top=wasix-sysroot-$line
  tar=$dir/dl/$top.tar
  mkdir -p "$dir/dl" "$dir/sysroot"
  if [ ! -f "$tar" ]; then
    : > "$tar.part"
    for ((first = 0; first < size; first += 1048576)); do
      last=$((first + 1048575 < size - 1 ? first + 1048575 : size - 1))
      curl -fsSL --retry 5 --retry-all-errors --retry-delay 10 -r "$first-$last" "$blob" >> "$tar.part" \
        || { echo "pin_wasixcc: the tools store did not give bytes $first-$last of $top" >&2; return 1; }
    done
    mv "$tar.part" "$tar"
  fi
  azci_check_sha "$sha256" "$tar" >/dev/null || { echo "pin_wasixcc: $top does not match its pinned sha256" >&2; return 1; }
  tar -xf "$tar" -C "$dir/dl" || return 1
  while read -r name sha; do
    azci_check_sha "$sha" "$dir/dl/$top/$name.tar.gz" >/dev/null || { echo "pin_wasixcc: $line $name does not match its pinned sha256" >&2; return 1; }
    mkdir -p "$dir/sysroot/$name"
    tar -xzf "$dir/dl/$top/$name.tar.gz" -C "$dir/sysroot/$name" --strip-components=2 || return 1
  done <<< "$sysroots"
  [ -f "$dir/sysroot/sysroot/lib/wasm32-wasi/crt1.o" ] || { echo "pin_wasixcc: the $line sysroots in $dir lack crt1.o" >&2; return 1; }
  rm -r "${dir:?}/dl"
  export "${key}_PREFIX=$dir/sysroot"
  echo "pin_wasixcc: wasix-libc v2026-10-02.1 with our patches ($line, 5 sysroots) in $dir"
}

# the name of the first pin of the line, kept for the tickets that call it
azci_pin_wasixcc_azlin1() { azci_pin_wasixcc_line azlin1 "$1"; }
