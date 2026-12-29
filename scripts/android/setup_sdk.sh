#!/usr/bin/env bash
# setup_sdk.sh: everything a Linux x86_64 host needs to build the Android apps, in user space, from official sources only.
#
#   AZ_ACCEPT_ANDROID_LICENSE=yes bash scripts/android/setup_sdk.sh [ROOT]       ROOT: default ~/android-sdk
#   . ROOT/env.sh                                                                 ANDROID_HOME, ANDROID_NDK_HOME, JAVA_HOME
#
# What it installs (exact versions, exact bytes; a second run downloads nothing):
#   JDK 17 (Eclipse Temurin), Android command line tools, platform-tools, build-tools 34.0.0, platforms 34 and 36,
#   NDK 27.0.12077973 (the version .cargo/config.toml and demos.yml name), the Rust targets of the pinned toolchain, resvg.
#
# The sha256 of the Google archives were taken from files whose sha1 agreed with Google's own package index
# (https://dl.google.com/android/repository/repository2-3.xml, 2026-12-21; the index has sha1 only). The JDK's is Adoptium's own.
#
# The Android SDK License Agreement (https://developer.android.com/studio/terms) has to be accepted by a person who may do so:
# the script stops unless AZ_ACCEPT_ANDROID_LICENSE=yes says that this happened.
#
# The emulator is not installed: it needs /dev/kvm to be of use. The last lines say whether this host has it.
set -euo pipefail

[ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || { echo "setup_sdk: Linux x86_64 only" >&2; exit 2; }
[ "${AZ_ACCEPT_ANDROID_LICENSE:-}" = yes ] || {
  echo "setup_sdk: read https://developer.android.com/studio/terms, then set AZ_ACCEPT_ANDROID_LICENSE=yes" >&2; exit 2; }
for tool in curl unzip tar sha256sum; do command -v "$tool" >/dev/null || { echo "setup_sdk: $tool is missing" >&2; exit 2; }; done

ROOT="${1:-$HOME/android-sdk}"
GOOGLE=https://dl.google.com/android/repository
TEMURIN=https://github.com/adoptium/temurin17-binaries/releases/download/jdk-17.0.21.1%2B2
RUST_TARGETS="aarch64-linux-android x86_64-linux-android"
NDK=27.0.12077973
RESVG=0.50.0
mkdir -p "$ROOT"
ROOT="$(cd "$ROOT" && pwd)"
WORK="$ROOT/.setup"
rm -rf "${WORK:?}"
mkdir -p "$WORK"
trap 'rm -rf "${WORK:?}"' EXIT

# package FOLDER URL SHA256 TOP: the archive's folder TOP becomes ROOT/FOLDER. The sha256 is written into it last, so a folder without
# it (a run that was cut off) or with another one (a new version in this script) is made again.
package() {
  local folder="$1" url="$2" sha="$3" top="$4" file unpacked
  if [ "$(cat "$ROOT/$folder/.sha256" 2>/dev/null)" = "$sha" ]; then echo "have    $folder"; return 0; fi
  file="$WORK/archive"
  unpacked="$WORK/unpacked"
  rm -rf "${file:?}" "${unpacked:?}"
  mkdir -p "$unpacked"
  curl -fsSL --proto '=https' --retry 3 --connect-timeout 30 --speed-limit 1000 --speed-time 60 -o "$file" "$url"
  echo "$sha  $file" | sha256sum -c - >/dev/null || { echo "setup_sdk: $url is not the expected file" >&2; exit 3; }
  case "$url" in
    *.zip) unzip -q "$file" -d "$unpacked" ;;
    *)     tar -xzf "$file" -C "$unpacked" ;;
  esac
  [ -d "$unpacked/$top" ] || { echo "setup_sdk: $url has no folder $top" >&2; exit 3; }
  echo "$sha" > "$unpacked/$top/.sha256"
  rm -rf "${ROOT:?}/$folder"
  mkdir -p "$(dirname "$ROOT/$folder")"
  mv "$unpacked/$top" "$ROOT/$folder"
  echo "new     $folder"
}

package jdk "$TEMURIN/OpenJDK17U-jdk_x64_linux_hotspot_17.0.21.1_2.tar.gz" \
  0b0ac5eab6db6abaec68c9913bcddb31321e5da411c45073d520d9c125e6f7b4 "jdk-17.0.21.1+2"
package cmdline-tools/latest "$GOOGLE/commandlinetools-linux-17093898_latest.zip" \
  c71a5ad028f8cd0ed744b0876beb0007f93d082a7ba3e215685bb2b6420da9d3 cmdline-tools
package platform-tools "$GOOGLE/platform-tools_r37.0.3-linux.zip" \
  214548146cadb2ca3508143d8a1d4be4c59de5bb837253e3ede89ed74cf450d1 platform-tools
package build-tools/34.0.0 "$GOOGLE/build-tools_r34-linux.zip" \
  e858c4b60069d0431051b225d384413b1643e1289b00a4825aed347f25bd510f android-14
package platforms/android-34 "$GOOGLE/platform-34-ext7_r03.zip" \
  16fdb74c55e59ae3ef52def135aec713508467bd56d7dabcd8c9be31fa8b20f3 android-34
package platforms/android-36 "$GOOGLE/platform-36_r02.zip" \
  37607369a28c5b640b3a7998868d45898ebcb777565a0e85f9acf36f29631d2e android-36
package "ndk/$NDK" "$GOOGLE/android-ndk-r27-linux.zip" \
  2f17eb8bcbfdc40201c0b36e9a70826fcd2524ab7a2a235e2c71186c302da1dc android-ndk-r27

{
  printf 'export %s=%q\n' ANDROID_HOME "$ROOT" ANDROID_SDK_ROOT "$ROOT" ANDROID_NDK_HOME "$ROOT/ndk/$NDK" JAVA_HOME "$ROOT/jdk"
  printf 'export PATH=%q:"$PATH"\n' "$ROOT/jdk/bin:$ROOT/resvg/bin:$ROOT/build-tools/34.0.0:$ROOT/platform-tools:$ROOT/cmdline-tools/latest/bin"
} > "$ROOT/env.sh"
# shellcheck disable=SC1091
. "$ROOT/env.sh"

# The toolchain is the one rust-toolchain.toml pins (or RUSTUP_TOOLCHAIN, when the caller set it).
command -v rustup >/dev/null || { [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"; }
channel="${RUSTUP_TOOLCHAIN:-$(sed -n 's/^channel *= *"\(.*\)"/\1/p' "$(dirname "$0")/../../rust-toolchain.toml" 2>/dev/null || true)}"
[ -n "$channel" ] || { echo "setup_sdk: no rust-toolchain.toml next to the scripts: set RUSTUP_TOOLCHAIN" >&2; exit 4; }
# shellcheck disable=SC2086
rustup target add --toolchain "$channel" $RUST_TARGETS

# resvg draws the app icons (scripts/app_icons.py). crates.io's index carries the sha256 of the crate, --locked those of its dependencies.
if [ "$("$ROOT/resvg/bin/resvg" --version 2>/dev/null)" = "$RESVG" ]; then echo "have    resvg"; else
  CARGO_TARGET_DIR="$WORK/resvg" cargo "+$channel" install --quiet --locked --root "$ROOT/resvg" "resvg@$RESVG"
  echo "new     resvg"
fi

# Every tool the build calls starts.
"$JAVA_HOME/bin/javac" -version
"$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android24-clang" --version | head -1
aapt2 version
apksigner --version >/dev/null
d8 --version | head -1
if [ -r /dev/kvm ] && [ -w /dev/kvm ]; then
  echo "emulator: /dev/kvm is there: sdkmanager 'emulator' 'system-images;android-34;default;x86_64'"
else
  echo "emulator: not possible here, this host has no usable /dev/kvm"
fi
echo "setup_sdk: done, use it with: . $ROOT/env.sh"
