#!/usr/bin/env bash
# localai_runtime.sh: build the runtime library of the on-device AI for ONE column of the demo apps, check it and stage it.
#
#   scripts/ci/localai_runtime.sh <column> <out-dir>
#
#   column   linux | macos-arm64 | macos-intel | windows | android-arm64 | android-x86_64 | ios-device | ios-sim
#   out-dir  gets localai-runtime-<column>.<so|dylib|dll> (the file the apps look for, under the name the jobs stage it) and
#            localai-runtime-<column>.info.json {column, target, git, seconds, size, sha256}
#
# The library is the cdylib of examples/azul-localai-candle (pure Rust on candle, its own workspace). The apps open it by name when the
# person asks a downloaded model (azul-localai's local.rs); it is NOT linked into them. The bundles carry it (demos.yml, the steps of
# the apps_* jobs: next to the program in the .tar.gz of a desktop app, lib/<abi>/ of an APK, Frameworks/ of an iOS .app).
#
# The x86-64 builds need AVX2 and FMA (examples/azul-localai-candle/.cargo/config.toml: target-cpu=x86-64-v3): candle picks its kernels at
# compile time. The library tells a CPU without them (azl_cpu_ok), the app says so.
#
# scripts/ci/check_localai_bundle.py runtime reads what was built: the right kind of file, the right processor, every function exported.
set -euo pipefail

column="${1:?column: linux | macos-arm64 | macos-intel | windows | android-arm64 | android-x86_64 | ios-device | ios-sim}"
out="${2:?out-dir}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"
check="scripts/ci/check_localai_bundle.py"
target="$(python3 "$check" name target "$column")"
file="$(python3 "$check" name file "$column")"
staged="$(python3 "$check" name staged "$column")"
kind="$(python3 "$check" name kind "$column")"
started=$(date +%s)

if command -v rustup >/dev/null 2>&1; then
  rustup target add "$target"
fi

case "$column" in
  macos-arm64) export MACOSX_DEPLOYMENT_TARGET=11.0 ;;
  macos-intel) export MACOSX_DEPLOYMENT_TARGET=10.12 ;;
  ios-device|ios-sim) export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-16.0}" ;;
esac

ndkbin=""
if [ "$kind" = "android" ]; then
  : "${ANDROID_NDK_HOME:?ANDROID_NDK_HOME (NDK r27)}"
  case "$(uname -s)" in Darwin) host=darwin-x86_64 ;; *) host=linux-x86_64 ;; esac
  ndkbin="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$host/bin"
  upper="$(echo "${target//-/_}" | tr '[:lower:]' '[:upper:]')"
  lower="${target//-/_}"
  export "CARGO_TARGET_${upper}_LINKER=$ndkbin/${target}24-clang"
  export "CARGO_TARGET_${upper}_AR=$ndkbin/llvm-ar"
  export "CC_${lower}=$ndkbin/${target}24-clang" "CXX_${lower}=$ndkbin/${target}24-clang++" "AR_${lower}=$ndkbin/llvm-ar"
fi

# The library that ships is built from the lock in git and from nothing else: every supply-chain gate (the 14-day floor, cargo-vet, the
# justifications) reads that lock. A missing or stale lock stops the build here, it never resolves against crates.io on the day.
lock="examples/azul-localai-candle/Cargo.lock"
[ -f "$lock" ] || { echo "::error::$lock is missing: the runtime library is built from a tracked lock (cargo build --locked)"; exit 1; }
if [ -e .git ] && ! git ls-files --error-unmatch "$lock" >/dev/null 2>&1; then
  echo "::error::$lock is not tracked by git: a lock that is not committed is no lock (see the exception in .gitignore)"; exit 1
fi

# its own workspace and its own target folder: the cargo config of the folder and of the repository above it both apply (the 16 KiB
# page alignment of the Android targets, the AVX2 build of x86-64)
(cd examples/azul-localai-candle && cargo build --release --lib --locked --target "$target")
built="examples/azul-localai-candle/target/$target/release/$file"
[ -f "$built" ] || { echo "::error::cargo built no $built"; exit 1; }

mkdir -p "$out"
cp "$built" "$out/$staged"
case "$kind" in
  desktop)
    case "$column" in
      linux) strip --strip-unneeded "$out/$staged" ;;
      macos-*)
        strip -x "$out/$staged"
        # cargo leaves the path of the build folder as the install name; the library is found by the path the app gives, so it gets a plain one
        install_name_tool -id "@rpath/$file" "$out/$staged"
        codesign --force --sign - "$out/$staged"
        lipo -archs "$out/$staged" ;;
    esac ;;
  android)
    "$ndkbin/llvm-strip" --strip-unneeded "$out/$staged"
    # a device with 16 KiB pages cannot load a library whose segments are aligned to 4 KiB (see scripts/android_elf_check.py)
    python3 scripts/android_elf_check.py "$out/$staged" ;;
  ios)
    strip -x "$out/$staged"
    install_name_tool -id "@rpath/$file" "$out/$staged"
    codesign --force --sign - --timestamp=none "$out/$staged"
    # the symbol gate of the apps: nothing newer than the oldest iOS they claim (scripts/ci/ios_symbol_gate.py)
    sdk_name=iphoneos; [ "$column" = "ios-sim" ] && sdk_name=iphonesimulator
    python3 scripts/ci/ios_symbol_gate.py --binary "$out/$staged" --min-os "${IPHONEOS_DEPLOYMENT_TARGET}" \
      --sdk "$(xcrun --sdk "$sdk_name" --show-sdk-path)" --json /dev/null ;;
esac

python3 "$check" runtime "$out/$staged" --column "$column"
case "$kind-$column" in
  desktop-macos-*|ios-*)
    # the install name must not be the path of the build folder
    otool -D "$out/$staged" | tail -n 1 | grep -q "^@rpath/$file\$" || { echo "::error::$staged has a wrong install name: $(otool -D "$out/$staged" | tail -n 1)"; exit 1; } ;;
esac

python3 - "$out/localai-runtime-$column.info.json" "$column" "$target" "$(git rev-parse HEAD)" "$(( $(date +%s) - started ))" "$out/$staged" <<'PY'
import hashlib, json, os, sys
path, column, target, git, seconds, lib = sys.argv[1:]
data = open(lib, "rb").read()
json.dump({"column": column, "target": target, "git": git, "seconds": int(seconds), "size": len(data), "sha256": hashlib.sha256(data).hexdigest()},
          open(path, "w"), indent=2, sort_keys=True)
PY
ls -la "$out"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  echo "- on-device AI runtime \`$staged\` for \`$target\`: $(( $(date +%s) - started )) s, $(wc -c < "$out/$staged" | tr -d ' ') bytes" >> "$GITHUB_STEP_SUMMARY"
fi
