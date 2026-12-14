#!/usr/bin/env bash
# compress-bench.sh: how well do the real objects of the tool store compress, and how fast do they unpack?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=49009590126 [ARTIFACT_RUN="<run of artifact-llvm.sh> <another run, other architecture>"] bash libs/azci-tools/experiments/compress-bench.sh' --lineage azci-exp
# Objects: the store rustc.wasm and cargo.wasm (the npm packages of the store), the webc packages of tools.json (python, node, clang, coreutils, bash, curl, tar,
# grep), the patched Wasmer of the run $WASMER_RUN (x86_64), the release Wasmer 7.6.0 for aarch64 (as a stand-in for the patched one), and the Cranelift
# artifacts that the engine writes for rustc.wasm and cargo.wasm. EXTRA="name=path ..." adds more (the LLVM artifacts of another run's script).
# Codecs and the numbers: see compress-bench.py. Nothing is kept or uploaded.
# PARTS="table pack" (the default) runs both; PARTS=pack runs only the writer of the store (azci tool pack), PARTS=table only the codec table. The runner stops a job after 120 minutes.
# ARTIFACT_RUN artifacts: the 3 largest and the 2 smallest of each run are the sample (the table and the writer see the same objects).
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-compress"
mkdir -p "$T"/{dl,obj,tmp,home}
KEEP_TOKEN="${GH_TOKEN:-}"
PARTS="${PARTS:-table pack}"
want_part() { case " $PARTS " in *" $1 "*) return 0 ;; *) return 1 ;; esac; }
unset GH_TOKEN GITHUB_TOKEN
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
echo "RESULT | machine | $(uname -m) | $(nproc) cpus | $(free -g | awk '/Mem/{print $2" GB"}') | $(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2; exit}')"
sudo apt-get install -y -qq zstd brotli xz-utils python3-zstandard >/dev/null 2>&1
echo "zstd: $(zstd --version | head -n 1) | brotli: $(brotli --version) | xz: $(xz --version | head -n 1)"
O="$T/obj"
REPO="$(cd "$HERE/../../.." && pwd)"
(cd "$T/dl" && mkdir -p rust cargo && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
(cd "$T/dl/cargo" && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
ln -sf "$T/dl/rust/package/bin/rustc.wasm" "$O/rustc.wasm"; ln -sf "$T/dl/cargo/package/bin/cargo.wasm" "$O/cargo.wasm"
python3 -I - "$HERE/../tools.json" "$T/dl" <<'PYX' > "$T/webc.list"
import json, sys
for t in json.load(open(sys.argv[1]))["tools"]:
    if t["name"] in ("python", "node", "clang", "coreutils", "bash", "curl", "tar", "grep") and t.get("url"):
        print(t["name"], t["url"], t["sha256"])
PYX
while read -r n u s; do
  get "$T/dl/$n.webc" "$u" && [ "$(sha256sum "$T/dl/$n.webc" | cut -d' ' -f1)" = "$s" ] && ln -sf "$T/dl/$n.webc" "$O/$n.webc" || echo "no $n"
done < "$T/webc.list"
if [ -n "${WASMER_RUN:-}" ] && GH_TOKEN="$KEEP_TOKEN" gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/dl/patched" >/dev/null 2>&1; then
  W="$(find "$T/dl/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$W"; ln -sf "$W" "$O/wasmer-x86_64-patched"
fi
[ -x "${W:-}" ] || { get "$T/dl/stock.tar.gz" "$(bash "$(dirname "${BASH_SOURCE[0]}")/../pins.sh" wasmer-url)"; mkdir -p "$T/dl/stock"; tar -xzf "$T/dl/stock.tar.gz" -C "$T/dl/stock"; W="$T/dl/stock/bin/wasmer"; }
get "$T/dl/arm.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-aarch64.tar.gz && mkdir -p "$T/dl/arm" && tar -xzf "$T/dl/arm.tar.gz" -C "$T/dl/arm" && ln -sf "$T/dl/arm/bin/wasmer" "$O/wasmer-aarch64-release"
"$W" --version
if want_part table; then
echo "=================== the Cranelift artifacts the engine writes (a fresh cache folder; rustc compiles once, about a minute)"
export WASMER_DIR="$T/home"
RSYS="$T/dl/rust/package"
t0=$SECONDS
"$W" run "$O/rustc.wasm" --stack-size 33554432 --volume "$RSYS:/rust" --env RUSTC_SYSROOT=/rust -- --version 2>&1 | tail -n 1
"$W" run "$O/cargo.wasm" -- --version 2>&1 | tail -n 1
echo "artifacts after $((SECONDS - t0)) s: $(find "$WASMER_DIR/cache" -type f -name '*.bin' -exec ls -l {} \; | awk '{printf "%s %d bytes; ", $NF, $5}' | sed "s|$WASMER_DIR/cache/||g")"
i=0
for f in $(find "$WASMER_DIR/cache" -type f -name '*.bin' | sort); do
  sz="$(stat -c %s "$f")"
  if [ "$sz" -gt 300000000 ]; then ln -sf "$f" "$O/rustc.cranelift-artifact"; else ln -sf "$f" "$O/cargo.cranelift-artifact"; fi
done
fi
for id in ${ARTIFACT_RUN:-}; do # one run per architecture, separated by spaces
  if GH_TOKEN="$KEEP_TOKEN" gh run download "$id" --repo fschutt/azul -n remote-Linux -D "$T/dl/llvm-artifacts-$id" >/dev/null 2>&1; then
    # the 3 largest and the 2 smallest of this run (a run has 21 artifacts; the rule of a kind does not need them all)
    mapfile -t all < <(find "$T/dl/llvm-artifacts-$id" -name '*.llvm.wasmu' -printf '%s %p\n' | sort -n | cut -d' ' -f2-)
    pick=("${all[@]:0:2}" "${all[@]: -3}")
    for f in "${pick[@]}"; do ln -sf "$f" "$O/$id-$(basename "$f" | sed 's/\.wasmu$//')-artifact"; done
    echo "LLVM artifacts of run $id: ${#all[@]}, sampled ${#pick[@]}"
  else echo "no files of run $id"; fi
done
echo "=================== the objects"
for f in "$O"/*; do printf '%-34s %12d bytes\n' "$(basename "$f")" "$(stat -L -c %s "$f")"; done
if want_part table; then
echo "=================== azlin-compress (the AZC1 container, libs/compress) on the same objects: examples/bench.rs, idle preset, 4 threads, one file per line"
if [ -d "$REPO/libs/compress" ]; then
  (cd "$REPO" && cargo build --release -p azlin-compress --example bench > "$T/bench-build.log" 2>&1; echo "bench build: cargo exit $?"; grep -a -m3 '^error' "$T/bench-build.log" | cut -c1-200)
  AB="$(find "${CARGO_TARGET_DIR:-$REPO/target}" -path '*release/examples/bench' -type f -perm -u+x 2>/dev/null | head -n 1)"
  if [ -x "${AB:-}" ]; then
    echo "| label | files | MB | AZL1 today | AZC1 saving | p10 / median / p90 | encode MB/s | decode MB/s | transformed |"
    for f in "$O"/*; do
      n="$(basename "$f")"
      /usr/bin/time -f "RESULT | azc1 | $n | peak %M KB, %e s wall" timeout 1800 "$AB" idle 4 "$n" "$(readlink -f "$f")" 2>&1 | grep -a -E '^\||RESULT' | cut -c1-240
    done
  else echo "RESULT | azc1 | no bench binary"; fi
else echo "RESULT | azc1 | libs/compress is not in this checkout"; fi
echo "=================== compression (the small files first)"
export BENCH_TMP="$T/tmp"
# The programs of the table: zstd and xz on every object. brotli 11 (one thread, about 0.5 MB/s) and zstd 22 run on a sample below.
export CODECS="${CODECS:-zstd3 zstd19 xz9e}"
args=()
for f in "$O"/*; do [ "$(stat -L -c %s "$f")" -lt 200000000 ] && args+=("$(basename "$f")=$f"); done
python3 -I "$HERE/compress-bench.py" "${args[@]}" ${EXTRA:-}
echo "=================== compression (the big artifacts)"
big=()
for f in "$O"/*; do [ "$(stat -L -c %s "$f")" -ge 200000000 ] && big+=("$(basename "$f")=$f"); done
[ ${#big[@]} -gt 0 ] && python3 -I "$HERE/compress-bench.py" "${big[@]}"
echo "=================== brotli 11 and zstd 22 on a sample (one of each kind, one artifact of each architecture)"
sample=()
for n in rustc.wasm python.webc wasmer-x86_64-patched wasmer-aarch64-release; do [ -e "$O/$n" ] && sample+=("$n=$O/$n"); done
for f in $(find -L "$O" -maxdepth 1 -name "*-artifact" -size -120000k -size +20000k | sort | head -n 2); do sample+=("$(basename "$f")=$f"); done
[ ${#sample[@]} -gt 0 ] && CODECS="brotli11 zstd22" python3 -I "$HERE/compress-bench.py" "${sample[@]}"
fi
if want_part pack; then
echo "=================== what the store writes: azci tool pack (the writer of upload.py), one line per object and setting"
# The sizes of the table above come from the zstd program and from libs/compress. A store is written by `azci tool pack` (azc1: segments of 16 MiB; zstd: one frame, window 2^27),
# and read by the decoder of azci (encoding.rs, the same decoders as the bench above). So the rule for the kinds of the store is taken from this section.
# KIND is the kind of upload.py: webc, wasm, engine, archive, artifact. The sample of artifacts is made when they are linked (above).
(cd "$REPO" && cargo build --release -p azlin-azci --no-default-features > "$T/azci-build.log" 2>&1; echo "azci build: cargo exit $?"; grep -a -m3 '^error' "$T/azci-build.log" | cut -c1-200)
AZ="$(find "${CARGO_TARGET_DIR:-$REPO/target}" -path '*release/azci' -type f -perm -u+x 2>/dev/null | head -n 1)"
if [ -x "${AZ:-}" ]; then
  echo "RESULT | writer | $(stat -c %s "$AZ") bytes | $(git -C "$REPO" rev-parse --short=12 HEAD)"
  gzip -1 -c "$O/rustc.wasm" 2>/dev/null | head -c 60000000 > "$T/tmp/sample-archive.tar.gz"   # a stand-in for an archive that is compressed already (a tar.gz of a tool)
  ln -sf "$T/tmp/sample-archive.tar.gz" "$O/sample-archive.tar.gz"
  kind_of() { case "$1" in *.webc) echo webc ;; rustc.wasm | cargo.wasm) echo wasm ;; wasmer-*) echo engine ;; *.tar.gz) echo archive ;; *.cranelift-artifact) echo cranelift ;; *artifact*) echo artifact ;; *) echo other ;; esac; }
  pack_one() { # <kind> <name> <file> <encoding> <level>
    local t0 plain line
    plain="$(stat -L -c %s "$3")"; t0=$SECONDS
    line="$(timeout 3000 "$AZ" tool pack "$(readlink -f "$3")" --encoding "$4" --level "$5" --out "$T/tmp/pack.out" 2>&1 | tail -n 1)"
    echo "RESULT | pack | $1 | $2 | $4 level $5 | plain $plain | answer: ${line:0:100} | stored file $(stat -c %s "$T/tmp/pack.out" 2>/dev/null) | $((SECONDS - t0)) s (encode, then decode and sha384 to check, then rename)"
  }
  mapfile -t samples < <(for f in "$O"/*; do n="$(basename "$f")"; echo "$(stat -L -c %s "$f") $n"; done | sort -rn | awk '{print $2}')
  for n in "${samples[@]}"; do
    k="$(kind_of "$n")"
    case "$k" in cranelift | other) continue ;; esac
    for setting in "zstd 19" "zstd 3" "azc1 19" "azc1 3"; do
      read -r enc lvl <<< "$setting"
      pack_one "$k" "$n" "$O/$n" "$enc" "$lvl"
    done
  done
else
  echo "RESULT | pack | no azci binary: see $T/azci-build.log"
fi
fi
echo "=================== done"
