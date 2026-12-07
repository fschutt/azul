#!/usr/bin/env bash
# android_manifest_probe.sh <out dir>: what aapt2 does with the one `android:configChanges` value the android-34 jar has no name for.
#
# A change of the contrast level (Settings > Display > Color contrast), a wallpaper colour for the dynamic colours and any runtime resource overlay
# is a change of the app's asset paths (ActivityInfo.CONFIG_ASSETS_PATHS, 0x80000000). An activity that does not list it in `android:configChanges`
# is made again by the system, and a native app cannot be made again in its process (AzulActivity.onDestroy ends it): the app is gone and starts again
# in a new process, a cold start (ledger A11Y-6). The token `assetsPaths` exists from API 36, so the android-34 jar the build links against does not
# know it. This probe says, per way of writing the value, whether `aapt2 link` takes it and what the binary manifest holds after.
#
#   AZ_PROBE_ONLY=names36 bash scripts/ci/android_manifest_probe.sh demo-out/probe      (one form only: names36 names34 hex34 mixed34)
#
# Output: <out dir>/probe.md (one line per form: the aapt2 exit, its message, the number it wrote) and the log of every link.
set -uo pipefail
out="${1:?usage: android_manifest_probe.sh <out dir>}"
mkdir -p "$out"
: "${ANDROID_HOME:=${ANDROID_SDK_ROOT:-/usr/local/lib/android/sdk}}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
. "$here/sdk_install.sh"
sdkm="$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager"
[ -x "$sdkm" ] || sdkm="$(ls "$ANDROID_HOME"/cmdline-tools/*/bin/sdkmanager | tail -n 1)"
AZ_SDK_LOG="$out/sdkmanager.log" az_sdk_install "$sdkm" "build-tools;34.0.0" "platforms;android-34" || { echo "SDK INSTALL FAILED (34)"; exit 3; }
have36=1
AZ_SDK_LOG="$out/sdkmanager36.log" az_sdk_install "$sdkm" "platforms;android-36" || { echo "platforms;android-36 is not installable here"; have36=0; }
bt="$ANDROID_HOME/build-tools/34.0.0"
jar34="$ANDROID_HOME/platforms/android-34/android.jar"
jar36="$ANDROID_HOME/platforms/android-36/android.jar"

base="orientation|screenSize|smallestScreenSize|screenLayout|keyboardHidden|keyboard|navigation|touchscreen|density|uiMode|locale|layoutDirection|fontScale|colorMode|fontWeightAdjustment|grammaticalGender|mcc|mnc"
printf '| form | jar | aapt2 exit | configChanges in the binary manifest | aapt2 said |\n|---|---|---|---|---|\n' >"$out/probe.md"

probe() {   # probe <name> <jar> <configChanges value>
  local name="$1" jar="$2" value="$3" dir="$out/$1" rc msg dumped
  [ -z "${AZ_PROBE_ONLY:-}" ] || [ "$AZ_PROBE_ONLY" = "$name" ] || return 0
  mkdir -p "$dir"
  if [ ! -f "$jar" ]; then
    printf '| %s | %s | - | - | no such jar |\n' "$name" "$(basename "$(dirname "$jar")")" >>"$out/probe.md"
    return 0
  fi
  cat >"$dir/AndroidManifest.xml" <<EOF
<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.azul.probe">
    <uses-sdk android:minSdkVersion="24" android:targetSdkVersion="34" />
    <application android:hasCode="false">
        <activity android:name="com.azul.app.AzulActivity" android:configChanges="$value" android:exported="true" />
    </application>
</manifest>
EOF
  "$bt/aapt2" link --manifest "$dir/AndroidManifest.xml" -I "$jar" -o "$dir/probe.apk" >"$dir/link.log" 2>&1
  rc=$?
  msg="$(tr '\n' ' ' <"$dir/link.log" | cut -c1-240)"
  dumped="-"
  if [ "$rc" = 0 ]; then
    "$bt/aapt2" dump xmltree --file AndroidManifest.xml "$dir/probe.apk" >"$dir/dump.txt" 2>&1
    dumped="$(grep -o 'configChanges.*' "$dir/dump.txt" | head -n 1 | cut -c1-120)"
  fi
  printf '| %s | %s | %s | `%s` | %s |\n' "$name" "$(basename "$(dirname "$jar")")" "$rc" "$dumped" "$msg" >>"$out/probe.md"
}

# the number of the names every build already writes, as aapt2 stores it: the value of a number-only form is that one with the asset paths ORed in
probe base34 "$jar34" "$base"
base_value="$(sed -n 's/.*configChanges([^)]*)=\(0x[0-9a-f]*\).*/\1/p' "$out/base34/dump.txt" 2>/dev/null | head -n 1)"
: >"$out/hex_value.txt"
if [ -n "$base_value" ]; then
  python3 -c 'import sys; print("0x%08x" % (int(sys.argv[1], 16) | 0x80000000))' "$base_value" >"$out/hex_value.txt"
  echo "the names of the build are $base_value, with the asset paths $(cat "$out/hex_value.txt")" | tee -a "$out/probe.md"
fi
probe names34 "$jar34" "$base|assetsPaths"
probe hex34 "$jar34" "$(cat "$out/hex_value.txt" 2>/dev/null || echo 0x80000fb0)"
probe mixed34 "$jar34" "$base|0x80000000"
if [ "$have36" = 1 ]; then
  probe names36 "$jar36" "$base|assetsPaths"
  probe names36-only-new "$jar36" "assetsPaths"
fi
cat "$out/probe.md"
exit 0
