#!/usr/bin/env bash
# android_keyboard_lab.sh [<App>] (default AzWidgets): the keyboard lab of the Android shell (engine ledger E13): the real app on the emulator,
# the page scrolled by real swipes until a text field stands in the lower part of the screen, a real tap raising the soft keyboard, and the verdict:
# is the field still above the keyboard (scripts/ci/keyboard_lab.py). The same job on two refs (the state to compare against and the change) is the
# BEFORE and the AFTER.
#
#   scripts/remote.sh run <full sha | ref> ubuntu-22.04 'bash scripts/ci/android_keyboard_lab.sh AzWidgets' --codegen --artifacts 'demo-out/keyboard/**'
#
# AZ_KEYBOARD_LABEL names the field (default "Full name": the Every input type form of the widget showcase, far down its page), AZ_LAB_OUT the output
# folder (default demo-out/keyboard). Output: keyboard-lab.md / .json, shots/ (the pictures of the screen, the keyboard included), logcat.txt.
# The emulator is the lab's (scripts/ci/android_lab_common.sh: API 34 AOSP image, Pixel 6 profile, swiftshader_indirect).
set -uxo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
cd "$root"
app="${1:-AzWidgets}"
target=x86_64-linux-android
col=android-x86_64
out="${AZ_LAB_OUT:-demo-out/keyboard}"
mkdir -p "$out" demo-out/libs demo-out/apps demo-out/results
if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
  sudo rm -rf /usr/share/dotnet /opt/ghc /usr/local/.ghcup /opt/hostedtoolcache/CodeQL 2>/dev/null || true
  python3 -c 'import tomllib' 2>/dev/null || python3 -m pip install --quiet --user tomli==2.2.1 || exit 1
  # the emulator's qemu needs libpulse (the other labs get it with the ffmpeg they install for their recordings)
  sudo apt-get install -y libpulse0 >/dev/null 2>&1 || echo "libpulse0 could not be installed"
fi
# shellcheck source=scripts/ci/android_lab_common.sh
. "$here/android_lab_common.sh"
lab_sdk "$out" || exit 2
rustup target add "$target"
python3 scripts/demo_apps.py plan --e2e | tee demo-out/plan.txt
features="$(python3 scripts/demo_apps.py features "$col" mobile)"
echo "FEATURES mobile: $features"
bash scripts/demo_lib.sh android "$target" "$features" "demo-out/libs/demolib-$col-mobile" || { echo "LIB mobile FAILED"; exit 3; }
python3 scripts/demo_build.py android --target "$target" --apps "$app" --libs demo-out/libs --out demo-out/apps --results demo-out/results --variant "" \
  || echo "demo_build.py returned non-zero"
apk="demo-out/apps/$app-$col.apk"
[ -e "$apk" ] || { echo "no $apk: $app did not build"; exit 4; }
lab_emulator_up "$out" || exit 5
python3 "$here/keyboard_lab.py" --out "$out" --apk "$apk" --label "${AZ_KEYBOARD_LABEL:-Full name}" 2>&1 | tee "$out/lab.log"
status=${PIPESTATUS[0]}
# A second pass with a field of the first screen (the TextArea, whose lower part the keyboard covers without any scrolling): the app is started cold again
# (the hunt for the form far down the page can fail where this cannot, and the two together say more than one).
python3 "$here/keyboard_lab.py" --out "$out/first-screen" --apk "$apk" --label "${AZ_KEYBOARD_LABEL_2:-TextArea}" 2>&1 | tee "$out/lab-first-screen.log"
status2=${PIPESTATUS[0]}
[ "$status" = 0 ] || [ "$status" = 3 ] || status=$status2
lab_emulator_down
# the verdict is the report's, not the job's: a keyboard over the field is the finding this job exists to show (exit 3 of the lab), not a broken job
[ "$status" = 3 ] && status=0
exit "$status"
