#!/usr/bin/env bash
# tools-matrix.sh: the tools of the store with a real workload, the same command line native and in WASM on the same runner.
#   scripts/remote.sh run <branch> ubuntu-24.04 'STORE_RUN=49031139167 bash libs/azci-tools/wasmer-perf/tools-matrix.sh' --lineage wperf-tmatrix --artifacts $'azci-out/wasmer-perf/*'
#   Arm: ubuntu-22.04-arm with STORE_RUN=49030057482 and BUILT_RUN=<run of an x86 matrix>: awk.wasm and jq.wasm are built by wasixcc (x86-64 only) and run unchanged on Arm.
# Settings: ONLY="find grep" (ids or groups), ROUNDS (3), STRACE (1), BUDGET_S (5000), NTO and WTO (time limit of one run, 300 and 900 s).
# For every row: the native time (median of ROUNDS after a warm-up), the WASM time (median of ROUNDS after the first run, which is the cold one and
# compiles the module), the ratio, whether the md5 of the output is equal, and where the time goes on the host: `strace -c -f` of a separate run
# (the counts are exact, the time column is system time in the call, a blocked futex shows little). Rows with SIZES=1 also get the size of the reads
# and writes and the number of lseek calls that precede a read (strace -f of the first SIZE_S seconds).
# The tree is the checkout of Wasmer v7.6.0 (5684dea) at /t, the scratch files are in /a, both mounted in WASM at the same path, so that the command lines are equal.
# What differs between "native" and "WASM" is said in the NOTE of the row: some tools are another program (GNU find against uutils find) or another version.
# Nothing here uploads anything. Output: lines "RESULT | tmatrix | ..." and azci-out/wasmer-perf/tmatrix.tsv.
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
set -uo pipefail
. "$HERE/common.sh"
wp_setup tmatrix
wp_tools_branch || exit 1
STORE_RUN="${STORE_RUN:-49031139167}"; GRIT_RUN="${GRIT_RUN:-48910062516}"; BUILT_RUN="${BUILT_RUN:-}"
PERF_RUN="${PERF_RUN-$([ "$(uname -m)" = x86_64 ] && echo 49294354965 || echo 49294393705)}"
ROUNDS="${ROUNDS:-3}"; STRACE="${STRACE:-1}"; BUDGET_S="${BUDGET_S:-5000}"; NTO="${NTO:-300}"; WTO="${WTO:-900}"; STO="${STO:-240}"; SIZE_S="${SIZE_S:-60}"
ONLY="${ONLY:-}"
export WASMER_DIR="$T/home"
mkdir -p "$T/o" "$T/bin" "$OUTD/built"
wp_engine "$STORE_RUN" "$T/engine-store" || exit 1; W="$WP_ENGINE_FILE"
ARCH="$(uname -m)"

# --- downloads while GH_TOKEN is still set
GRITW=""
if gh run download "$GRIT_RUN" --repo fschutt/azul -n remote-Linux -D "$T/grit" > "$T/log/dl-grit.log" 2>&1; then GRITW="$(find "$T/grit" -name grit.wasm | head -n 1)"; fi
echo "RESULT | tmatrix | grit.wasm | run $GRIT_RUN | ${GRITW:-not found} | $([ -n "$GRITW" ] && stat -c %s "$GRITW" || echo 0) bytes"
if [ -n "$BUILT_RUN" ]; then
  gh run download "$BUILT_RUN" --repo fschutt/azul -n remote-Linux -D "$T/builtdl" > "$T/log/dl-built.log" 2>&1
  for f in awk.wasm jq.wasm rd.wasm; do p="$(find "$T/builtdl" -name "$f" | head -n 1)"; [ -n "$p" ] && cp "$p" "$T/bin/$f"; done
  echo "RESULT | tmatrix | built wasm of run $BUILT_RUN | $(ls "$T/bin" | tr '\n' ' ')"
fi
PERF_ENG=""
if [ -n "$PERF_RUN" ]; then wp_engine "$PERF_RUN" "$T/engine-perf" > "$T/log/perf-engine.log" 2>&1 && PERF_ENG="$WP_ENGINE_FILE"; echo "RESULT | tmatrix | perf engine | run $PERF_RUN | ${PERF_ENG:-not found}"; fi
unset GH_TOKEN GITHUB_TOKEN

sudo apt-get update -qq >/dev/null 2>&1
sudo apt-get install -y -qq strace bison time >/dev/null 2>&1
echo "RESULT | tmatrix | native tools | $(grep --version | head -n 1) | $(sed --version | head -n 1) | $(tar --version | head -n 1) | $(gzip --version | head -n 1) | $(find --version | head -n 1) | $(bash --version | head -n 1 | cut -c1-40) | $(python3 --version) | node $(node --version 2>/dev/null) | $(curl --version | head -n 1 | cut -c1-30) | $(git --version) | strace $(strace -V 2>&1 | head -n 1)"

toolurl() { python3 -I -c 'import json,sys; print(next(t["url"] for t in json.load(open(sys.argv[1]))["tools"] if t["name"] == sys.argv[2]))' "$TB/libs/azci-tools/tools.json" "$1"; }
for t in python bash coreutils grep sed tar node-quickjs clang find curl gzip; do
  wp_get "$T/dl/$t.webc" "$(toolurl "$t")" && echo "RESULT | tmatrix | store tool | $t | $(stat -c %s "$T/dl/$t.webc") bytes" || echo "RESULT | tmatrix | store tool | $t | download failed"
done
(cd "$T/dl" && mkdir -p rust cargo && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
(cd "$T/dl/cargo" && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
R="$T/dl/rust/package"; C="$T/dl/cargo/package"
rustup toolchain install 1.98.1 --profile minimal --no-self-update -t wasm32-wasip1 >/dev/null 2>&1

# --- the tree and the data
sudo mkdir -p /t /a && sudo chown "$(id -u):$(id -g)" /t /a
git init -q /t && git -C /t remote add origin https://github.com/wasmerio/wasmer.git
git -C /t fetch -q --depth 40 origin 5684dea91d0d2d70d13ba667b77dcb2ff5ea123c 2>&1 | tail -n 2
git -C /t checkout -q FETCH_HEAD 2>&1 | tail -n 2
[ -f /t/Cargo.toml ] || { echo "RESULT | tmatrix | tree | FAILED | no checkout of 5684dea in /t, every row on the tree would be empty"; exit 1; }
git -C /t config user.name perf; git -C /t config user.email perf@example.com
echo "RESULT | tmatrix | tree | $(git -C /t rev-parse --short=10 HEAD) | $(find /t -type f -not -path '/t/.git/*' | wc -l) files, $(find /t -type d -not -path '/t/.git/*' | wc -l) folders, $(du -sm --exclude=.git /t | cut -f1) MB, .git $(du -sm /t/.git | cut -f1) MB | lib/: $(find /t/lib -type f | wc -l) files, $(find /t/lib -name '*.rs' | wc -l) .rs"
find /t/lib -name '*.rs' -size +30k | grep -v ' ' | LC_ALL=C sort | head -n 40 > /a/big.list
find /t/lib -name '*.rs' -size -40k -size +1k | grep -v ' ' | LC_ALL=C sort | head -n 300 > /a/small.list
mkdir -p /a/sedset /a/sedi-nat /a/sedi-wasm
i=0; NAMES=""; while read -r f; do i=$((i + 1)); n="$(printf 'f%04d.rs' "$i")"; cp "$f" "/a/sedset/$n"; NAMES="$NAMES $n"; done < /a/small.list
BIG="$(tr '\n' ' ' < /a/big.list)"
SEDI_NAT="$(for n in $NAMES; do printf '/a/sedi-nat/%s ' "$n"; done)"; SEDI_WASM="$(for n in $NAMES; do printf '/a/sedi-wasm/%s ' "$n"; done)"
echo "RESULT | tmatrix | data | $(wc -l < /a/big.list) big files $(cat /a/big.list | xargs cat | wc -c) bytes | $(wc -l < /a/small.list) small files for sed -i"
tar -cf /a/lib.tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 -C /t lib
gzip -n -6 -c /a/lib.tar > /a/lib.tar.gz
python3 -I - <<'PYG'
import json, random
random.seed(7)
with open("/a/big.json", "w") as f:
    json.dump([{"n": i, "s": "item-%d" % i, "t": [i % 7, i % 11, i % 13], "o": {"a": i * 3, "b": "x" * (i % 17)}} for i in range(200000)], f)
words = ["alpha", "beta", "gamma", "delta", "kernel", "engine", "thread", "socket", "buffer", "stream"]
with open("/a/words.txt", "w") as f:
    for i in range(600000):
        f.write("%s-%d\n" % (random.choice(words), random.randrange(10 ** 6)))
import os
os.makedirs("/a/d10k", exist_ok=True)
for i in range(10000):
    open("/a/d10k/file-%05d.txt" % i, "w").close()
os.makedirs("/a/www/s", exist_ok=True)
with open("/a/www/big.bin", "wb") as f:
    f.write(random.randbytes(64 * 1024 * 1024))
for i in range(1, 101):
    with open("/a/www/s/%d.txt" % i, "w") as f:
        f.write(("small file %d\n" % i) * 300)
# a small crate for rustc: many items, generics and a few formats
src = ["#![allow(dead_code)]", "use std::collections::HashMap;", "use std::fmt::Debug;"]
for k in range(150):
    src.append("pub trait T%d { fn f(&self, x: u64) -> u64; fn name(&self) -> String { format!(\"t%d\") } }" % (k, k))
    src.append("#[derive(Debug, Clone, Default)] pub struct S%d { a: u64, b: Vec<u64>, m: HashMap<String, u64> }" % k)
    src.append("impl T%d for S%d { fn f(&self, x: u64) -> u64 { let mut s = x; for v in &self.b { s = s.wrapping_mul(31).wrapping_add(*v ^ self.a); } s + self.m.len() as u64 } }" % (k, k))
    src.append("pub fn g%d<X: T%d + Debug>(x: &X, n: u64) -> u64 { (0..n).map(|i| x.f(i)).sum::<u64>() + format!(\"{:?}\", x).len() as u64 }" % (k, k))
open("/a/small.rs", "w").write("\n".join(src) + "\n")
open("/a/walk.py", "w").write("import os\nn = s = 0\nfor r, d, f in os.walk('/t'):\n    for x in f:\n        try:\n            s += os.stat(os.path.join(r, x)).st_size\n            n += 1\n        except OSError:\n            pass\nprint(n, s)\n")
PYG
cp "$HERE/progs/lang/bench.py" /a/bench.py; cp "$HERE/progs/lang/bench.js" /a/bench.js
echo "RESULT | tmatrix | data | lib.tar $(stat -c %s /a/lib.tar) bytes, lib.tar.gz $(stat -c %s /a/lib.tar.gz), big.json $(stat -c %s /a/big.json), words.txt $(stat -c %s /a/words.txt), www/big.bin $(stat -c %s /a/www/big.bin), small.rs $(wc -l < /a/small.rs) lines"
RUSTUP_TOOLCHAIN=1.98.1 rustc -vV | sed -n 1,2p | tr '\n' ' '; echo
(cd /a/www && exec python3 -m http.server 8099 --bind 127.0.0.1 > /dev/null 2>&1) & HTTP_PID=$!
sleep 1

# --- awk and jq: the same source, built here for native and (x86-64 only) for WASM with wasixcc
build_tool() { # <name> <url> <native build> <wasm build> <binary>
  local name="$1" url="$2" nb="$3" wb="$4" bin="$5" d="$T/src-$1"
  wp_get "$T/dl/$name.src" "$url" || { echo "RESULT | tmatrix | build | $name | download failed"; return; }
  mkdir -p "$d-nat" "$d-wasm"
  tar -xf "$T/dl/$name.src" -C "$d-nat" --strip-components=1
  (cd "$d-nat" && bash -c "$nb") > "$T/log/build-$name-nat.log" 2>&1 && cp "$d-nat/$bin" "$T/bin/$name-native" && echo "RESULT | tmatrix | build | $name | native built | $(stat -c %s "$T/bin/$name-native") bytes" || { echo "RESULT | tmatrix | build | $name | native FAILED"; tail -n 6 "$T/log/build-$name-nat.log" | cut -c1-200; }
  if [ -n "${WASIXCC_OK:-}" ] && [ ! -s "$T/bin/$name.wasm" ]; then
    tar -xf "$T/dl/$name.src" -C "$d-wasm" --strip-components=1
    (cd "$d-wasm" && CC=wasixcc AR=wasixar NM=wasixnm RANLIB=wasixranlib bash -c "$wb") > "$T/log/build-$name-wasm.log" 2>&1 && cp "$d-wasm/$bin" "$T/bin/$name.wasm" && echo "RESULT | tmatrix | build | $name | wasm built | $(stat -c %s "$T/bin/$name.wasm") bytes" || { echo "RESULT | tmatrix | build | $name | wasm FAILED"; tail -n 6 "$T/log/build-$name-wasm.log" | cut -c1-200; }
  fi
  [ -s "$T/bin/$name.wasm" ] && cp "$T/bin/$name.wasm" "$OUTD/built/$name.wasm"
}
WASIXCC_OK=""
if [ "$ARCH" = x86_64 ]; then
  wp_wasixcc > "$T/log/wasixcc.log" 2>&1 && { WASIXCC_OK=1; export WASIXCC_WASM_EXCEPTIONS=no; echo "RESULT | tmatrix | wasixcc | $(wasixcc --version 2>&1 | head -n 1)"; } || { echo "RESULT | tmatrix | wasixcc | FAILED"; tail -n 5 "$T/log/wasixcc.log"; }
fi
build_tool awk "https://github.com/onetrueawk/awk/archive/refs/tags/20261106.tar.gz" \
  "make -j4 CC=cc HOSTCC=cc CFLAGS='-O2 -Wno-implicit-function-declaration' YACC='bison -d'" \
  "make -j4 CC=wasixcc HOSTCC=cc CFLAGS='-O2 -Wno-implicit-function-declaration' YACC='bison -d'" a.out
build_tool jq "https://github.com/jqlang/jq/releases/download/jq-1.8.1/jq-1.8.1.tar.gz" \
  "./configure --with-oniguruma=builtin --disable-docs --disable-shared --enable-static && make -j4" \
  "./configure --host=wasm32-wasi --with-oniguruma=builtin --disable-docs --disable-shared --enable-static && make -j4" jq
# rd.c: a folder of 10000 files read to its end, native and WASM; what a readdir costs by itself, and with a stat of every entry
clang -O2 "$HERE/progs/rd.c" -o "$T/bin/rd-native" > "$T/log/rd-nat.log" 2>&1 || tail -n 3 "$T/log/rd-nat.log"
if [ -n "$WASIXCC_OK" ] && [ ! -s "$T/bin/rd.wasm" ]; then
  wasixcc -O2 "$HERE/progs/rd.c" -o "$T/bin/rd.wasm" > "$T/log/rd-wasm.log" 2>&1 && echo "RESULT | tmatrix | build | rd | wasm built | $(stat -c %s "$T/bin/rd.wasm") bytes" || { echo "RESULT | tmatrix | build | rd | wasm FAILED"; tail -n 4 "$T/log/rd-wasm.log"; }
fi
[ -s "$T/bin/rd.wasm" ] && cp "$T/bin/rd.wasm" "$OUTD/built/rd.wasm"
# the clang of the store: the sysroot it carries, and the sqlite amalgamation
CLANGSR=""; SQL=""
mkdir -p "$T/clang-pkg" "$T/csrc"
"$W" package unpack "$T/dl/clang.webc" -o "$T/clang-pkg" --format webc --overwrite > "$T/log/unpack-clang.log" 2>&1 || "$W" package unpack "$T/dl/clang.webc" --out-dir "$T/clang-pkg" >> "$T/log/unpack-clang.log" 2>&1
H="$(find "$T/clang-pkg" -name stdio.h -path '*wasm32-wasi*' 2>/dev/null | head -n 1)"; [ -n "$H" ] || H="$(find "$T/clang-pkg" -name stdio.h 2>/dev/null | head -n 1)"
[ -n "$H" ] && CLANGSR="$(dirname "$(dirname "$H")")"
wp_get "$T/csrc/sqlite.zip" https://www.sqlite.org/2024/sqlite-amalgamation-3460100.zip && python3 -I -m zipfile -e "$T/csrc/sqlite.zip" "$T/csrc" && cp "$(find "$T/csrc" -name sqlite3.c | head -n 1)" /a/sqlite3.c && SQL=/a/sqlite3.c
sudo apt-get install -y -qq clang-16 >/dev/null 2>&1 || sudo apt-get install -y -qq clang >/dev/null 2>&1
NCL="$(command -v clang-16 || command -v clang)"
echo "RESULT | tmatrix | clang | sysroot ${CLANGSR:-none} | sqlite3.c ${SQL:-none} | native $("$NCL" --version 2>&1 | head -n 1)"

# --- the machinery
declare -A SEEN
want() { [ -z "$ONLY" ] && return 0; case " $ONLY " in *" $1 "*|*" ${1%%-*} "*) return 0;; esac; return 1; }
late() { [ $((SECONDS - START)) -gt "$BUDGET_S" ]; }
timed() { local a b; a=$(date +%s%N); "$@"; LAST_CODE=$?; b=$(date +%s%N); LAST_US=$(( (b - a) / 1000 )); }
us2s() { awk -v u="$1" 'BEGIN{printf "%.3f", u / 1e6}'; }
median() { printf '%s\n' "$@" | sort -n | awk '{v[NR] = $1} END{print v[int((NR + 1) / 2)]}'; }
runpre() { [ -n "$1" ] && bash -c "$1" > /dev/null 2>&1; return 0; }
md5of() { if [ "${SORT:-}" = 1 ]; then LC_ALL=C sort "$1" | md5sum | cut -c1-12; else md5sum < "$1" | cut -c1-12; fi; }
printf 'id\ttool\tnative_s\twasm_s\tratio\tcold_s\tmd5\tnative_syscalls\thost_syscalls\ttop_count\ttop_time\tnote\n' > "$OUTD/tmatrix.tsv"
V="--volume /t:/t --volume /a:/a"

# row <id> <tool> <native command> <arguments of `wasmer run`>
#   in the strings @S@ is nat or wasm (a folder of its own for each side); env: SORT=1 (compare the sorted lines), PRE (a command before each run),
#   POST (a command whose output is compared instead of stdout), SIZES=1, NOTE, DECOMP=1 (a gzip stream: compare after gzip -d if the bytes differ), NOCMP=1 (outputs are not comparable)
row() {
  local id="$1" tool="$2" nat="$3" wasm="$4"
  LAST_ROW_OK=0
  want "$id" || return 0
  if late; then echo "RESULT | tmatrix | $id | $tool | not measured | the budget of $BUDGET_S s is used"; return 0; fi
  local o="$T/o/$id" ncmd="${nat//@S@/nat}" wcmd="${wasm//@S@/wasm}" i t0=$SECONDS
  local npre="${PRE:-}" wpre="${PRE:-}" npost="${POST:-}" wpost="${POST:-}"
  npre="${npre//@S@/nat}"; wpre="${wpre//@S@/wasm}"; npost="${npost//@S@/nat}"; wpost="${wpost//@S@/wasm}"
  local nts=() wts=() ncode wcode cold="-" nmd wmd eq nm wm ratio nsys="-" wsys="-" topc="-" topt="-" wfull
  mkdir -p "$o"
  wfull="exec \"$W\" run --cranelift $wcmd"
  runpre "$npre"; timed timeout "$NTO" bash -c "$ncmd" > "$o/nat.out" 2> "$o/nat.err"; ncode=$LAST_CODE
  for i in $(seq 1 "$ROUNDS"); do runpre "$npre"; timed timeout "$NTO" bash -c "$ncmd" > "$o/nat.out" 2> "$o/nat.err"; ncode=$LAST_CODE; nts+=("$LAST_US"); done
  [ -n "$npost" ] && bash -c "$npost" > "$o/nat.out" 2>/dev/null
  runpre "$wpre"; timed timeout "$WTO" bash -c "$wfull" > "$o/wasm.out" 2> "$o/wasm.err"; wcode=$LAST_CODE
  if [ -z "${SEEN[$tool]:-}" ]; then cold="$(us2s "$LAST_US")"; SEEN[$tool]=1; fi
  if [ "$wcode" != 0 ] && [ "$wcode" != "${OKCODE:-0}" ]; then
    echo "RESULT | tmatrix | $id | $tool | WASM FAILED exit $wcode after $(us2s "$LAST_US") s | native exit $ncode | $(tail -n 3 "$o/wasm.err" | tr '\n' ' ' | cut -c1-240)"
    return 0
  fi
  for i in $(seq 1 "$ROUNDS"); do runpre "$wpre"; timed timeout "$WTO" bash -c "$wfull" > "$o/wasm.out" 2> "$o/wasm.err"; wcode=$LAST_CODE; wts+=("$LAST_US"); done
  [ -n "$wpost" ] && bash -c "$wpost" > "$o/wasm.out" 2>/dev/null
  nm="$(median "${nts[@]}")"; wm="$(median "${wts[@]}")"
  ratio="$(awk -v a="$nm" -v b="$wm" 'BEGIN{if (a > 0) printf "%.1f", b / a; else print "-"}')"
  nmd="$(md5of "$o/nat.out")"; wmd="$(md5of "$o/wasm.out")"
  if [ "${NOCMP:-}" = 1 ]; then eq="not compared"; elif [ "$nmd" = "$wmd" ]; then eq="equal $nmd"; else
    eq="DIFFERENT native $nmd ($(wc -c < "$o/nat.out") bytes) wasm $wmd ($(wc -c < "$o/wasm.out") bytes)"
    if [ "${DECOMP:-}" = 1 ]; then eq="$eq; after gzip -d: native $(gzip -dc < "$o/nat.out" 2>/dev/null | md5sum | cut -c1-12) wasm $(gzip -dc < "$o/wasm.out" 2>/dev/null | md5sum | cut -c1-12)"; fi
  fi
  if [ "$STRACE" = 1 ] && command -v strace >/dev/null 2>&1; then
    runpre "$npre"; timeout -s INT "$STO" strace -f -c -o "$o/nat.st" bash -c "$ncmd" > /dev/null 2>&1
    runpre "$wpre"; timeout -s INT "$STO" strace -f -c -o "$o/wasm.st" bash -c "$wfull" > /dev/null 2>&1
    pkill -f -- "$W run" 2>/dev/null; sleep 1
    local nl wl
    nl="$(python3 -I "$HERE/progs/strace-top.py" "$o/nat.st" 3)"; wl="$(python3 -I "$HERE/progs/strace-top.py" "$o/wasm.st" 3)"
    nsys="${nl%% calls*}"; wsys="${wl%% calls*}"
    topc="$(echo "$wl" | sed -n 's/.*| count: \(.*\) | time: .*/\1/p')"; topt="$(echo "$wl" | sed -n 's/.*| time: //p')"
    echo "RESULT | tmatrix | $id | strace native | $nl"
    echo "RESULT | tmatrix | $id | strace engine | $wl"
  fi
  echo "RESULT | tmatrix | $id | $tool | native $(us2s "$nm") s | wasm $(us2s "$wm") s | ratio ${ratio}x | cold first run $cold s | output $eq | exit native $ncode wasm $wcode | rounds native $(printf '%s ' "${nts[@]}" | awk '{for(i=1;i<=NF;i++) printf "%.2f ", $i/1e6}')wasm $(printf '%s ' "${wts[@]}" | awk '{for(i=1;i<=NF;i++) printf "%.2f ", $i/1e6}')| ${NOTE:-}"
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$id" "$tool" "$(us2s "$nm")" "$(us2s "$wm")" "$ratio" "$cold" "$eq" "$nsys" "$wsys" "$topc" "$topt" "${NOTE:-}" >> "$OUTD/tmatrix.tsv"
  if [ "${SIZES:-}" = 1 ] && command -v strace >/dev/null 2>&1; then
    local TR="trace=read,pread64,write,pwrite64,lseek,readv,writev"
    runpre "$npre"; timeout -s INT "$SIZE_S" strace -f -s 0 -e "$TR" -o "$o/nat.sz" bash -c "$ncmd" > /dev/null 2>&1
    runpre "$wpre"; timeout -s INT "$SIZE_S" strace -f -s 0 -e "$TR" -o "$o/wasm.sz" bash -c "$wfull" > /dev/null 2>&1
    pkill -f -- "$W run" 2>/dev/null; sleep 1
    echo "RESULT | tmatrix | $id | sizes native | $(python3 -I "$HERE/progs/strace-sizes.py" "$o/nat.sz")"
    echo "RESULT | tmatrix | $id | sizes engine | $(python3 -I "$HERE/progs/strace-sizes.py" "$o/wasm.sz")"
  fi
  LAST_ROW_OK=1
  echo "RESULT | step time | row $id | $((SECONDS - t0)) s | $((SECONDS - START)) s since the start"
}

P_FIND="$T/dl/find.webc"; P_GREP="$T/dl/grep.webc"; P_TAR="$T/dl/tar.webc"; P_GZ="$T/dl/gzip.webc"; P_SED="$T/dl/sed.webc"; P_CU="$T/dl/coreutils.webc"
P_PY="$T/dl/python.webc"; P_BASH="$T/dl/bash.webc"; P_QJS="$T/dl/node-quickjs.webc"; P_CURL="$T/dl/curl.webc"; P_CLANG="$T/dl/clang.webc"
WINFO="the WASM side is uutils findutils 0.10.1, the native side GNU find"
echo "=================== rows"
# find and grep, tar, gzip: the store's tools on the tree
NOTE="$WINFO" SORT=1 SIZES=1 row find-type find "find /t -type f" "$P_FIND --entrypoint find $V -- /t -type f"
NOTE="$WINFO; -size needs a stat of every file" SORT=1 row find-size find "find /t -type f -size +8k" "$P_FIND --entrypoint find $V -- /t -type f -size +8k"
NOTE="GNU grep 3.12 in WASM, the runner has GNU grep" SORT=1 SIZES=1 row grep-count grep "grep -r -c fn /t/lib" "$P_GREP --entrypoint grep $V -- -r -c fn /t/lib"
NOTE="GNU grep 3.12 in WASM" SORT=1 row grep-lines grep "grep -rn --include=*.rs unsafe /t/lib" "$P_GREP --entrypoint grep $V -- -rn --include=*.rs unsafe /t/lib"
POST='md5sum < /a/tc-@S@.tar | cut -c1-12' NOTE="GNU tar 1.35 in WASM; writes a file, because in WASM stdout is a terminal for tar (see the stdout probe)" SIZES=1 row tar-create tar "tar -cf /a/tc-@S@.tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 -C /t lib" "$P_TAR --entrypoint tar $V -- -cf /a/tc-@S@.tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 -C /t lib"
NOTE="reads a 40 MB archive in blocks" row tar-list tar "tar -tf /a/lib.tar" "$P_TAR --entrypoint tar $V -- -tf /a/lib.tar"
PRE='mkdir -p /a/xt-@S@' POST='find /a/xt-@S@ -type f -printf "%P %s\n" | LC_ALL=C sort | md5sum' NOTE="creates the files of the archive, the output is the digest of the extracted tree (names and sizes)" SIZES=1 \
  row tar-extract tar "tar -xf /a/lib.tar -C /a/xt-@S@" "$P_TAR --entrypoint tar $V -- -xf /a/lib.tar -C /a/xt-@S@"
NOTE="gzip 1.14 in WASM, 1.12 native" DECOMP=1 row gzip-c gzip "gzip -n -6 -c /a/lib.tar" "$P_GZ --entrypoint gzip $V -- -n -6 -c /a/lib.tar"
NOTE="gzip 1.14 in WASM, 1.12 native" row gzip-d gzip "gzip -dc /a/lib.tar.gz" "$P_GZ --entrypoint gzip $V -- -dc /a/lib.tar.gz"
# git: the grit.wasm of the store (C git does not build with the current wasixcc), against the git of the runner
if [ -n "$GRITW" ]; then
  GIT_ENV="--env HOME=/a --env GIT_CONFIG_NOSYSTEM=1 --env GIT_PAGER=cat --env LANG=C --env TZ=UTC"
  export GIT_CONFIG_NOSYSTEM=1 TZ=UTC LANG=C
  WTO=240 NOTE="the WASM side is grit (a Rust rewrite), the native side C git" SORT=1 row git-ls-files git "git -c safe.directory='*' -C /t ls-files" "$GRITW $V $GIT_ENV --cwd /t -- -c 'safe.directory=*' ls-files"
  WTO=240 NOTE="the WASM side is grit; a stat of every file against the index" row git-status git "git -c safe.directory='*' -C /t status --porcelain" "$GRITW $V $GIT_ENV --cwd /t -- -c 'safe.directory=*' status --porcelain"
  WTO=240 NOTE="the WASM side is grit" row git-diff git "git -c safe.directory='*' -C /t diff --name-status HEAD~5 HEAD" "$GRITW $V $GIT_ENV --cwd /t -- -c 'safe.directory=*' diff --name-status HEAD~5 HEAD"
  WTO=240 NOTE="the WASM side is grit" row git-log git "git -c safe.directory='*' -C /t log --oneline -n 30" "$GRITW $V $GIT_ENV --cwd /t -- -c 'safe.directory=*' log --oneline -n 30"
else
  echo "RESULT | tmatrix | git | not measured | grit.wasm of run $GRIT_RUN is not available"
fi
# sed, awk, jq: text work on the big files
NOTE="GNU sed 4.9 in WASM" row sed-big sed "sed -n 's/fn \\([a-z_0-9]*\\)(/FN \\1(/p' $BIG" "$P_SED --entrypoint sed $V -- -n 's/fn \\([a-z_0-9]*\\)(/FN \\1(/p' $BIG"
PRE='cp -a /a/sedset/. /a/sedi-@S@/' POST='cat /a/sedi-@S@/*.rs | md5sum' NOTE="300 small files edited in place: each gets a temporary file, a rename, a chmod" SIZES=1 \
  row sed-inplace sed "sed -i s/unsafe/UNSAFE/g $SEDI_NAT" "$P_SED --entrypoint sed $V -- -i s/unsafe/UNSAFE/g $SEDI_WASM"
if [ -x "$T/bin/awk-native" ] && [ -s "$T/bin/awk.wasm" ]; then
  NOTE="the same source (one true awk 20261106), clang for native, wasixcc for WASM" row awk-count awk "$T/bin/awk-native -F: '{n += length(\$0)} END {print NR, n}' $BIG" "$T/bin/awk.wasm $V -- -F: '{n += length(\$0)} END {print NR, n}' $BIG"
  NOTE="the same source" row awk-fields awk "$T/bin/awk-native '/fn / {c[\$2]++} END {for (k in c) n++; print n}' $BIG" "$T/bin/awk.wasm $V -- '/fn / {c[\$2]++} END {for (k in c) n++; print n}' $BIG"
else echo "RESULT | tmatrix | awk | not measured | awk.native $([ -x "$T/bin/awk-native" ] && echo built || echo missing), awk.wasm $([ -s "$T/bin/awk.wasm" ] && echo built || echo missing)"; fi
if [ -x "$T/bin/jq-native" ] && [ -s "$T/bin/jq.wasm" ]; then
  NOTE="the same source (jq 1.8.1); 25 MB of JSON, select and count" row jq-select jq "$T/bin/jq-native -M '[.[] | select(.n % 7 == 0) | .s] | length' /a/big.json" "$T/bin/jq.wasm $V -- -M '[.[] | select(.n % 7 == 0) | .s] | length' /a/big.json"
  NOTE="the same source; 200000 lines written to stdout" SIZES=1 row jq-stream jq "$T/bin/jq-native -M -c '.[]' /a/big.json" "$T/bin/jq.wasm $V -- -M -c '.[]' /a/big.json"
else echo "RESULT | tmatrix | jq | not measured | jq.native $([ -x "$T/bin/jq-native" ] && echo built || echo missing), jq.wasm $([ -s "$T/bin/jq.wasm" ] && echo built || echo missing)"; fi
# readdir by itself: a folder of 10000 files, only names and types are read; the guest asks for no stat
if [ -x "$T/bin/rd-native" ] && [ -s "$T/bin/rd.wasm" ]; then
  NOTE="rd.c: 20 passes over a folder of 10000 files, names and types only (the one-line summary of the engine's cost per entry is time / 200000)" row rd-list rd "$T/bin/rd-native /a/d10k 20" "$T/bin/rd.wasm $V -- /a/d10k 20"
  NOTE="rd.c: 5 passes, a stat of every entry" row rd-stat rd "$T/bin/rd-native /a/d10k 5 s" "$T/bin/rd.wasm $V -- /a/d10k 5 s"
else echo "RESULT | tmatrix | rd | not measured | rd-native $([ -x "$T/bin/rd-native" ] && echo built || echo missing), rd.wasm $([ -s "$T/bin/rd.wasm" ] && echo built || echo missing)"; fi
# coreutils (uutils in WASM, GNU native)
NOTE="uutils coreutils in WASM, GNU native; copies a tree: opens, reads, creates, writes" PRE='mkdir -p /a/cp-@S@' POST='find /a/cp-@S@ -type f -printf "%P %s\n" | LC_ALL=C sort | md5sum' SIZES=1 \
  row cp-r coreutils "cp -r /t/lib /a/cp-@S@/" "$P_CU --entrypoint cp $V -- -r /t/lib /a/cp-@S@/"
NOTE="uutils coreutils" row wc-l coreutils "wc -l $BIG" "$P_CU --entrypoint wc $V -- -l $BIG"
NOTE="uutils coreutils" row sha256sum coreutils "sha256sum $BIG" "$P_CU --entrypoint sha256sum $V -- $BIG"
NOTE="uutils coreutils; sorts 600000 lines" row sort coreutils "sort /a/words.txt" "$P_CU --entrypoint sort $V -- /a/words.txt"
NOTE="uutils coreutils; readdir of the whole tree" SORT=1 row ls-R coreutils "ls -R /t/lib" "$P_CU --entrypoint ls $V -- -R /t/lib"
# python and bash
NOTE="python 3.13 in WASM, the runner has python 3.12; os.walk and a stat of every file" row python-walk python "python3 /a/walk.py" "$P_PY --entrypoint python $V -- /a/walk.py"
NOTE="python 3.13 in WASM, 3.12 native; fib, a loop, a dict" row python-cpu python "python3 /a/bench.py" "$P_PY --entrypoint python $V -- /a/bench.py"
NOTE="bash in WASM against the runner's bash 5.2; only builtins" row bash-loop bash "bash -c 'i=0; while [ \$i -lt 100000 ]; do i=\$((i + 1)); done; echo \$i'" "$P_BASH --entrypoint bash $V -- -c 'i=0; while [ \$i -lt 100000 ]; do i=\$((i + 1)); done; echo \$i'"
NOTE="bash builtins: glob, test -d on every entry" row bash-glob bash "bash -c 'n=0; for f in /t/lib/*/* /t/lib/*/*/* /t/lib/*/*/*/*; do [ -d \"\$f\" ] && n=\$((n + 1)); done; echo \$n'" "$P_BASH --entrypoint bash $V -- -c 'n=0; for f in /t/lib/*/* /t/lib/*/*/* /t/lib/*/*/*/*; do [ -d \"\$f\" ] && n=\$((n + 1)); done; echo \$n'"
NOTE="quickjs in WASM, V8 (node) native: another engine, the ratio is not the cost of WASM" row node-cpu node-quickjs "node /a/bench.js" "$P_QJS --entrypoint node $V -- /a/bench.js"
# curl against a server on this machine
POST='md5sum < /a/cb-@S@.bin | cut -c1-12' NOTE="64 MB from a local server into a file; curl 8.4 in WASM" row curl-big curl "curl -sS -o /a/cb-@S@.bin http://127.0.0.1:8099/big.bin" "$P_CURL --net --entrypoint curl $V -- -sS -o /a/cb-@S@.bin http://127.0.0.1:8099/big.bin"
NOTE="100 small files in one invocation (one connection reused)" row curl-small curl "curl -s 'http://127.0.0.1:8099/s/[1-100].txt'" "$P_CURL --net --entrypoint curl -- -s 'http://127.0.0.1:8099/s/[1-100].txt'"
# cargo, rustc
RENV="--env RUSTC=/rust/bin/rustc.wasm --env RUSTC_SYSROOT=/rust --env CARGO=/cargo/bin/cargo.wasm --env HOME=/a/home --env CARGO_HOME=/a/home/cargo --env TMPDIR=/a/tmp --env PATH=/rust/bin:/cargo/bin:/bin --env RUSTC_BOOTSTRAP=1"
mkdir -p /a/home /a/tmp /a/rc-nat /a/rc-wasm
NOTE="cargo 0.99 package in WASM against the native 1.98.1 cargo; the whole workspace manifest of Wasmer" \
  row cargo-metadata cargo "RUSTUP_TOOLCHAIN=1.98.1 cargo metadata --no-deps --offline --format-version 1 --manifest-path /t/Cargo.toml" \
  "$C/bin/cargo.wasm --stack-size 33554432 $V --volume $R:/rust --volume $C:/cargo $RENV -- metadata --no-deps --offline --format-version 1 --manifest-path /t/Cargo.toml"
NOTE="a 600 line crate to wasm32-wasip1, -O1; the native rustc 1.98.1 is the same version" POST='md5sum /a/rc-@S@/libsmall.rlib /a/rc-@S@/libsmall.rmeta | cut -c1-12 | md5sum' \
  row rustc-small rustc "RUSTUP_TOOLCHAIN=1.98.1 rustc --edition 2021 --crate-type lib --crate-name small --target wasm32-wasip1 -C opt-level=1 -C codegen-units=1 --emit=metadata,link --out-dir /a/rc-@S@ /a/small.rs" \
  "$R/bin/rustc.wasm --stack-size 33554432 $V --volume $R:/rust $RENV -- --edition 2021 --crate-type lib --crate-name small --target wasm32-wasip1 -C opt-level=1 -C codegen-units=1 --emit=metadata,link --out-dir /a/rc-@S@ /a/small.rs"
# clang on sqlite3.c
if [ -n "$SQL" ] && [ -n "$CLANGSR" ]; then
  CF="-O2 -c --target=wasm32-wasi -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_THREADSAFE=0 -DSQLITE_OMIT_WAL"
  NOTE="native clang $("$NCL" --version | head -n 1 | cut -c1-40) with the sysroot of the package; the WASM clang is the clang/clang package" POST='md5sum /a/sq-@S@.o | cut -c1-12' \
    row clang-sqlite clang "$NCL $CF --sysroot=$CLANGSR $SQL -o /a/sq-@S@.o" "$P_CLANG $V --cwd /a -- $CF /a/sqlite3.c -o /a/sq-@S@.o"
  [ "$LAST_ROW_OK" = 1 ] || POST='md5sum /a/sq-@S@.o | cut -c1-12' NOTE="the same with --entrypoint clang" row clang-sqlite-ep clang "$NCL $CF --sysroot=$CLANGSR $SQL -o /a/sq-@S@.o" "$P_CLANG --entrypoint clang $V --cwd /a -- $CF /a/sqlite3.c -o /a/sq-@S@.o"
else echo "RESULT | tmatrix | clang-sqlite | not measured | sqlite ${SQL:-missing}, sysroot ${CLANGSR:-missing}"; fi
# the start of each tool: the price of one invocation, warm
NOTE="startup only; the programs are not the same version" NOCMP=1 row start-grep grep "grep --version" "$P_GREP --entrypoint grep -- --version"
NOTE="startup only" NOCMP=1 row start-sed sed "sed --version" "$P_SED --entrypoint sed -- --version"
NOTE="startup only" NOCMP=1 row start-coreutils coreutils "true" "$P_CU --entrypoint true --"
NOTE="startup only" NOCMP=1 row start-python python "python3 -c pass" "$P_PY --entrypoint python -- -c pass"
NOTE="startup only" NOCMP=1 row start-bash bash "bash -c :" "$P_BASH --entrypoint bash -- -c :"
NOTE="startup only" NOCMP=1 row start-clang clang "$NCL --version" "$P_CLANG --entrypoint clang -- --version"
# --- probes, not timings
echo "=================== probes"
# what a guest sees of its stdout: tar refuses to write an archive to a "terminal", jq colors its output
PROBE='import os, stat; print("isatty", os.isatty(1), "mode", oct(stat.S_IFMT(os.fstat(1).st_mode)))'
"$W" run --cranelift "$P_PY" --entrypoint python -- -c "$PROBE" > "$T/o/probe-file.txt" 2>&1
"$W" run --cranelift "$P_PY" --entrypoint python -- -c "$PROBE" 2>&1 | cat > "$T/o/probe-pipe.txt"
python3 -I -c "$PROBE" > "$T/o/probe-nat-file.txt" 2>&1
python3 -I -c "$PROBE" 2>&1 | cat > "$T/o/probe-nat-pipe.txt"
echo "RESULT | tmatrix | stdout probe | stdout redirected to a file: guest [$(tail -n 1 "$T/o/probe-file.txt" | cut -c1-100)] native [$(tail -n 1 "$T/o/probe-nat-file.txt")] | stdout into a pipe: guest [$(tail -n 1 "$T/o/probe-pipe.txt" | cut -c1-100)] native [$(tail -n 1 "$T/o/probe-nat-pipe.txt")]"
# the host calls behind one readdir of a folder of 12 files: the paths of statx and the getdents64 of one listing
if [ -s "$T/bin/rd.wasm" ] && command -v strace >/dev/null 2>&1; then
  mkdir -p /a/d12 && for i in 01 02 03 04 05 06 07 08 09 10 11 12; do : > "/a/d12/p$i.txt"; done
  strace -f -s 160 -e trace=statx,newfstatat,getdents64,openat,lstat,stat -o "$T/o/rd12.st" "$W" run --cranelift "$T/bin/rd.wasm" $V -- /a/d12 1 > /dev/null 2>&1
  echo "RESULT | tmatrix | readdir probe | host calls that name /a/d12 for one pass over 12 files: statx $(grep -c 'statx.*/a/d12' "$T/o/rd12.st"), newfstatat $(grep -c 'newfstatat.*/a/d12' "$T/o/rd12.st"), getdents64 $(grep -c 'getdents64' "$T/o/rd12.st"), openat $(grep -c 'openat.*/a/d12' "$T/o/rd12.st") | distinct paths statted: $(grep -o 'statx([^"]*"[^"]*"' "$T/o/rd12.st" | grep -o '"[^"]*"' | sort | uniq -c | sort -rn | head -n 4 | tr '\n' ' ')"
  grep -E 'statx.*/a/d12/p0[12]|openat.*/a/d12|getdents64' "$T/o/rd12.st" | head -n 12 | cut -c1-200 | sed 's/^/RESULT | tmatrix | readdir probe line | /'
fi
# where the host time goes for the rows that stand out: perf on the engine of PERF_RUN (frame pointers, symbols), groups of perf-classify.py
if [ -n "$PERF_ENG" ] && [ -z "$ONLY" ]; then
  echo "=================== host profiles on the engine of run $PERF_RUN"
  wp_perf_tools
  if [ -n "${PERF:-}" ]; then
    mkdir -p "$OUTD/profile"
    prof() { # <label> <command words...>
      local label="$1"; shift
      "$PERF" record -F 499 --call-graph fp -o "$T/perf-$label.data" -- "$@" > "$T/log/perf-$label.out" 2>&1
      echo "RESULT | tmatrix | profile | $label | perf exit $? | $("$PERF" report -i "$T/perf-$label.data" --stdio -g none --sort dso 2>/dev/null | grep -E '^# Samples' | head -n 1)"
      "$PERF" report -i "$T/perf-$label.data" --stdio -g none --no-children --sort dso,sym -F overhead,dso,sym 2>/dev/null | grep -v -E '^#|^$' > "$OUTD/profile/$label.report.txt"
      echo "--- profile $label: groups"
      python3 -I "$HERE/perf-classify.py" "$OUTD/profile/$label.report.txt" 6 | cut -c1-170
      "$PERF" script -i "$T/perf-$label.data" -F comm,tid,ip,sym,dso 2>/dev/null > "$T/perf-$label.script"
      echo "--- profile $label: top frames and folded stacks"
      python3 -I "$HERE/perf-fold.py" "$T/perf-$label.script" "$OUTD/profile/$label.folded.txt" 25 | cut -c1-230
    }
    prof bash-loop "$PERF_ENG" run --cranelift "$P_BASH" --entrypoint bash $V -- -c 'i=0; while [ $i -lt 30000 ]; do i=$((i + 1)); done; echo $i'
    # who calls mmap, munmap and mprotect: the tracepoints with call graphs
    for sc in mmap munmap mprotect; do
      "$PERF" record -e "syscalls:sys_enter_$sc" --call-graph fp -o "$T/perf-sc-$sc.data" -- "$PERF_ENG" run --cranelift "$P_BASH" --entrypoint bash $V -- -c 'i=0; while [ $i -lt 3000 ]; do i=$((i + 1)); done; echo $i' > "$T/log/perf-sc-$sc.out" 2>&1
      echo "RESULT | tmatrix | profile | bash-loop $sc callers | $("$PERF" report -i "$T/perf-sc-$sc.data" --stdio -g none --sort sym 2>/dev/null | grep -E '^# (Samples|Event count)' | head -n 2 | tr '\n' ' ')"
      "$PERF" report -i "$T/perf-sc-$sc.data" --stdio --no-children --sort sym -g caller,0.5,callee,function,percent --max-stack 16 2>/dev/null | grep -v '^#' | grep -v '^$' | head -n 40 | cut -c1-200 | sed "s/^/RESULT | tmatrix | profile line | $sc callers | /"
    done
    [ -x "$T/bin/jq-native" ] && [ -s "$T/bin/jq.wasm" ] && prof jq-stream "$PERF_ENG" run --cranelift "$T/bin/jq.wasm" $V -- -M -c '.[]' /a/big.json
    [ -s "$T/bin/rd.wasm" ] && prof rd-list "$PERF_ENG" run --cranelift "$T/bin/rd.wasm" $V -- /a/d10k 5
    prof find-type "$PERF_ENG" run --cranelift "$P_FIND" --entrypoint find $V -- /t -type f
    prof grep-count "$PERF_ENG" run --cranelift "$P_GREP" --entrypoint grep $V -- -r -c fn /t/lib
  fi
fi
kill "$HTTP_PID" 2>/dev/null
echo "=================== the table"
column -t -s "$(printf '\t')" "$OUTD/tmatrix.tsv" | cut -c1-260
echo "RESULT | tmatrix | done | $((SECONDS - START)) s"
