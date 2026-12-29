#!/usr/bin/env bash
# l10n_phone_job.sh <android|ios>: ONE runner job for the words said at the START of a phone app (E132): `start()` runs before any window or
# activity exists, so the language of the phone has to come from somewhere else. Android: its Java shell puts the first language of the
# framework's configuration in AZ_SYSTEM_LANGUAGE before System.loadLibrary runs the app's load-time constructor. iOS: AppConfig::create
# reads NSLocale.preferredLanguages. AzSheets names its first workbook there ("Book1", "Mappe1") and tells the title once its window is up
# (`AZSHEETS_DOC <title>`), the same way AzPhoto's desktop line `AZPHOTO_DOC` shows it (E123).
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/l10n_phone_job.sh android' --codegen --artifacts 'demo-out/l10n/**'
#   scripts/remote.sh run <ref> macos-15 'bash scripts/ci/l10n_phone_job.sh ios' --codegen --artifacts 'demo-out/l10n/**'
# Rows (the title the app tells, read from logcat or the console): German must say "Mappe1", English "Book1".
#   android  app-de, app-en: the person's per-app language (Android 13 and later, `cmd locale set-app-locales`), a cold start each;
#            system-de: the system's language (persist.sys.locale, the framework restarted), best effort: the rows above are required.
#   ios      system-en: a new Simulator speaks English; system-de: its global AppleLanguages is German, a cold start each.
# The last lines are one `RESULT <row> <expected> <got> PASS|FAIL` each; the exit code is 1 when a required row failed.
set -uxo pipefail
platform="${1:?android or ios}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# ABSOLUTE: the Simulator's launchd opens `--stdout=<path>` itself, so a relative path is refused ("denied by service delegate (SBMainWorkspace)")
out="$PWD/demo-out/l10n"
mkdir -p "$out" demo-out/libs demo-out/apps demo-out/results
failed=0

verdict() {   # verdict <row> <expected> <got> <required 1|0>
  local row="$1" want="$2" got="$3" required="$4" mark=PASS
  [ "$got" = "$want" ] || mark=FAIL
  echo "RESULT $row $want ${got:-none} $mark"
  if [ "$mark" = FAIL ] && [ "$required" = 1 ]; then failed=1; fi
}

title_of() {   # title_of <file>: the title of the last AZSHEETS_DOC line of a log
  grep -a 'AZSHEETS_DOC ' "$1" 2>/dev/null | tail -n 1 | sed 's/.*AZSHEETS_DOC //' | tr -d '\r' | sed 's/[[:space:]]*$//'
}

case "$platform" in
  android)
    target=x86_64-linux-android; col=android-x86_64
    if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
      sudo rm -rf /usr/share/dotnet /opt/ghc /usr/local/.ghcup /opt/hostedtoolcache/CodeQL 2>/dev/null || true
      python3 -c 'import tomllib' 2>/dev/null || python3 -m pip install --quiet --user tomli==2.2.1 || exit 1
      # the emulator's qemu needs libpulse (scripts/ci/android_keyboard_lab.sh)
      sudo apt-get install -y libpulse0 >/dev/null 2>&1 || echo "libpulse0 could not be installed"
    fi
    # shellcheck source=scripts/ci/android_lab_common.sh
    . "$here/android_lab_common.sh"
    lab_sdk "$out" || { echo "SDK FAILED"; exit 3; }
    rustup target add "$target"
    python3 scripts/demo_apps.py plan --e2e | tee demo-out/plan.txt
    features="$(python3 scripts/demo_apps.py features "$col" mobile)"
    echo "FEATURES mobile: $features"
    bash scripts/demo_lib.sh android "$target" "$features" "demo-out/libs/demolib-$col-mobile" || { echo "LIB FAILED"; exit 3; }
    python3 scripts/demo_build.py android --target "$target" --apps AzSheets --libs demo-out/libs --out demo-out/apps --results demo-out/results --variant "" \
      || echo "demo_build.py returned non-zero"
    ls -la demo-out/apps
    apk="demo-out/apps/AzSheets-$col.apk"
    [ -f "$apk" ] || { echo "no AzSheets APK"; exit 3; }
    aapt2="$ANDROID_HOME/build-tools/34.0.0/aapt2"
    badging="$("$aapt2" dump badging "$apk" 2>/dev/null || true)"
    pkg="$(echo "$badging" | sed -n "s/^package: name='\([^']*\)'.*/\1/p" | head -n 1)"
    act="$(echo "$badging" | sed -n "s/^launchable-activity: name='\([^']*\)'.*/\1/p" | head -n 1)"
    [ -n "$pkg" ] && [ -n "$act" ] || { echo "no package or activity in the badging"; exit 3; }
    echo "app: $pkg / $act"
    lab_emulator_up "$out" || { echo "EMULATOR FAILED"; exit 5; }
    adb install -r -t "$apk" >"$out/install.log" 2>&1 || { cat "$out/install.log"; exit 3; }
    adb logcat -G 16M >/dev/null 2>&1 || true

    # one cold start, then the title the app tells (the line comes when the window is up: up to a minute on an emulator)
    cold_start() {   # cold_start <row>
      local row="$1"
      local log="$out/$row.logcat.txt"
      adb shell am force-stop "$pkg" >/dev/null 2>&1
      adb logcat -c
      adb shell am start -W -S -n "$pkg/$act" >"$out/$row.am.txt" 2>&1
      for _ in $(seq 1 60); do
        adb logcat -d -s RustStdoutStderr:I >"$log" 2>&1
        grep -aq 'AZSHEETS_DOC ' "$log" && break
        sleep 2
      done
      adb logcat -d >"$out/$row.logcat-all.txt" 2>&1
      title_of "$log"
    }

    adb shell cmd locale set-app-locales "$pkg" --locales de-DE >"$out/set-de.txt" 2>&1; cat "$out/set-de.txt"
    adb shell cmd locale get-app-locales "$pkg" | tee "$out/get-de.txt"
    verdict app-de Mappe1 "$(cold_start app-de)" 1
    adb shell cmd locale set-app-locales "$pkg" --locales en-US >"$out/set-en.txt" 2>&1; cat "$out/set-en.txt"
    verdict app-en Book1 "$(cold_start app-en)" 1
    adb shell cmd locale set-app-locales "$pkg" --locales "" >/dev/null 2>&1

    # the system's own language: persist.sys.locale, the framework restarted (the image is rootable); the app has no language of its own then
    if adb root >"$out/root.txt" 2>&1; then
      sleep 3
      adb wait-for-device
      adb shell setprop persist.sys.locale de-DE
      adb shell setprop sys.boot_completed 0
      adb shell stop
      adb shell start
      for _ in $(seq 1 90); do
        [ "$(adb shell getprop sys.boot_completed 2>/dev/null | tr -d '\r')" = 1 ] && break
        sleep 3
      done
      sleep 15
      adb shell getprop persist.sys.locale | tee "$out/system-locale.txt"
      verdict system-de Mappe1 "$(cold_start system-de)" 0
    else
      cat "$out/root.txt"
      echo "RESULT system-de Mappe1 none SKIPPED (no adb root)"
    fi
    lab_emulator_down
    ;;
  ios)
    target=aarch64-apple-ios-sim
    rustup target add "$target"
    python3 scripts/demo_apps.py plan --e2e >demo-out/plan.txt
    features="$(python3 scripts/ci/plan_lib_features.py demo-out/plan.txt libs_ios mobile ios-sim)" || exit 3
    echo "FEATURES mobile: $features"
    bash scripts/demo_lib.sh ios "$target" "$features" "demo-out/libs/demolib-ios-sim-mobile" || { echo "LIB FAILED"; exit 3; }
    python3 scripts/demo_build.py ios --target "$target" --apps AzSheets --libs demo-out/libs --out demo-out/apps --results demo-out/results --variant "" \
      || echo "demo_build.py returned non-zero"
    ls -la demo-out/apps
    zip="$(ls demo-out/apps/AzSheets-ios-sim*.zip 2>/dev/null | grep -v -- '-e2e-' | head -n 1)"
    [ -n "$zip" ] || { echo "no AzSheets Simulator app"; exit 3; }
    work="$(mktemp -d)"
    unzip -q "$zip" -d "$work" || exit 3
    appdir="$(ls -d "$work"/*.app | head -n 1)"
    bid="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$appdir/Info.plist")"
    echo "app: $appdir bundle=$bid"
    # the newest iOS runtime and a modern iPhone, as scripts/ci/ios_qa.sh picks them
    pick="$(python3 - <<'PY'
import json, re, subprocess
def sh(*a): return json.loads(subprocess.check_output(a))
runtimes = [r for r in sh("xcrun", "simctl", "list", "runtimes", "-j")["runtimes"]
            if r.get("isAvailable", True) and r["identifier"].startswith("com.apple.CoreSimulator.SimRuntime.iOS")]
if not runtimes:
    raise SystemExit("no iOS simulator runtime is installed")
runtimes.sort(key=lambda r: [int(x) for x in r["version"].split(".")])
rt = runtimes[-1]
supported = {d["identifier"] for d in rt.get("supportedDeviceTypes", [])}
types = [d for d in sh("xcrun", "simctl", "list", "devicetypes", "-j")["devicetypes"]
         if d["name"].startswith("iPhone") and (not supported or d["identifier"] in supported)]
def rank(d):
    m = re.search(r"iPhone (\d+)", d["name"])
    plain = not re.search(r"(Pro|Plus|Max|mini|SE|e\b)", d["name"])
    return (int(m.group(1)) if m else 0, plain)
types.sort(key=rank)
print(rt["identifier"], types[-1]["identifier"])
PY
)" || { echo "$pick"; exit 2; }
    read -r runtime devtype <<<"$pick"
    echo "simulator: $runtime / $devtype"
    udid="$(xcrun simctl create azul-l10n "$devtype" "$runtime")" || exit 2
    trap 'xcrun simctl shutdown "$udid" >/dev/null 2>&1; xcrun simctl delete "$udid" >/dev/null 2>&1' EXIT
    xcrun simctl boot "$udid" || exit 2
    xcrun simctl bootstatus "$udid" -b >"$out/boot.log" 2>&1 || { tail -n 20 "$out/boot.log"; exit 2; }
    sleep 5
    xcrun simctl install "$udid" "$appdir" >"$out/install.log" 2>&1 || { cat "$out/install.log"; exit 3; }

    cold_start() {   # cold_start <row> <launch arguments...>: the title the app tells on the console
      local row="$1"; shift
      local o="$out/$row.out.txt" e="$out/$row.err.txt"
      : >"$o"; : >"$e"
      xcrun simctl terminate "$udid" "$bid" >/dev/null 2>&1
      sleep 2
      xcrun simctl launch --terminate-running-process --stdout="$o" --stderr="$e" "$udid" "$bid" "$@" >"$out/$row.launch.txt" 2>&1 \
        || { sleep 10; xcrun simctl launch --terminate-running-process --stdout="$o" --stderr="$e" "$udid" "$bid" "$@" >"$out/$row.launch.txt" 2>&1; }
      for _ in $(seq 1 45); do
        grep -aq 'AZSHEETS_DOC ' "$o" "$e" 2>/dev/null && break
        sleep 2
      done
      cat "$o" "$e" >"$out/$row.console.txt" 2>/dev/null
      title_of "$out/$row.console.txt"
    }

    # the Simulator's own language, as Settings > General > Language & Region keeps it: no argument on the launch (the app's own argument
    # parser refuses the `-AppleLanguages` that Xcode passes: "unknown option"). A new Simulator speaks English, then German.
    xcrun simctl spawn "$udid" defaults read "Apple Global Domain" AppleLanguages | tee "$out/system-languages-before.txt"
    verdict system-en Book1 "$(cold_start system-en)" 1
    xcrun simctl spawn "$udid" defaults write "Apple Global Domain" AppleLanguages -array de
    xcrun simctl spawn "$udid" defaults write "Apple Global Domain" AppleLocale -string de_DE
    xcrun simctl spawn "$udid" defaults read "Apple Global Domain" AppleLanguages | tee "$out/system-languages.txt"
    verdict system-de Mappe1 "$(cold_start system-de)" 1
    ;;
  *) echo "usage: l10n_phone_job.sh android|ios"; exit 2 ;;
esac
echo "RESULTS failed=$failed"
exit "$failed"
