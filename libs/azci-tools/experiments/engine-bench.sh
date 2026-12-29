#!/usr/bin/env bash
# engine-bench.sh: suite `engine`, the measurements of the WASM machinery, on one GitHub runner.
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=48919418008 SECTIONS="compile latency memory fork journal mem64" bash libs/azci-tools/experiments/engine-bench.sh' --artifacts $'azci-out/engine/*.json\nazci-out/engine/*.md'
#   scripts/remote.sh run <branch> ubuntu-22.04-arm 'SECTIONS="..." bash libs/azci-tools/experiments/engine-bench.sh' --artifacts ...   (the stock Wasmer 7.6.0 release for Arm)
# SECTIONS (a subset; each run must stay under about 40 minutes):
#   compile    cold compile of rustc, cargo, node-quickjs, jq, awk per engine; warm load; size of the compiled artifact
#   latency    start of an empty program, p50 and p99, cold and warm
#   memory     RSS and PSS of 1, 10, 100, 1000 instances, in one process and in separate processes
#   threads    N parallel small rustc runs
#   fork       proc_fork from an instance with 1, 10, 100 MB of memory
#   journal    journal write and restore after a warm-up
#   cpu        a Rust hash loop and a C sort, wasm against native
#   fs         create and delete 100k files, walk 50k files, hash 1 GB, cargo fetch of about 200 crates
#   mem64      does the engine run a wasm64 module (memory64), also past 4 GiB
# The crate ratio of rustc (itoa, serde+serde_derive+syn, azul-css) is in engine-crates.sh.
# Output: azci-out/engine/engine-<arch>-<run id>.json and .md (small). Logs are capped.
# Only the engine and the store tools run. Nothing of the tools is installed. No token reaches them.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-engine"
OUT="$PWD/azci-out/engine"
mkdir -p "$T"/{dl,tools,bin,work,c,wd} "$OUT"
SECTIONS="${SECTIONS:-compile latency memory fork journal mem64}"
ARCH="$(uname -m)"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
has() { case " $SECTIONS " in *" $1 "*) return 0;; *) return 1;; esac; }
echo "runner: $ARCH, $(nproc) cpus, sections: $SECTIONS"

echo "=================== the engine"
WASMER_KIND=""
if [ "$ARCH" = x86_64 ] && [ -n "${WASMER_RUN:-}" ] && gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/patched" >/dev/null 2>&1; then
  W="$(find "$T/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$W"
  WASMER_KIND="patched build of run $WASMER_RUN (six patches)"
else
  case "$ARCH" in x86_64) A=amd64;; aarch64) A=aarch64;; *) A="$ARCH";; esac
  mkdir -p "$T/wasmer-stock"
  get "$T/dl/wasmer.tar.gz" "https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-$A.tar.gz"
  tar -xzf "$T/dl/wasmer.tar.gz" -C "$T/wasmer-stock"
  W="$T/wasmer-stock/bin/wasmer"
  WASMER_KIND="stock release 7.6.0 linux-$A (none of our patches)"
fi
export WASMER_DIR="$T/wd/default"; mkdir -p "$WASMER_DIR"
"$W" --version
echo "wasmer: $WASMER_KIND, sha256 $(sha256sum "$W" | cut -c1-64)"
"$W" run --help 2>&1 | grep -E '^\s+--(cranelift|singlepass|llvm|journal|journal-writable|snapshot-on|stop-after-snapshot|disable-cache|stack-size|enable-memory64)' | cut -c1-110 | head -n 14
KEEP_TOKEN="${GH_TOKEN:-}"
unset GH_TOKEN GITHUB_TOKEN # the token is not for the tools

sudo apt-get install -y -qq strace >/dev/null 2>&1 || echo "no strace: files_opened stays empty"
echo "=================== C compiler for WASIX (wasixcc 0.4.7), native gcc, rustup 1.98.1"
case "$ARCH" in x86_64) WX=x86_64-unknown-linux-gnu;; aarch64) WX=aarch64-unknown-linux-gnu;; esac
mkdir -p "$T/wasixcc/dl" "$T/wasixcc/bin"
if get "$T/dl/wasixcc.tar.gz" "https://github.com/wasix-org/wasixcc/releases/download/v0.4.7/wasixcc-$WX.tar.gz"; then
  echo "wasixcc tarball sha256 $(sha256sum "$T/dl/wasixcc.tar.gz" | cut -c1-64)"
  tar -xzf "$T/dl/wasixcc.tar.gz" -C "$T/wasixcc/dl"
  "$(find "$T/wasixcc/dl" -type f -name wasixccenv | head -n 1)" install-executables "$T/wasixcc/bin" >/dev/null 2>&1
  GITHUB_TOKEN="$KEEP_TOKEN" "$T/wasixcc/bin/wasixccenv" download-all >"$T/wasixcc/download.log" 2>&1 || echo "wasixccenv download-all failed: $(tail -n 2 "$T/wasixcc/download.log" | tr '\n' ' ' | cut -c1-200)"
else
  echo "no wasixcc for $WX"
fi
WXCC="$T/wasixcc/bin/wasixcc"
rustup toolchain install 1.98.1 --profile minimal --no-self-update -t wasm32-wasip1 >/dev/null 2>&1
export RUSTUP_TOOLCHAIN=1.98.1
rustc -vV | head -n 2

echo "=================== the small programs"
C="$T/c"
cat > "$C/empty.c" <<'X'
int main(void) { return 0; }
X
cat > "$C/sleeper.c" <<'X'
#include <unistd.h>
int main(void) { sleep(600); return 0; }
X
cat > "$C/spawner.c" <<'X'
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
extern char **environ;
int main(int argc, char **argv) {
  int n = atoi(argv[1]), ok = 0;
  for (int i = 0; i < n; i++) {
    pid_t pid;
    char *a[] = {argv[2], NULL};
    if (posix_spawn(&pid, argv[2], NULL, NULL, a, environ) == 0) ok++; else { perror("posix_spawn"); break; }
  }
  printf("spawned %d\n", ok);
  fflush(stdout);
  sleep(600);
  return 0;
}
X
cat > "$C/forker.c" <<'X'
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>
extern pid_t fork(void);
static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec + t.tv_nsec / 1e9; }
int main(int argc, char **argv) {
  size_t mb = argc > 1 ? (size_t)atol(argv[1]) : 100;
  char *p = malloc(mb << 20);
  if (!p) { puts("malloc failed"); return 2; }
  memset(p, 7, mb << 20);
  double t0 = now();
  pid_t pid = fork();
  if (pid == 0) { _exit(p[(mb << 20) - 1] == 7 ? 0 : 3); }
  double t1 = now();
  int st = 0;
  waitpid(pid, &st, 0);
  double t2 = now();
  printf("FORK mb=%zu fork_call_ms=%.2f until_child_reaped_ms=%.2f child_exit=%d pid=%d\n", mb, (t1 - t0) * 1e3, (t2 - t0) * 1e3, WEXITSTATUS(st), (int)pid);
  return 0;
}
X
cat > "$C/warm.c" <<'X'
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
int main(void) {
  size_t n = 64u << 20;
  char *p = malloc(n);
  memset(p, 5, n);
  unsigned long sum = 0;
  for (size_t i = 0; i < n; i += 4096) sum += p[i];
  printf("WARM done sum=%lu\n", sum);
  fflush(stdout);
  sleep(2);
  printf("AFTER the sleep, sum still %lu\n", sum + (unsigned long)p[n - 1] - 5);
  return 0;
}
X
cat > "$C/sort.c" <<'X'
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec + t.tv_nsec / 1e9; }
/* one algorithm, written here, so that native and wasm run the same code (the qsort of glibc and of musl differ) */
static void isort(unsigned *a, long n) { for (long i = 1; i < n; i++) { unsigned x = a[i]; long j = i - 1; while (j >= 0 && a[j] > x) { a[j + 1] = a[j]; j--; } a[j + 1] = x; } }
static void qs(unsigned *a, long n) {
  while (n > 24) {
    unsigned x = a[0], y = a[n / 2], z = a[n - 1];
    unsigned p = x < y ? (y < z ? y : (x < z ? z : x)) : (x < z ? x : (y < z ? z : y));
    long i = 0, j = n - 1;
    for (;;) { while (a[i] < p) i++; while (a[j] > p) j--; if (i >= j) break; unsigned t = a[i]; a[i] = a[j]; a[j] = t; i++; j--; }
    long left = j + 1;
    if (left < n - left) { qs(a, left); a += left; n -= left; } else { qs(a + left, n - left); n = left; }
  }
  isort(a, n);
}
int main(void) {
  size_t n = 10000000;
  unsigned *v = malloc(n * sizeof *v);
  unsigned s = 12345;
  for (size_t i = 0; i < n; i++) { s = s * 1664525u + 1013904223u; v[i] = s; }
  double t0 = now();
  qs(v, (long)n);
  double t1 = now();
  for (size_t i = 1; i < n; i++) if (v[i - 1] > v[i]) { puts("NOT SORTED"); return 1; }
  printf("SORT n=%zu ms=%.1f first=%u last=%u\n", n, (t1 - t0) * 1e3, v[0], v[n - 1]);
  return 0;
}
X
cat > "$C/hash.rs" <<'X'
use std::time::Instant;
fn main() {
    let mut data = vec![0u8; 1 << 20];
    let mut s: u64 = 0x9e3779b97f4a7c15;
    for b in data.iter_mut() { s ^= s << 13; s ^= s >> 7; s ^= s << 17; *b = s as u8; }
    let t0 = Instant::now();
    let mut h: u64 = 0xcbf29ce484222325;
    for _ in 0..1600 {
        for &b in data.iter() { h ^= b as u64; h = h.wrapping_mul(0x100000001b3); }
        h = h.rotate_left(5) ^ (h >> 3);
    }
    println!("HASH bytes={} ms={:.1} h={:016x}", 1600u64 << 20, t0.elapsed().as_secs_f64() * 1e3, h);
}
X
cat > "$C/fsbench.c" <<'X'
#include <dirent.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>
static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec + t.tv_nsec / 1e9; }
static long walk(const char *dir) {
  long n = 0;
  DIR *d = opendir(dir);
  if (!d) return 0;
  struct dirent *e;
  while ((e = readdir(d))) {
    if (!strcmp(e->d_name, ".") || !strcmp(e->d_name, "..")) continue;
    char path[1024];
    snprintf(path, sizeof path, "%s/%s", dir, e->d_name);
    struct stat st;
    if (stat(path, &st) != 0) continue;
    if (S_ISDIR(st.st_mode)) n += walk(path); else n++;
  }
  closedir(d);
  return n;
}
int main(int argc, char **argv) {
  const char *root = argv[1];
  int count = argc > 2 ? atoi(argv[2]) : 100000;
  char path[1024];
  snprintf(path, sizeof path, "%s/create", root);
  mkdir(path, 0777);
  double t0 = now();
  for (int i = 0; i < count; i++) {
    snprintf(path, sizeof path, "%s/create/f%d", root, i);
    int fd = open(path, O_CREAT | O_WRONLY, 0666);
    if (fd < 0) { printf("FS create failed at %d\n", i); return 1; }
    write(fd, "x", 1);
    close(fd);
  }
  double t1 = now();
  for (int i = 0; i < count; i++) {
    snprintf(path, sizeof path, "%s/create/f%d", root, i);
    unlink(path);
  }
  double t2 = now();
  snprintf(path, sizeof path, "%s/tree", root);
  long files = walk(path);
  double t3 = now();
  snprintf(path, sizeof path, "%s/big.bin", root);
  int fd = open(path, O_RDONLY);
  unsigned long long h = 0xcbf29ce484222325ULL;
  long long total = 0;
  static unsigned long long buf[1 << 17];
  ssize_t r;
  while (fd >= 0 && (r = read(fd, buf, sizeof buf)) > 0) {
    for (size_t i = 0; i < (size_t)r / 8; i++) { h ^= buf[i]; h *= 0x100000001b3ULL; }
    total += r;
  }
  double t4 = now();
  printf("FS create_ms=%.0f delete_ms=%.0f walk_ms=%.0f walked=%ld hash_ms=%.0f hashed_bytes=%lld h=%llx files=%d\n",
         (t1 - t0) * 1e3, (t2 - t1) * 1e3, (t3 - t2) * 1e3, files, (t4 - t3) * 1e3, total, h, count);
  return 0;
}
X
# native builds
gcc -O2 -o "$C/sort-native" "$C/sort.c"
gcc -O2 -o "$C/fsbench-native" "$C/fsbench.c"
rustc -O -o "$C/hash-native" "$C/hash.rs"
rustc -O --target wasm32-wasip1 -o "$C/hash.wasm" "$C/hash.rs"
# wasm builds
if [ -x "$WXCC" ]; then
  for p in empty sleeper spawner forker warm sort fsbench; do
    "$WXCC" -O2 "$C/$p.c" -o "$C/$p.wasm" 2>&1 | head -n 3 || true
    # a build without WASM exception handling: Singlepass does not have it (its error: "does not support the required features")
    "$WXCC" -O2 -mno-simd128 -sWASM_EXCEPTIONS=no "$C/$p.c" -o "$C/$p-noeh.wasm" 2>&1 | head -n 3 || true
  done
fi
ls -la "$C"/*.wasm 2>/dev/null | awk '{print "  " $NF " " $5}'

echo "=================== the store tools (rustc 1.98.1, cargo 0.99.0, node-quickjs 0.2.5, jq 1.8.1, awk)"
mkdir -p "$T/tools/rust" "$T/tools/cargo"
(cd "$T/tools/rust" && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
(cd "$T/tools/cargo" && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
get "$T/tools/node-quickjs.webc" https://cdn.wasmer.io/webcimages/812c1d8078e47291e1f024588d818aed4fedeaa3b8db03e411b5ea3a540ab124.webc || echo "no node-quickjs"
if has compile; then
  # jq and awk are built from source with wasixcc, as ingest.sh does
  (cd "$PWD" && AZCI_OUT="$T/ingest" WASMER="$W" AZCI_ENGINE_TRIAL=1 PATH="$(dirname "$W"):$PATH" bash libs/azci-tools/ingest.sh jq awk >"$T/ingest.log" 2>&1; tail -n 3 "$T/ingest.log" | cut -c1-200)
  ls -la "$T/ingest/files" 2>/dev/null | awk '{print "  " $NF " " $5}'
fi
ls -la "$T/tools/rust/package/bin" "$T/tools/cargo/package/bin" 2>/dev/null | awk '{print "  " $NF " " $5}' | grep -E 'wasm|\.js' | head

export ENGINE_T="$T" ENGINE_OUT="$OUT" WASMER="$W" WASMER_KIND SECTIONS WXCC ENGINE_C="$C"
python3 "$HERE/engine-bench.py"
echo "=================== markdown"
cat "$OUT"/*.md 2>/dev/null | head -n 80
echo "=================== done"
