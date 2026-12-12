#!/usr/bin/env bash
# hash-bench.sh: the time of eight hashes over a buffer of 20 MB and one of 100 MB (median of 20 runs after one warm-up).
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/hash-bench.sh'
#   scripts/remote.sh run <branch> ubuntu-22.04-arm 'bash libs/azci-tools/experiments/hash-bench.sh'      (the ARM instructions)
# sha2 0.10 Sha256::digest as Wasmer uses it, the same with the force-soft feature (a second build), xxhash-rust xxh3_128, blake3 on one thread, blake3 with
# rayon, std DefaultHasher (one write), crc32fast, a plain FNV-1a loop. Default build flags (no target-cpu=native). Nothing is kept or uploaded.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-hashbench"
mkdir -p "$T"
cp -R "$HERE/hash-bench/Cargo.toml" "$HERE/hash-bench/src" "$T/"
cd "$T" || exit 1
echo "machine: $(uname -m), $(nproc) cpus, $(free -g | awk '/Mem/{print $2" GB"}'), $(awk -F: '/model name|Model name/ {gsub(/^ +/,"",$2); print $2; exit}' /proc/cpuinfo), $(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2; exit}')"
echo "cpu flags of interest: $(grep -o -w -E 'sha_ni|sha|sha2|avx2|avx512f|avx512bw|ssse3|sse4_1|pclmulqdq|asimd|neon|crc32' /proc/cpuinfo | sort -u | tr '\n' ' ')"
echo "rustc: $(rustc --version)"
cargo build --release 2>&1 | tail -n 2
cargo build --release --features soft --target-dir target-soft 2>&1 | tail -n 2
echo "--- versions of the crates"
cargo tree --depth 1 2>/dev/null | grep -E 'sha2|xxhash|blake3|crc32fast' | sed 's/^[^a-z]*//'
echo "--- the hashes (sha2 with the CPU instructions when it has them)"
./target/release/hash-bench
echo "--- sha2 with force-soft"
HASHES="sha256" ./target-soft/release/hash-bench
echo "=================== done"
