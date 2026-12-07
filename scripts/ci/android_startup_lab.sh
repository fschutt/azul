#!/usr/bin/env bash
# android_startup_lab.sh: the COLD-START LAB of the Android shell (ledger E46 / E47 / E60): what a person sees between the system's starting
# window and the first picture, frame by frame, with the engine taken out of the question.
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/android_startup_lab.sh' --artifacts 'demo-out/lab/**'
#   (no --codegen, no cargo: the control APKs are built in about a minute each, the emulator boots in about five)
#
# The control APK (scripts/startup-control) is the REAL Java side of an Azul APK (scripts/android: AzulActivity, the bridges, the manifest
# and the theme) over a stand-in native library that does to the window what the Rust shell does, with the layout's cost replaced by a
# sleep. Three builds of the Java side:
#   before  the commit AZ_LAB_BEFORE_REF (default: master 98d415cb4e, the state E60 measured): its whole scripts/android directory
#   none    `before` with the starting-window hold taken out (the system's own behaviour)
#   tree    the checkout this job runs in (what a change under test does)
#   fade    the tree without the cut of the starting window's exit (AzulActivity `Splash31.cut`): the system's own exit animation, a cross-fade
#           in the light mode and a fade through a window with no icon and no page in the night mode
#   assets36   the tree with `assetsPaths` in android:configChanges, the token read from the android-36 jar (ledger A11Y-6: a change of the contrast level
#              or of a runtime resource overlay is a change of the asset paths, which an activity must name to be spared the restart)
#   assetshex  the same with the number (the value of every other token of the list, ORed with 0x80000000) and the android-34 jar, when `aapt2 link` takes it
#   longhold   the tree with the hold of the window's first draw at 30 s instead of 4 s: what the PLATFORM does with a window that never draws, alone
# (scripts/ci/android_manifest_probe.sh runs first and says which ways of writing the value `aapt2 link` takes: demo-out/lab/probe/probe.md)
# and the rows of scripts/ci/startup_lab.py (DEFAULT_ROWS, or a JSON file: AZ_LAB_ROWS), each AZ_LAB_STARTS cold starts (default 4), recorded
# with adb screenrecord at 30 fps like scripts/ci/flicker_audit.py does and cut into frames: the verdict is the run lengths of the frames of
# the starting window (S), of black (B), of the first picture (1) and of the settled one (2).
#
# Output, demo-out/lab/: lab.md (the table, the run lengths and the system's own events of every start), lab.json, <row>/strip.png (a contact
# sheet of the first start), <row>/start1/cold.mp4 and logcat.txt of every start. AZ_LAB_ONLY="text text": only the rows whose name holds one of them.
# AZ_LAB_VARIANTS="tree before": only these builds (words: tree fade assets longhold before probe; default all, `tree` is always built).
# The emulator is the QA's (API 34 AOSP image, Pixel 6 profile, swiftshader_indirect: AZ_ANDROID_IMAGE / AZ_ANDROID_DEVICE / AZ_LAB_GPU change it).
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
cd "$root"
out="${AZ_LAB_OUT:-demo-out/lab}"
starts="${AZ_LAB_STARTS:-4}"
before_ref="${AZ_LAB_BEFORE_REF:-98d415cb4edd27927b3ba397df9336de9ca03225}"
mkdir -p "$out" demo-out/lab-apks

if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
  sudo rm -rf /usr/share/dotnet /opt/ghc /usr/local/.ghcup /opt/hostedtoolcache/CodeQL 2>/dev/null || true
  command -v ffmpeg >/dev/null 2>&1 || sudo apt-get install -y ffmpeg >/dev/null 2>&1 || echo "ffmpeg could not be installed"
fi
# shellcheck source=scripts/ci/android_lab_common.sh
. "$here/android_lab_common.sh"
lab_sdk "$out" || exit 2
want() {   # want <variant>: whether AZ_LAB_VARIANTS (default: all) names it
  case " ${AZ_LAB_VARIANTS:-all} " in *" all "*|*" $1 "*) return 0 ;; esac
  return 1
}
if want probe; then bash "$here/android_manifest_probe.sh" "$out/probe" || echo "the manifest probe failed"; fi

# ---- the control APKs
build() {   # build <name> <extra build.sh options...>
  local name="$1"; shift
  bash scripts/startup-control/build.sh "demo-out/lab-apks/$name.apk" --package "com.azul.startctl.$name" "$@" >"$out/build-$name.log" 2>&1 \
    && tail -n 1 "$out/build-$name.log" || { echo "the $name control did not build:"; tail -n 30 "$out/build-$name.log"; return 1; }
}
apks=()
build tree && apks+=(--apk "tree=demo-out/lab-apks/tree.apk")
if want fade; then
# FADE: the tree without the cut of the starting window's exit: the system's own exit animation (what the tree had before the cut was adopted, and what
# the control rows `fade-*` measure against `tree-*`, which has the cut)
fade="demo-out/lab-fade"
mkdir -p "$fade" && cp -R scripts/android/. "$fade/"
python3 - "$fade/AzulActivity.java" <<'PY'
import sys
p = sys.argv[1]
s = open(p).read()
cut = "        if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.S) {\n            Splash31.cut(this);\n        }\n"
assert cut in s, "the cut of the starting window's exit is not where the lab expects it"
open(p, "w").write(s.replace(cut, "", 1))
PY
build fade --android-dir "$fade" && apks+=(--apk "fade=demo-out/lab-apks/fade.apk")
fi
if want assets; then
# ASSETS36 / ASSETSHEX: the tree's manifest with the asset paths among the changes the activity takes itself (see the header)
manifest_with() {   # manifest_with <dir> <configChanges value>: a copy of scripts/android with that value in the activity's android:configChanges
  mkdir -p "$1" && cp -R scripts/android/. "$1/"
  python3 - "$1/AndroidManifest.xml" "$2" <<'PY'
import re, sys
p, value = sys.argv[1], sys.argv[2]
s = open(p).read()
s, n = re.subn(r'android:configChanges="[^"]*"', f'android:configChanges="{value}"', s, count=1)
assert n == 1, "the activity's configChanges is not where the lab expects it"
open(p, "w").write(s)
PY
}
names="$(sed -n 's/.*android:configChanges="\([^"]*\)".*/\1/p' scripts/android/AndroidManifest.xml | head -n 1)"
echo "configChanges of the tree: $names"
case "$names" in
  *assetsPaths*) echo "the tree's manifest has assetsPaths: the variants below are the tree" ;;
esac
platform36="$ANDROID_HOME/platforms/android-36"
if [ -f "$platform36/android.jar" ]; then
  manifest_with demo-out/lab-assets36 "${names%|assetsPaths}|assetsPaths"
  build assets36 --android-dir demo-out/lab-assets36 --link-platform "$platform36" && apks+=(--apk "assets36=demo-out/lab-apks/assets36.apk")
else
  echo "no android-36 platform: no assets36 control"
fi
if [ -s "$out/probe/hex_value.txt" ]; then
  manifest_with demo-out/lab-assetshex "$(cat "$out/probe/hex_value.txt")"
  build assetshex --android-dir demo-out/lab-assetshex && apks+=(--apk "assetshex=demo-out/lab-apks/assetshex.apk")
else
  echo "the probe found no number aapt2 takes: no assetshex control"
fi
fi
if want longhold; then
# LONGHOLD: the hold of the window's first draw at 30 s (the Java's own limit out of the way): what the platform does by itself
longhold="demo-out/lab-longhold"
mkdir -p "$longhold" && cp -R scripts/android/. "$longhold/"
python3 - "$longhold/AzulActivity.java" <<'PY'
import re, sys
p = sys.argv[1]
s = open(p).read()
s, n = re.subn(r"FIRST_DRAW_HOLD_MS = \d+;", "FIRST_DRAW_HOLD_MS = 30000;", s, count=1)
assert n == 1, "the hold's limit is not where the lab expects it"
open(p, "w").write(s)
PY
build longhold --android-dir "$longhold" && apks+=(--apk "longhold=demo-out/lab-apks/longhold.apk")
fi
# BEFORE: the whole scripts/android directory of the old commit (a shallow checkout has no history: fetch just that commit)
old="demo-out/lab-before"
mkdir -p "$old"
if ! want before; then
  echo "no before build (AZ_LAB_VARIANTS)"
elif git fetch --depth=1 origin "$before_ref" >"$out/fetch-before.log" 2>&1 && git archive FETCH_HEAD scripts/android | tar -x -C "$old"; then
  build before --android-dir "$old/scripts/android" && apks+=(--apk "before=demo-out/lab-apks/before.apk")
  # NONE: the same without the hold: the call is the one line that sets it up (a commit after the E60 hold has none: no such control)
  none="demo-out/lab-none"
  if grep -q "Splash31.hold(this);" "$old/scripts/android/AzulActivity.java"; then
    mkdir -p "$none" && cp -R "$old/scripts/android/." "$none/"
    python3 - "$none/AzulActivity.java" <<'PY'
import sys
p = sys.argv[1]
s = open(p).read()
open(p, "w").write(s.replace("Splash31.hold(this);", "/* no hold: the system's own behaviour */"))
PY
    build none --android-dir "$none" && apks+=(--apk "none=demo-out/lab-apks/none.apk")
  else
    echo "the BEFORE commit has no Splash31.hold: no none control"
  fi
else
  echo "could not fetch $before_ref (see $out/fetch-before.log): no before / none builds"
fi
[ "${#apks[@]}" -gt 0 ] || { echo "no control APK built"; exit 3; }

# ---- the emulator
lab_emulator_up "$out" || exit 5

# ---- the lab
only=()
for o in ${AZ_LAB_ONLY:-}; do only+=(--only "$o"); done
python3 "$here/startup_lab.py" run --out "$out" "${apks[@]}" --starts "$starts" ${AZ_LAB_ROWS:+--rows "$AZ_LAB_ROWS"} ${only[@]+"${only[@]}"} 2>&1 | tee "$out/lab.log"

lab_emulator_down
exit 0
