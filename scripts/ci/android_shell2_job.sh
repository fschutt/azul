#!/usr/bin/env bash
# android_shell2_job.sh: ONE runner job for the Android shell's second round (ledger rows E20 / E62, WPS-2, WPS-3, A11Y-6), on the REAL engine.
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/android_shell2_job.sh' --codegen --artifacts 'demo-out/shell2/**
#   demo-out/results/*'
#
# It builds the plain phone library of the tree it runs in (and, when there is time left, the `mobile-e2e` one), the apps AzMaps AzWidgets AzWriter against
# it, and then, on API 34 AOSP emulators (Pixel 6 profile, swiftshader_indirect, the QA's):
#   1  E20 / E62: AzMaps started AZ_SHELL2_MAPS_STARTS (3) times; the engine's warnings and AzMaps' own counters (AZ_LOG=warn, AZMAPS_STATS=1) are in the log;
#      the device's own picture 20, 45 and 75 s after each start (demo-out/shell2/azmaps/start<N>/NN-<seconds>s.png), the map must show its tiles in every one
#      of the later pictures (f4cd213b60: the CPU renderer drains the VirtualView updates);
#   2  the lab on the real apps (scripts/ci/startup_lab.py): AzWidgets and AzWriter, light and night, cold starts and the relaunch (WPS-2, WPS-3), and the
#      live rows: the night mode and the contrast level switched under the running app (A11Y-6): the app must live through both, in its process
#      (demo-out/shell2/lab/lab.md);
#   3  the e2e variant (needs time: skipped when more than AZ_SHELL2_E2E_BY seconds, default 5000, have gone): the diagnosis scenario of the tab content
#      flag on the phone (scripts/ci/a11y/tab_fold_phone_diag.json) and the two a11y_reduced_motion tests with their `only_on` gate taken off, in a COPY
#      of the files (the repo's are not touched): demo-out/shell2/e2e/.
#   H  the host tests of the Android work (scripts/ci/android_host_tests.sh: the android_core tests and every dll/tests/android_* contract): demo-out/shell2/host-tests.log
#   0  (first, no engine, about 15 minutes): what the window's first draw does with the engine's words (WPS-3), on the control APK of this tree
#      (scripts/ci/lab_rows_first_picture.json): `insetsMissing` / `insetsFinal` (the page must not move when the second picture comes inside the wait,
#      and the wait ends at its limit when it comes later), `engineStarted` (a first layout of 7 s and of 18 s is held on the starting window, no black),
#      `firstPictureFailed` (the window does not wait), and what the PLATFORM does with a window that never draws for 22 s: demo-out/shell2/lab-insets/lab.md.
#  P  the lab on the real apps on a Pixel 8 profile with its camera cutout (AZ_ANDROID_DEVICE=pixel_8 and the overlay, the QA's): the window's insets
#     and the app's request of the system bars with a cutout in them (demo-out/shell2/lab8/lab.md, and the activity's words about the first draw)
#  A  the newest platform the runner has an image of (API 36: the `default` image, or `google_apis`): the control rows of 0 and the lab on the real apps
#     with the live rows, for the contrast level and the night mode on a newer Android (demo-out/shell2/lab36-control/, lab36/)
# AZ_SHELL2_STEPS picks the steps (words: insets host maps lab pixel8 e2e api36; default: insets host maps lab e2e). Every step goes on whatever the one
# before said; the verdicts are in the files.
set -uxo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
cd "$root"
t0=$(date +%s)
target=x86_64-linux-android
col=android-x86_64
out="${AZ_SHELL2_OUT:-demo-out/shell2}"
mkdir -p "$out" demo-out/libs demo-out/apps demo-out/results
if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
  sudo rm -rf /usr/share/dotnet /opt/ghc /usr/local/.ghcup /opt/hostedtoolcache/CodeQL 2>/dev/null || true
  python3 -c 'import tomllib' 2>/dev/null || python3 -m pip install --quiet --user tomli==2.2.1 || exit 1
  command -v ffmpeg >/dev/null 2>&1 || sudo apt-get install -y ffmpeg >/dev/null 2>&1 || echo "ffmpeg could not be installed"
fi
# shellcheck source=scripts/ci/android_lab_common.sh
. "$here/android_lab_common.sh"
lab_sdk "$out" || exit 2
steps=" ${AZ_SHELL2_STEPS:-insets host maps lab e2e} "
want() {   # want <step>: whether AZ_SHELL2_STEPS (default: insets host maps lab e2e) names it
  case "$steps" in *" $1 "*) return 0 ;; esac
  return 1
}
# ---- 0  the insets wait on the control stand-in (no cargo)
if want insets; then
  AZ_LAB_OUT="$out/lab-insets" AZ_LAB_VARIANTS="tree longhold" AZ_LAB_ROWS=scripts/ci/lab_rows_first_picture.json AZ_LAB_STARTS="${AZ_SHELL2_INSETS_STARTS:-4}" \
    bash "$here/android_startup_lab.sh" || echo "the insets control did not run"
fi
rustup target add "$target"
python3 scripts/demo_apps.py plan --e2e | tee demo-out/plan.txt

if want host || want maps || want lab || want pixel8 || want api36; then
  features="$(python3 scripts/demo_apps.py features "$col" mobile)"
  echo "FEATURES mobile: $features"
  start=$(date +%s)
  bash scripts/demo_lib.sh android "$target" "$features" "demo-out/libs/demolib-$col-mobile" || { echo "LIB mobile FAILED"; exit 3; }
  echo "LIB mobile SECONDS: $(( $(date +%s) - start ))"
  apps="AzMaps AzWidgets AzWriter"
  python3 scripts/demo_build.py android --target "$target" --apps "$apps" --libs demo-out/libs --out demo-out/apps --results demo-out/results --variant "" \
    || echo "demo_build.py returned non-zero: apps that did not build are skipped below"
  ls -la demo-out/apps
fi

# ---- the host tests of the Android work (android_core, the contracts of the Java glue): what a change of the tree must keep green
if want host; then
  mkdir -p "$out"
  bash scripts/ci/android_host_tests.sh >"$out/host-tests.log" 2>&1
  echo "HOST TESTS EXIT: $?" | tee -a "$out/host-tests.log"
  tail -n 40 "$out/host-tests.log"
fi

# ---- 1  E20 / E62: AzMaps on the CPU renderer shows its tiles ------------------------------------------------------------
maps_apk="demo-out/apps/AzMaps-$col.apk"
mkdir -p "$out/azmaps-emulator" "$out/lab" "$out/e2e"
if want maps; then
  if [ -e "$maps_apk" ] && lab_emulator_up "$out/azmaps-emulator"; then
    badging="$("$ANDROID_HOME/build-tools/34.0.0/aapt2" dump badging "$maps_apk" 2>/dev/null)"
    pkg="$(echo "$badging" | sed -n "s/^package: name='\([^']*\)'.*/\1/p" | head -n 1)"
    act="$(echo "$badging" | sed -n "s/^launchable-activity: name='\([^']*\)'.*/\1/p" | head -n 1)"
    adb install -r -t "$maps_apk" >"$out/azmaps-install.log" 2>&1
    adb shell settings put global window_animation_scale 0 >/dev/null 2>&1 || true
    # the engine's warnings (every failed tile fetch is one) and AzMaps' own counters, through the engine's own property
    adb shell setprop debug.az.env 'AZ_LOG=warn;AZMAPS_STATS=1' >/dev/null 2>&1 || true
    for n in $(seq 1 "${AZ_SHELL2_MAPS_STARTS:-3}"); do
      d="$out/azmaps/start$n"; mkdir -p "$d"
      adb shell am force-stop "$pkg" >/dev/null 2>&1
      adb shell input keyevent KEYCODE_HOME >/dev/null 2>&1; sleep 2
      adb logcat -b all -c
      adb shell am start -W -n "$pkg/$act" >"$d/start.log" 2>&1
      waited=0
      for s in 20 45 75; do
        sleep $(( s - waited )); waited=$s
        adb exec-out screencap -p >"$d/$(printf '%02d' "$s")-${s}s.png" 2>/dev/null || true
      done
      adb logcat -b all -d -v threadtime >"$d/logcat.txt" 2>&1
      # what the app said about its tiles and every failure to fetch one (warn and error lines of the engine)
      grep -E "AZ_MAP_TILES|AZ_MAP_TILE|AZ_MAP_RENDER|tile" "$d/logcat.txt" | head -n 120 >"$d/tile-lines.txt" || true
      grep -E " W |RustStdoutStderr.*(warn|WARN|error|ERROR|failed|fetch)" "$d/logcat.txt" | grep -iE "tile|fetch|http|dns|timeout|ssl|connect" | head -n 120 >"$d/fetch-warnings.txt" || true
      adb shell pidof "$pkg" >"$d/pid-after.txt" 2>&1
    done
    adb shell setprop debug.az.env '' >/dev/null 2>&1 || true
    lab_emulator_down
  else
    echo "no AzMaps proof: $([ -e "$maps_apk" ] && echo 'the emulator did not come up' || echo "$maps_apk was not built")"
  fi
fi

# ---- the lab on the real apps (scripts/ci/startup_lab.py): cold starts, the relaunch, and, with `--real-live`, the live changes -----------
real_lab() {   # real_lab <out dir> <starts> [startup_lab.py options]: AzWidgets and AzWriter on the emulator the caller set up (LAB_IMAGE, LAB_DEVICE)
  local dir="$1" n="$2"; shift 2
  local lab_apks=() app apk
  for app in AzWidgets AzWriter; do
    apk="demo-out/apps/$app-$col.apk"
    if [ -e "$apk" ]; then lab_apks+=(--apk "$app=$apk"); else echo "no $apk: $app did not build"; fi
  done
  mkdir -p "$dir"
  if [ "${#lab_apks[@]}" -gt 0 ] && lab_emulator_up "$dir"; then
    python3 "$here/startup_lab.py" run --out "$dir" --real "$@" "${lab_apks[@]}" --starts "$n" 2>&1 | tee "$dir/lab.log"
    lab_emulator_down
  else
    echo "no lab in $dir"
  fi
}
first_draw_words() {   # first_draw_words <lab dir>: what the activity said about the window's first draw, in every start of the lab
  echo "== the activity's words about the first draw in $1"
  cat "$1"/*/start*/logcat.txt "$1"/*/start*/relaunch-logcat.txt 2>/dev/null | grep -oE "AzulActivity: the window's first draw[^\"]*|AzulActivity: [^\"]*insets were not final[^\"]*" \
    | sed -E 's/[0-9]+ ms/N ms/g' | sort | uniq -c | sort -rn || true
}

# ---- 2  the lab on the real apps: cold starts, the relaunch, and the live changes (WPS-2, WPS-3, A11Y-6) -----------------------------
if want lab; then
  real_lab "$out/lab" "${AZ_SHELL2_LAB_STARTS:-4}" --real-live
  first_draw_words "$out/lab"
fi

# ---- P  the same on a Pixel 8 profile with its camera cutout -----------------------------------------------------------------------
if want pixel8; then
  LAB_DEVICE=pixel_8 AZ_ANDROID_OVERLAYS="${AZ_SHELL2_P8_OVERLAY:-com.android.internal.emulation.pixel_8}" real_lab "$out/lab8" "${AZ_SHELL2_LAB_STARTS:-4}"
  first_draw_words "$out/lab8"
fi

# ---- 3  the e2e variant: the tab content flag on a phone -------------------------------------------------------------------------
if want e2e && [ $(( $(date +%s) - t0 )) -lt "${AZ_SHELL2_E2E_BY:-5000}" ]; then
  e2e_features="$(python3 scripts/demo_apps.py features "$col" mobile-e2e)"
  if bash scripts/demo_lib.sh android "$target" "$e2e_features" "demo-out/libs/demolib-$col-mobile-e2e"; then
    python3 scripts/demo_build.py android --target "$target" --apps AzWidgets --libs demo-out/libs --out demo-out/apps --results demo-out/results --variant mobile-e2e \
      || echo "demo_build.py (mobile-e2e) returned non-zero"
    e2e_apk="$(ls demo-out/apps/AzWidgets-e2e-$col.apk 2>/dev/null | head -n 1)"
    if [ -n "$e2e_apk" ]; then
      # a COPY of the files: the diagnosis, and the two tests of a11y_reduced_motion.json without their `only_on` (the repo's file is not touched)
      repo="$out/e2e-repo"; mkdir -p "$repo/apps/widgets/e2e"
      cp scripts/ci/a11y/tab_fold_phone_diag.json "$repo/apps/widgets/e2e/"
      python3 - apps/widgets/e2e/a11y_reduced_motion.json "$repo/apps/widgets/e2e/a11y_reduced_motion_ungated.json" <<'UNGATE'
import json, sys
tests = json.load(open(sys.argv[1]))
tests = tests if isinstance(tests, list) else [tests]
for t in tests:
    t.pop("only_on", None)
    t["name"] = t["name"] + "_ungated"
json.dump(tests, open(sys.argv[2], "w"), indent=1)
UNGATE
      if lab_emulator_up "$out/e2e"; then
        # AZ_SHELL2_E2E_RUNS times (default 1) on the one emulator: a flag that agrees with the frames once and not the next time is not an answer
        for run in $(seq 1 "${AZ_SHELL2_E2E_RUNS:-1}"); do
          mkdir -p "$out/e2e/run$run"
          python3 "$here/e2e_matrix.py" android --repo "$repo" --out "$out/e2e/run$run" --shots "$out/e2e/run$run/shots" --apk "$e2e_apk" 2>&1 | tee "$out/e2e/run$run/e2e.log"
        done
        lab_emulator_down
      fi
    else
      echo "no e2e APK of AzWidgets"
    fi
  else
    echo "LIB mobile-e2e FAILED"
  fi
elif want e2e; then
  echo "no time left for the e2e variant: $(( $(date +%s) - t0 )) s gone"
fi

# ---- A  a newer Android: the control rows and the lab on the real apps --------------------------------------------------------------
if want api36; then
  : >"$out/images-newer.txt"
  sdkmanager --list 2>/dev/null | tr -d ' ' | grep -E '^system-images;android-3[5-9]' | cut -d'|' -f1 | sort -u >"$out/images-newer.txt" || true
  cat "$out/images-newer.txt"
  image36=""
  for candidate in "${AZ_SHELL2_IMAGE36:-}" "system-images;android-36;default;x86_64" "system-images;android-36;google_apis;x86_64" \
                   "system-images;android-36.0;default;x86_64" "system-images;android-36.0;google_apis;x86_64"; do
    if [ -n "$candidate" ] && grep -qxF "$candidate" "$out/images-newer.txt"; then image36="$candidate"; break; fi
  done
  if [ -n "$image36" ]; then
    echo "API 36 image: $image36"
    AZ_LAB_OUT="$out/lab36-control" AZ_ANDROID_IMAGE="$image36" AZ_LAB_VARIANTS="tree longhold" AZ_LAB_ROWS=scripts/ci/lab_rows_first_picture.json \
      AZ_LAB_STARTS="${AZ_SHELL2_API36_STARTS:-2}" bash "$here/android_startup_lab.sh" || echo "the control lab of API 36 did not run"
    AZ_SDK_LOG="$out/sdkmanager36.log" az_sdk_install sdkmanager "$image36" || echo "the image $image36 did not install"
    LAB_IMAGE="$image36" real_lab "$out/lab36" "${AZ_SHELL2_API36_STARTS:-2}" --real-live
    first_draw_words "$out/lab36"
  else
    echo "no system image of API 35 or later is on offer (images-newer.txt): no API 36 proof"
  fi
fi
echo "JOB SECONDS: $(( $(date +%s) - t0 ))"
exit 0
