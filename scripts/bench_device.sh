#!/usr/bin/env bash
# bench_device.sh: time every suite of azul-crypto on a phone that is plugged in (CRYPTO-G4).
#
#   scripts/bench_device.sh <path-to-bench-binary> [--quick]
#
# The binary is the `bench` example of azul-crypto built for the phone's architecture:
#
#   scripts/remote.sh run <ref> ubuntu-22.04 '<command>' --artifacts bench-android-aarch64
#
# with the command (it builds on the runner, so nothing is built on this machine):
#
#   rustup target add aarch64-linux-android
#   BIN=$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin
#   export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$BIN/aarch64-linux-android30-clang
#   export CC_aarch64_linux_android=$BIN/aarch64-linux-android30-clang AR_aarch64_linux_android=$BIN/llvm-ar
#   cargo build --locked --release --target aarch64-linux-android -p azlin-crypto --example bench
#   cp target/aarch64-linux-android/release/examples/bench bench-android-aarch64
#
# then `scripts/remote.sh download <id> <dir>`. The script copies the binary to /data/local/tmp of
# the phone (adb, USB debugging on), runs it there, and writes the JSON lines it prints to
# bench-<model>.jsonl in the current directory. The binary stays on the phone until you remove it
# (the script says the command). Nothing else is installed or changed. One run takes about a
# minute; the password hash allocates 512 MiB for a few seconds.
set -euo pipefail

binary="${1:-}"
[ -n "$binary" ] && [ -f "$binary" ] || { echo "usage: bench_device.sh <path-to-bench-binary> [--quick]" >&2; exit 2; }
shift
command -v adb >/dev/null || { echo "adb is not installed (platform-tools)" >&2; exit 2; }

devices=$(adb devices | awk 'NR > 1 && $2 == "device" { print $1 }')
count=$(printf '%s\n' "$devices" | grep -c . || true)
[ "$count" -eq 1 ] || { echo "expected exactly one phone with USB debugging, found $count" >&2; exit 2; }

model=$(adb shell getprop ro.product.model | tr -d '\r' | tr ' ' '_')
remote=/data/local/tmp/azul-crypto-bench
out="bench-${model}.jsonl"

adb push "$binary" "$remote" >/dev/null
adb shell chmod 755 "$remote"
# shellcheck disable=SC2086
adb shell "$remote" "$@" | tr -d '\r' >"$out"
echo "wrote $out ($(wc -l <"$out") lines)"
echo "remove the binary from the phone with: adb shell rm $remote"
