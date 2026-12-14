#!/usr/bin/env bash
# azci-cpu-bench.sh: does the azci program itself run faster when it is built for a CPU?
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/azci-cpu-bench.sh' --lineage azci-exp --artifacts $'azci-out/azci-cpu/*'
#   scripts/remote.sh run <branch> ubuntu-22.04-arm 'bash libs/azci-tools/experiments/azci-cpu-bench.sh' --lineage azci-exp --artifacts $'azci-out/azci-cpu/*'
# The program is the static headless build of monday/app-agent.md 3.1: `cargo build --release -p azlin-azci --no-default-features --target <arch>-unknown-linux-musl`.
# It is built once for each variant of RUSTFLAGS: none (the plain baseline), -C target-cpu=x86-64-v3 (Arm: neoverse-n2), -C target-cpu=x86-64-v4 when this machine has AVX-512,
# and -C target-cpu=native. Each build has a target folder of its own. The same commands then run with each build in rounds (the order turns in each round):
#   pack identity   azci tool pack <192 MB file> --encoding identity   (the sha384 of the file, twice)
#   pack zstd 3     azci tool pack <file> --encoding zstd --level 3     (the zstd of the C library, plus the hash)
#   pack azc1 3     azci tool pack <file> --encoding azc1 --level 3
#   inventory       azci inventory .github/workflows/rust.yml           (YAML and the model of the workflow: the work of the program itself)
# The answer of every command is compared between the builds (the sha384 and the stored size must be the same). REPEATS (default 7), BUDGET_MIN (default 100).
# Nothing is uploaded. The binaries are not kept.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-cpu"
OUTD="$PWD/azci-out/azci-cpu"
mkdir -p "$T"/{log,data} "$OUTD"
START=$SECONDS
REPEATS="${REPEATS:-7}"
BUDGET_MIN="${BUDGET_MIN:-100}"
ARCH="$(uname -m)"
echo "RESULT | machine | $ARCH | $(nproc) cpus | $(free -g | awk '/Mem/{print $2" GB"}') | $(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2; exit}')$(grep -m1 -E '^CPU part' /proc/cpuinfo | sed 's/^/ /' | tr -s ' \t') | $(. /etc/os-release; echo "$PRETTY_NAME")"
FLAGS="$(grep -m1 -E '^(flags|Features)' /proc/cpuinfo | cut -d: -f2)"
echo "RESULT | cpu flags | $FLAGS"
echo "RESULT | commit | $(git -C "$REPO" rev-parse HEAD) | azci $(grep -m1 '^version' "$REPO/libs/azci/Cargo.toml")"
case "$ARCH" in
  aarch64) TARGET=aarch64-unknown-linux-musl; VARIANTS=("plain:" "n2:-C target-cpu=neoverse-n2" "native:-C target-cpu=native") ;;
  *) TARGET=x86_64-unknown-linux-musl; VARIANTS=("plain:" "v3:-C target-cpu=x86-64-v3")
     case " $FLAGS " in *" avx512f "*) VARIANTS+=("v4:-C target-cpu=x86-64-v4") ;; *) echo "RESULT | variant | v4 | not built: this machine has no avx512f" ;; esac
     VARIANTS+=("native:-C target-cpu=native") ;;
esac
sudo apt-get install -y -qq musl-tools time sqlite3 > "$T/log/apt.log" 2>&1; echo "apt exit $?"
rustup target add "$TARGET" > "$T/log/rustup.log" 2>&1; echo "rustup target exit $?"
rustc --version
python3 - "$T/data/data.bin" <<'PYX'
import os, sys
x, words = 12345, []
for i in range(3000):
    x = (x * 6364136223846793005 + 1442695040888963407) % (1 << 64)
    words.append("w%x" % (x >> 40))
with open(sys.argv[1], "wb") as f:
    size = 0
    while size < 128 * 1024 * 1024:
        x = (x * 6364136223846793005 + 1442695040888963407) % (1 << 64)
        line = (" ".join(words[(x >> (8 * k)) % 3000] for k in range(8)) + " %d\n" % (x >> 50)).encode()
        f.write(line)
        size += len(line)
    rnd = bytearray()
    for i in range(64 * 1024 * 1024 // 8):
        x = (x * 6364136223846793005 + 1442695040888963407) % (1 << 64)
        rnd += (x >> 8).to_bytes(7, "little") + b"\0"
    f.write(bytes(rnd))
PYX
ls -l "$T/data/data.bin" | awk '{print "data file " $5 " bytes"}'
echo "=================== the builds"
: > "$T/builds.tsv"
for v in "${VARIANTS[@]}"; do
  name="${v%%:*}"; rf="${v#*:}"
  t0=$SECONDS
  (cd "$REPO" && RUSTFLAGS="$rf" CARGO_TARGET_DIR="$T/tgt-$name" timeout 3000 cargo build --release -p azlin-azci --no-default-features --target "$TARGET" > "$T/log/build-$name.log" 2>&1; echo "cargo exit $?")
  bin="$T/tgt-$name/$TARGET/release/azci"
  if [ -x "$bin" ]; then
    cp "$bin" "$T/azci-$name"
    echo "RESULT | build | $name | RUSTFLAGS='$rf' | $((SECONDS - t0)) s | $(stat -c %s "$bin") bytes | sha256 $(sha256sum "$bin" | cut -c1-16)"
    printf '%s\t%s\n' "$name" "$T/azci-$name" >> "$T/builds.tsv"
  else
    echo "RESULT | build | $name | RUSTFLAGS='$rf' | FAILED after $((SECONDS - t0)) s | $(grep -a -m2 '^error' "$T/log/build-$name.log" | cut -c1-200)"
  fi
done
cp "$T/builds.tsv" "$OUTD/builds.tsv"
echo "RESULT | step time | builds end | $((SECONDS - START)) s since the start of the script"
echo "=================== the work, $REPEATS rounds"
left=$(( BUDGET_MIN * 60 - (SECONDS - START) - 120 ))
python3 -I - "$T/builds.tsv" "$T/data/data.bin" "$REPO" "$T/tmp" "$REPEATS" "$left" <<'PYX' 2>&1 | tee "$OUTD/speed.txt"
import hashlib, os, pathlib, statistics, subprocess, sys, time
builds_tsv, data, repo, tmp = sys.argv[1:5]
repeats, left = int(sys.argv[5]), float(sys.argv[6])
pathlib.Path(tmp).mkdir(parents=True, exist_ok=True)
builds = [l.split("\t") for l in open(builds_tsv).read().splitlines()]
names = [b[0] for b in builds]
bins = dict(builds)
work = {
    "pack identity": ["tool", "pack", data, "--encoding", "identity", "--out", tmp + "/o.id"],
    "pack zstd 3": ["tool", "pack", data, "--encoding", "zstd", "--level", "3", "--out", tmp + "/o.zst"],
    "pack azc1 3": ["tool", "pack", data, "--encoding", "azc1", "--level", "3", "--out", tmp + "/o.azc"],
    "inventory": ["inventory", ".github/workflows/rust.yml"],
}
deadline = time.monotonic() + left
times, answers = {}, {}
for r in range(repeats + 1):
    if time.monotonic() > deadline:
        print("RESULT | speed | budget used up after %d rounds" % (r - 1))
        break
    order = names[r % len(names):] + names[: r % len(names)]
    for w, args in work.items():
        for n in order:
            t0 = time.perf_counter()
            p = subprocess.run([bins[n]] + args, cwd=repo, capture_output=True, timeout=1800)
            wall = time.perf_counter() - t0
            answers.setdefault((w, n), set()).add((p.returncode, hashlib.sha256(p.stdout).hexdigest()[:12] if w != "inventory" else "-"))
            if r > 0:
                times.setdefault((w, n), []).append(wall)
    print("round %d done" % r, flush=True)
ref = names[0]


def stats(xs):
    xs = sorted(xs)
    q = statistics.quantiles(xs, n=4, method="inclusive") if len(xs) >= 3 else [xs[0], xs[0], xs[-1]]
    return statistics.median(xs), xs[0], xs[-1], q[0], q[2]


print("| command | build | median s | min | max | q1-q3 | vs plain | verdict |")
for w in work:
    base = stats(times[(w, ref)]) if (w, ref) in times else None
    for n in names:
        if (w, n) not in times:
            continue
        med, lo, hi, q1, q3 = stats(times[(w, n)])
        ratio, verdict = "-", "reference"
        if base and n != ref:
            ratio = "%.3f" % (base[0] / med)
            verdict = "faster, measurable" if q3 < base[3] else "slower, measurable" if q1 > base[4] else "no measurable difference"
        print("| %s | %s | %.3f | %.3f | %.3f | %.3f-%.3f | %s | %s |" % (w, n, med, lo, hi, q1, q3, ratio, verdict))
        print("RESULT | speed | %s | %s | n=%d | median %.3f s | min %.3f | max %.3f | q1-q3 %.3f-%.3f | %s" % (w, n, len(times[(w, n)]), med, lo, hi, q1, q3, verdict))
for w in work:
    seen = set().union(*(answers.get((w, n), set()) for n in names))
    print("RESULT | output | %s | %s | %d distinct (exit code, answer hash)" % (w, "identical for every build" if len(seen) == 1 else "DIFFERENT", len(seen)))
PYX
echo "=================== done"
echo "RESULT | step time | the script ends | $((SECONDS - START)) s since the start of the script"
