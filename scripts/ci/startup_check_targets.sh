#!/usr/bin/env bash
# Does what the startup work changed COMPILE on the targets that no runner of this work builds natively: Windows (the
# Win32 shell and the registry reads that replaced the reg.exe / PowerShell processes), Android (the bionic property
# reader, the app's font cache path, the shell's marks), iOS (the shell's call of the layout pass) and macOS (the
# shell's marks and its exit at the first frame)? `cargo check` links nothing, so one Ubuntu runner does all four, each
# in a target directory of its own so that they run side by side (cargo locks a target directory).
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash scripts/ci/startup_check_targets.sh' --codegen
set +e
# Which checks run: the names given (windows, ios, android, macos), all four by default.
wanted="${*:-windows ios android macos}"
mkdir -p out
. "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/sdk_install.sh"
# (the two downloads below were `>/dev/null 2>&1`: a target or the cross compiler that did not arrive showed up as an error of a cargo check much later)
az_rustup_target_add x86_64-pc-windows-gnu aarch64-apple-ios aarch64-apple-darwin || { echo "rustup targets could not be installed (the lines of the tries are above)"; exit 3; }
# ring's build script compiles C for the Windows target: the MinGW cross compiler (the runner image does not ship it)
az_retry 3 20 sudo apt-get install -y -qq gcc-mingw-w64-x86-64 || { echo "gcc-mingw-w64-x86-64 could not be installed (the lines of the tries are above)"; exit 3; }
echo "=== runner: $(uname -a), cores $(nproc), checks: $wanted, mingw: $(command -v x86_64-w64-mingw32-gcc)"

check() {
    name="$1"
    shift
    case " $wanted " in *" $name "*) ;; *) return;; esac
    ( "$@" > "out/check-$name.log" 2>&1; echo "$?" > "out/check-$name.rc" ) &
}

# The Win32 shell, with the feature set scripts/mobile-check-all.sh checks it with (build-dll would drag in the database
# stack, whose build script needs a Windows resource compiler this runner does not have): the registry reads, the
# first-present marks, the window's steps
check windows env CARGO_TARGET_DIR="$PWD/target-windows" \
    cargo check -p azul-dll --lib --release --target x86_64-pc-windows-gnu --no-default-features \
    --features std,logging,link-static,a11y --message-format short
# The iOS shell, with the feature set scripts/mobile-check-all.sh checks it with
check ios env CARGO_TARGET_DIR="$PWD/target-ios" \
    cargo check -p azul-dll --lib --release --target aarch64-apple-ios --no-default-features \
    --features std,logging,link-static,a11y --message-format short
# The macOS shell (the first-present marks, the exit at the first frame, the accessibility mode of the first layout), with the
# same feature set: a Linux runner type-checks it for the Apple target (nothing is linked), so a change of the macOS shell is
# compiled before the macOS runner's release build gets to it
check macos env CARGO_TARGET_DIR="$PWD/target-macos" \
    cargo check -p azul-dll --lib --release --target aarch64-apple-darwin --no-default-features \
    --features std,logging,link-static,a11y --message-format short
# The Android shell, with the features an APK's libazul is built with (scripts/ci/android_check.sh)
check android env CARGO_TARGET_DIR="$PWD/target-android" bash scripts/ci/android_check.sh aarch64-linux-android
wait

status=0
for name in $wanted; do
    rc="$(cat "out/check-$name.rc" 2>/dev/null || echo missing)"
    if [ "$rc" = "0" ]; then
        echo "CHECK $name: ok"
    else
        status=1
        echo "CHECK $name: FAILED (exit $rc)"
        grep -E "^error|error\[E|warning: unused|^  -->|-->" "out/check-$name.log" | head -60
        echo "--- end of the log"
        tail -25 "out/check-$name.log"
    fi
done
exit "$status"
