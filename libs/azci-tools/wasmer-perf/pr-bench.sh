#!/usr/bin/env bash
# pr-bench.sh: stock Wasmer 7.6.0 (5684dea) against a branch of the fork, built on the same runner, measured in the same run.
#   scripts/remote.sh run <branch> ubuntu-24.04 'PR_SHA=<full sha> bash libs/azci-tools/wasmer-perf/pr-bench.sh' --lineage wperf-prbench --artifacts $'azci-out/wasmer-perf/*'
# Both are release builds with --features cranelift,singlepass from the same checkout and target folder: stock first, then the branch.
# No patch of ours is applied: this is upstream and upstream plus the one branch.
#   1. The system call suite of sys.c (bench.py sys): the column `stock-cranelift` is stock, the column `cranelift` is the branch.
#   2. Workloads on a real tree (the checkout of v7.6.0, a few thousand files), each warm, ROUNDS rounds: find, grep -r, tar, cargo metadata.
#      The output of the two engines is compared (md5): a fast wrong answer is not a result.
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../experiments/get.sh"
. "$HERE/common.sh"
wp_setup prbench
: "${PR_SHA:?PR_SHA, the full sha of the head of the branch}"; [ "${#PR_SHA}" -eq 40 ] || { echo "RESULT | prbench | PR_SHA must be 40 characters"; exit 1; }
BASE=5684dea91d
ROUNDS="${ROUNDS:-5}"
FORK=https://github.com/fschutt/wasmer.git
unset GH_TOKEN GITHUB_TOKEN
wp_tools_branch || exit 1
sudo apt-get update -qq >/dev/null 2>&1; sudo apt-get install -y -qq clang time >/dev/null 2>&1
wp_wasixcc || { echo "RESULT | prbench | blocked | no wasixcc"; exit 0; }
export WASIXCC_WASM_EXCEPTIONS=no
B="$T/build"; P="$HERE/progs"; mkdir -p "$B"
clang -O2 -ffp-contract=off -pthread "$P/sys.c" -o "$B/sys-native" 2>"$B/e1.txt" || head -n5 "$B/e1.txt"
clang -O2 "$P/child.c" -o "$B/child-native" 2>>"$B/e1.txt"
WSYS=0
for f in "-pthread" ""; do
  if wasixcc -O2 -ffp-contract=off $f "$P/sys.c" -o "$B/sys.wasm" 2>"$B/e2.txt"; then WSYS=1; echo "RESULT | build | sys.wasm | flags '$f'"; break; else head -n8 "$B/e2.txt"; fi
done
wasixcc -O2 "$P/child.c" -o "$B/child.wasm" 2>>"$B/e2.txt"
if [ "${RD:-0}" = 1 ]; then
  clang -O2 "$P/rd.c" -o "$B/rd-native" 2>>"$B/e1.txt"
  wasixcc -O2 "$P/rd.c" -o "$B/rd.wasm" 2>>"$B/e2.txt" || head -n5 "$B/e2.txt"
  wasixcc -O2 "$P/lsdump.c" -o "$B/lsdump.wasm" 2>>"$B/e2.txt" || head -n5 "$B/e2.txt"
  clang -O2 "$P/lsdump.c" -o "$B/lsdump-native" 2>>"$B/e1.txt"
fi
[ "$WSYS" = 1 ] || { echo "RESULT | prbench | blocked | sys.wasm did not build"; exit 0; }

echo "=================== the two builds"
git clone -q --no-checkout "$FORK" "$T/src" 2>&1 | tail -n 2
git -C "$T/src" fetch -q origin "$PR_SHA" 2>&1 | tail -n 2
for v in PR_SHA2 PR_SHA3; do [ -n "${!v:-}" ] && git -C "$T/src" fetch -q origin "${!v}" 2>&1 | tail -n 2; done
git -C "$T/src" checkout -q "$BASE" 2>&1 | tail -n 2
git -C "$T/src" submodule -q update --init --depth 1 lib/napi tests/wast/spec wasmer-test-files 2>&1 | tail -n 2
echo "RESULT | ref | stock $(git -C "$T/src" rev-parse HEAD) | branch $PR_SHA | parent of the branch $(git -C "$T/src" rev-parse "$PR_SHA^")"
git -C "$T/src" diff --stat "$BASE" "$PR_SHA" | tail -n 6 | cut -c1-150
(cd "$T/src" && rustup toolchain install --profile minimal --no-self-update >/dev/null 2>&1; echo "RESULT | rust | $(rustc --version)")
build() { # <label> <sha>: builds into $T/wasmer-<label>
  local t0=$SECONDS
  git -C "$T/src" checkout -q "$2" 2>&1 | tail -n 2
  (cd "$T/src" && timeout 3000 cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass --bin wasmer --locked > "$T/log/build-$1.log" 2>&1; echo "cargo exit $?")
  cp "$T/src/target/release/wasmer" "$T/wasmer-$1" 2>/dev/null
  echo "RESULT | build | $1 | $2 | $([ -x "$T/wasmer-$1" ] && stat -c %s "$T/wasmer-$1" || echo none) bytes | $((SECONDS - t0)) s | $("$T/wasmer-$1" --version 2>&1 | head -n 1)"
}
build stock "$BASE"
build branch "$PR_SHA"
# PR_SHA2 and PR_SHA3 (optional): more heads built and measured next to the first, as wasmer-branch2 and wasmer-branch3 (a comparison of two stages of one branch)
EXTRA=()
for n in 2 3; do
  v="PR_SHA$n"
  if [ -n "${!v:-}" ]; then build "branch$n" "${!v}"; [ -x "$T/wasmer-branch$n" ] && EXTRA+=("$T/wasmer-branch$n"); fi
done
[ -x "$T/wasmer-stock" ] && [ -x "$T/wasmer-branch" ] || { tail -n 20 "$T/log/build-branch.log" | cut -c1-200; echo "RESULT | prbench | blocked | a build failed"; exit 0; }
git -C "$T/src" checkout -q "$BASE" 2>&1 | tail -n 1

echo "=================== system calls: stock-cranelift is stock, cranelift is the branch"
export ENGINE_STORE="$T/wasmer-branch" ENGINE_STOCK="$T/wasmer-stock" SYS_NATIVE="$B/sys-native" SYS_WASM="$B/sys.wasm" CHILD_NATIVE="$B/child-native"
export WORK="$T/work" HOMES="$T/homes" WP_OUT="$OUTD" SYS_ENGINES="${SYS_ENGINES:-native stock-cranelift cranelift}" ROUNDS="${SYS_ROUNDS:-5}" BUDGET_S=2400
mkdir -p "$WORK" "$HOMES"; cp "$B/child.wasm" "$WORK/child.wasm"; cp "$B/child-native" "$WORK/child-native"
# SKIP_SYS=1 skips the suite; SYS_CASES="open stat read write big" runs only those groups of sys.c (read: read4k pread4k; write: write4k; big: read1m write1m; open: open_close open_missing dup_close lseek fstat; readdir: readdir10k readdir10k_stat)
if [ "${SKIP_SYS:-0}" != 1 ]; then python3 -I "$HERE/bench.py" sys 2>&1 | tee "$OUTD/prbench-sys.txt"; fi
echo "RESULT | step time | sys done | $((SECONDS - START)) s"

echo "=================== workloads on a real tree"
TREE="$T/tree"
git -C "$T/src" worktree add -q --detach "$TREE" "$BASE" 2>&1 | tail -n 1
echo "RESULT | tree | $(find "$TREE" -type f | wc -l) files, $(find "$TREE" -type d | wc -l) folders, $(du -sm "$TREE" | cut -f1) MB, $(find "$TREE" -name Cargo.toml | wc -l) Cargo.toml"
toolurl() { python3 -I -c 'import json,sys; print(next(t["url"] for t in json.load(open(sys.argv[1]))["tools"] if t["name"] == sys.argv[2]))' "$TB/libs/azci-tools/tools.json" "$1"; }
for t in find grep tar coreutils; do get "$T/dl/$t.webc" "$(toolurl "$t")" || echo "RESULT | workload | $t | download failed"; done
(cd "$T/dl" && mkdir -p cargo && cd cargo && get_npm @ai-ecoverse/wasi-cargo@0.99.0-6 && tar -xzf ./*.tgz)
C="$T/dl/cargo/package"; mkdir -p "$T/home" "$T/tmp"
# wl <label> <engine file|native> <command words...>: one warm-up, then ROUNDS rounds; prints the median wall time and the md5 of the output
# (WL_FILE: a file the command writes, its md5 is printed too). For native the words are the command itself.
wl() {
  local label="$1" eng="$2"; shift 2
  local name; name="$(basename "$eng")"
  local out="$T/wl-$label-$name.out" i ts="" a b code
  local run=("$eng" run --cranelift "$@")
  [ "$eng" = native ] && run=("$@")
  local home="$T/home-$name"
  WASMER_DIR="$home" WASMER_CACHE_DIR="$home/cache" timeout 900 "${run[@]}" > "$out" 2> "$out.err"; code=$?
  if [ $code -ne 0 ]; then echo "RESULT | workload | $label | $name | FAIL exit $code | $(head -c 600 "$out.err" | tr '\n' ' ')"; return; fi
  for i in $(seq 1 "$ROUNDS"); do
    a=$(date +%s.%N)
    WASMER_DIR="$home" WASMER_CACHE_DIR="$home/cache" timeout 900 "${run[@]}" > "$out" 2> "$out.err"
    b=$(date +%s.%N)
    ts="$ts $(awk -v a="$a" -v b="$b" 'BEGIN{printf "%.3f", b - a}')"
  done
  echo "RESULT | workload | $label | $name | $(echo "$ts" | tr ' ' '\n' | grep . | sort -n | awk '{v[NR]=$1} END{printf "median %.3f s of %d (min %.3f, max %.3f)", v[int((NR+1)/2)], NR, v[1], v[NR]}') | output md5 $(sort "$out" | md5sum | cut -c1-12), $(wc -l < "$out") lines${WL_FILE:+ | file md5 $(md5sum "$WL_FILE" | cut -c1-12), $(stat -c %s "$WL_FILE") bytes}"
}
SRC="$T/src"
mkdir -p "$T/tarout"
# the tree of cargo metadata is the checkout with its submodules; check that cargo itself reads it
(cd "$SRC" && cargo metadata --no-deps --offline --format-version 1 > "$T/meta-native.json" 2> "$T/meta-native.err"; echo "RESULT | workload | cargo metadata native check | exit $? | $(head -c 300 "$T/meta-native.err" | tr '\n' ' ') | $(wc -c < "$T/meta-native.json") bytes")
if [ "${RD:-0}" = 1 ]; then
  echo "=================== readdir: a folder of 10000 files, a folder of 12, a folder with every kind of entry"
  sudo apt-get install -y -qq strace >/dev/null 2>&1
  RDT="$T/rdtree"; mkdir -p "$RDT/d10k" "$RDT/d12" "$RDT/mixed/sub"
  python3 -I - "$RDT" <<'PYF'
import os, sys
r = sys.argv[1]
for i in range(10000):
    open("%s/d10k/f%05d.txt" % (r, i), "w").close()
for i in range(1, 13):
    open("%s/d12/p%02d.txt" % (r, i), "w").close()
for n in ("a.txt", "b.txt", "C.txt", "z.rs", "\u00e9t\u00e9.txt"):
    open("%s/mixed/%s" % (r, n), "w").write("x")
os.symlink("a.txt", r + "/mixed/link")
os.symlink("nowhere", r + "/mixed/dangling")
os.mkfifo(r + "/mixed/fifo")
PYF
  rdeng() { # <label> <engine> : strace counts of one pass over d12, the dump of mixed, rd on d10k
    local label="$1" eng="$2" home="$T/home-rd-$1"
    strace -f -e trace=statx,newfstatat,getdents64,openat -o "$T/rd12-$label.st" env WASMER_DIR="$home" "$eng" run --cranelift "$B/rd.wasm" --volume "$RDT:/a" -- /a/d12 1 > /dev/null 2>&1
    echo "RESULT | readdir | $label | one pass over a folder of 12 files, host calls that name /a/d12: statx $(grep -c 'statx.*d12' "$T/rd12-$label.st"), getdents64 $(grep -c 'getdents64' "$T/rd12-$label.st") | all statx of the process $(grep -c statx "$T/rd12-$label.st")"
    env WASMER_DIR="$home" "$eng" run --cranelift "$B/lsdump.wasm" --volume "$RDT:/a" -- /a/mixed > "$T/lsdump-$label.txt" 2>&1
    echo "RESULT | readdir | $label | lsdump of the mixed folder | $(tail -n 1 "$T/lsdump-$label.txt") | md5 of the dump $(md5sum < "$T/lsdump-$label.txt" | cut -c1-12), $(wc -l < "$T/lsdump-$label.txt") lines"
  }
  rdeng stock "$T/wasmer-stock"; rdeng branch "$T/wasmer-branch"
  for e in "${EXTRA[@]}"; do rdeng "$(basename "$e" | sed 's/^wasmer-//')" "$e"; done
  for lab in branch $(for e in "${EXTRA[@]}"; do basename "$e" | sed 's/^wasmer-//'; done); do
    if cmp -s "$T/lsdump-stock.txt" "$T/lsdump-$lab.txt"; then echo "RESULT | readdir | the dump of the mixed folder is byte for byte the same on stock and on $lab (names, d_type, d_ino, st_ino)"; else echo "RESULT | readdir | the dumps of stock and $lab DIFFER:"; diff "$T/lsdump-stock.txt" "$T/lsdump-$lab.txt" | head -n 20 | cut -c1-160; fi
  done
  "$B/lsdump-native" "$RDT/mixed" | grep -v '^entries' | awk '{print $1}' | sort > "$T/lsdump-native-names.txt"
  grep -v '^entries' "$T/lsdump-branch.txt" | awk '{print $1}' | sort > "$T/lsdump-branch-names.txt"
  echo "RESULT | readdir | names of the mixed folder, native against the branch: $(cmp -s "$T/lsdump-native-names.txt" "$T/lsdump-branch-names.txt" && echo equal || echo DIFFERENT) ($(wc -l < "$T/lsdump-native-names.txt") names; the numbers of d_type differ between Linux and WASI and are not compared)"
  for eng in native "$T/wasmer-stock" "$T/wasmer-branch" "${EXTRA[@]}"; do
    if [ "$eng" = native ]; then
      wl "rd 20 passes d10k names" native "$B/rd-native" "$RDT/d10k" 20
      wl "rd 5 passes d10k stat" native "$B/rd-native" "$RDT/d10k" 5 s
      wl "ls -R lib" native ls -R "$TREE/lib"
    else
      wl "rd 20 passes d10k names" "$eng" "$B/rd.wasm" --volume "$RDT:/a" -- /a/d10k 20
      wl "rd 5 passes d10k stat" "$eng" "$B/rd.wasm" --volume "$RDT:/a" -- /a/d10k 5 s
      wl "ls -R lib" "$eng" "$T/dl/coreutils.webc" --entrypoint ls --volume "$TREE:/t" -- -R /t/lib
    fi
  done
fi
for eng in native "$T/wasmer-stock" "$T/wasmer-branch" "${EXTRA[@]}"; do
  n="$(basename "$eng")"
  if [ "$eng" = native ]; then
    wl "find -type f" native find "$TREE" -type f
    wl "grep -r -c fn" native grep -r -c fn "$TREE/lib"
    WL_FILE="$T/tarout/native.tar" wl "tar -cf file lib" native tar -cvf "$T/tarout/native.tar" -C "$TREE" lib
    wl "cargo metadata --no-deps" native cargo metadata --no-deps --offline --format-version 1 --manifest-path "$SRC/Cargo.toml"
  else
    wl "find -type f" "$eng" "$T/dl/find.webc" --entrypoint find --volume "$TREE:/t" -- /t -type f
    wl "grep -r -c fn" "$eng" "$T/dl/grep.webc" --entrypoint grep --volume "$TREE:/t" -- -r -c fn /t/lib
    WL_FILE="$T/tarout/$n.tar" wl "tar -cf file lib" "$eng" "$T/dl/tar.webc" --entrypoint tar --volume "$TREE:/t" --volume "$T/tarout:/o" -- -cvf "/o/$n.tar" -C /t lib
    wl "cargo metadata --no-deps" "$eng" "$C/bin/cargo.wasm" --volume "$C:/cargo" --volume "$SRC:/s" --volume "$T/home:/home" --volume "$T/tmp:/tmp" \
      --env HOME=/home --env CARGO_HOME=/home/cargo --env TMPDIR=/tmp --env RUSTC_BOOTSTRAP=1 -- metadata --no-deps --offline --format-version 1 --manifest-path /s/Cargo.toml
  fi
done
echo "RESULT | prbench | done | $((SECONDS - START)) s"
