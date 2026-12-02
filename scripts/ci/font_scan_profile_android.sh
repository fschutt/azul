#!/usr/bin/env bash
# font_scan_profile_android.sh [<rust-fontconfig ref: a branch, a tag or a commit>]: where the time of a font scan goes on an Android emulator.
#
# Builds the `scan_profile` example of rust-fontconfig for x86_64-linux-android (the NDK's clang as the linker), boots an emulator
# (API 34, the Pixel 6 profile, 3 cores like the QA series), pushes the binary and runs it with `adb shell`: a cold scan (the
# first after the boot), a sweep of the builder threads, the slowest files, the manifest and a look at every font file.
#
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash scripts/ci/font_scan_profile_android.sh feat/scan-stats' --artifacts 'out/scan-*.txt'
set +e
ref="${1:-feat/scan-stats}"
mkdir -p out
echo "=== runner: $(uname -a), cores $(nproc)"
: "${ANDROID_HOME:=${ANDROID_SDK_ROOT:-/usr/local/lib/android/sdk}}"
export ANDROID_HOME ANDROID_SDK_ROOT="$ANDROID_HOME"
sdk="$ANDROID_HOME/cmdline-tools/latest/bin"
[ -x "$sdk/sdkmanager" ] || sdk="$(dirname "$(ls "$ANDROID_HOME"/cmdline-tools/*/bin/sdkmanager | tail -n 1)")"
export PATH="$sdk:$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$PATH"
image="system-images;android-34;default;x86_64"

if [ -e /dev/kvm ]; then
  echo 'KERNEL=="kvm", GROUP="kvm", MODE="0666", OPTIONS+="static_node=kvm"' | sudo tee /etc/udev/rules.d/99-kvm4all.rules >/dev/null
  sudo udevadm control --reload-rules && sudo udevadm trigger --name-match=kvm || true
else
  echo "no /dev/kvm on this runner: the emulator will be very slow or refuse to start"
fi
yes | sdkmanager --licenses >/dev/null 2>&1 || true
sdkmanager --install "emulator" "platform-tools" "$image" "ndk;27.0.12077973" >out/sdkmanager.log 2>&1 \
  || { echo "sdkmanager failed:"; tail -n 20 out/sdkmanager.log; exit 2; }

# the binary
export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/27.0.12077973"
tc="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"
rustup target add x86_64-linux-android
export CC_x86_64_linux_android="$tc/x86_64-linux-android26-clang"
export AR_x86_64_linux_android="$tc/llvm-ar"
export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER="$tc/x86_64-linux-android26-clang"
dir="${RUNNER_TEMP:-/tmp}/rfc-scan-profile"
rm -rf "$dir"
git clone -q https://github.com/fschutt/rust-fontconfig "$dir" && git -C "$dir" checkout -q "$ref" || { echo "cannot clone $ref"; exit 3; }
export CARGO_TARGET_DIR="$dir/target"
( cd "$dir" && echo "=== rust-fontconfig at $(git rev-parse --short HEAD) ($ref)" \
  && cargo build --release --target x86_64-linux-android --features "async-registry cache" --example scan_profile 2>&1 | tail -15 )
bin="$dir/target/x86_64-linux-android/release/examples/scan_profile"
[ -x "$bin" ] || { echo "the example did not build"; exit 3; }
ls -la "$bin"

# the emulator
adb kill-server >/dev/null 2>&1 || true
echo no | avdmanager create avd --force -n scan -k "$image" -d pixel_6 >out/avd.log 2>&1 || { cat out/avd.log; exit 2; }
{ echo "hw.keyboard=no"; echo "hw.ramSize=3072"; echo "disk.dataPartition.size=4G"; } >>"$HOME/.android/avd/scan.avd/config.ini" 2>/dev/null || true
nohup emulator -avd scan -no-window -no-audio -no-boot-anim -no-snapshot -gpu swiftshader_indirect -accel on \
  -memory 3072 -cores 3 -no-metrics >out/emulator.log 2>&1 &
emu=$!
adb start-server >/dev/null 2>&1
adb wait-for-device
booted=0
for _ in $(seq 1 150); do
  if [ "$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = "1" ]; then booted=1; break; fi
  kill -0 "$emu" 2>/dev/null || break
  sleep 5
done
[ "$booted" = 1 ] || { echo "the emulator did not boot"; tail -n 30 out/emulator.log; exit 2; }
echo "emulator booted: $(adb shell getprop ro.product.cpu.abi | tr -d '\r'), API $(adb shell getprop ro.build.version.sdk | tr -d '\r'), cores $(adb shell nproc | tr -d '\r')"
sleep 20
echo "font files on the device: $(adb shell 'find /system/fonts /product/fonts /system_ext/fonts -type f 2>/dev/null | wc -l' | tr -d '\r')"

adb push "$bin" /data/local/tmp/scan_profile >/dev/null && adb shell chmod 755 /data/local/tmp/scan_profile
echo "##### android emulator: the first scan after the boot"
adb shell /data/local/tmp/scan_profile --top 15 --manifest /data/local/tmp/scan-manifest.bin 2>&1 | tr -d '\r' | tee out/scan-android-cold.txt
echo "##### android emulator: a sweep of the builder threads, two scans each"
adb shell /data/local/tmp/scan_profile --threads 1 --threads 2 --threads 3 --repeat 2 --top 4 --manifest /data/local/tmp/scan-manifest.bin 2>&1 | tr -d '\r' | tee out/scan-android-sweep.txt
adb emu kill >/dev/null 2>&1 || true
kill "$emu" 2>/dev/null || true
