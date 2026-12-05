#!/usr/bin/env bash
# Sizes of the mobile libazul under CI's profile (`release`) and under `prod-release`, same features as CI's build_mobile.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/size_analysis/run_mobile.sh android aarch64-linux-android arm64-v8a' --codegen
#   scripts/remote.sh run <ref> macos-15     'bash scripts/size_analysis/run_mobile.sh ios aarch64-apple-ios' --codegen
# Environment: PROFILES (default "prod-release release"), OUT (default size-out).
set -uo pipefail
KIND="${1:?android or ios}"
TARGET="${2:?target triple}"
ABI="${3:-}"
OUT="${OUT:-size-out}"
PROFILES="${PROFILES:-prod-release release}"
FEATURES="std,logging,link-static,a11y"
mkdir -p "$OUT"
rustup target add "$TARGET"
if [ "$KIND" = android ]; then
  sudo apt-get update -qq || true
  sudo apt-get install -y -qq clang libgl1-mesa-dev libx11-dev libv4l-dev >/dev/null 2>&1 || true
  : "${ANDROID_NDK_HOME:=${ANDROID_NDK_LATEST_HOME:-${ANDROID_NDK_ROOT:-}}}"
  export ANDROID_NDK_HOME
  echo "NDK: $ANDROID_NDK_HOME"
  command -v cargo-ndk >/dev/null || cargo install cargo-ndk --version 4.1.2 --locked >/dev/null 2>&1
  STRIP="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-strip"
fi
for profile in $PROFILES; do
  dir="$profile"
  start=$(date +%s)
  if [ "$KIND" = android ] && [ -n "${SPLIT:-}" ]; then
    cargo ndk -t "$ABI" --platform 24 rustc --profile "$profile" -p azul-dll \
      --no-default-features --features "$FEATURES,android-activity" --lib --crate-type cdylib --crate-type rlib 2>&1 | tail -n 3
    status=${PIPESTATUS[0]}
    echo "[$profile] shared library built after $(( $(date +%s) - start )) s"
    [ "$status" -eq 0 ] && cargo ndk -t "$ABI" --platform 24 rustc --profile "$profile" -p azul-dll \
      --no-default-features --features "$FEATURES,android-activity" --lib --crate-type staticlib 2>&1 | tail -n 3
    [ "$status" -eq 0 ] && status=${PIPESTATUS[0]}
  elif [ "$KIND" = android ]; then
    cargo ndk -t "$ABI" --platform 24 build --profile "$profile" -p azul-dll \
      --no-default-features --features "$FEATURES,android-activity" 2>&1 | tail -n 5
    status=${PIPESTATUS[0]}
  else
    cargo build --profile "$profile" --target "$TARGET" -p azul-dll \
      --no-default-features --features "$FEATURES" 2>&1 | tail -n 5
    status=${PIPESTATUS[0]}
  fi
  echo "[$profile] build exit $status after $(( $(date +%s) - start )) s"
  [ "$status" -eq 0 ] || continue
  T="target/$TARGET/$dir"
  mkdir -p "$OUT/$profile"
  for f in "$T/libazul.so" "$T/libazul.a" "$T/libazul.dylib"; do
    [ -f "$f" ] || continue
    cp "$f" "$OUT/$profile/"
    b=$(wc -c < "$f")
    g="$OUT/$profile/$(basename "$f")"
    case "$g" in
      *.so) if [ "$KIND" = android ]; then "$STRIP" --strip-debug --discard-all "$g" || true; else strip -S -x "$g" || true; fi ;;
      *.a) bash scripts/strip_staticlib.sh "$g" 2>&1 | tail -n 2
           if [ "$KIND" = ios ]; then strip -S -x "$g" || true; else "$STRIP" --strip-debug --discard-all "$g" 2>/dev/null || true; fi ;;
    esac
    echo "[$profile] $(basename "$f"): built $b bytes, shipped $(wc -c < "$g") bytes"
  done
done
ls -l "$OUT"/*/ 2>/dev/null
echo "=== END ==="
