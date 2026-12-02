#!/usr/bin/env bash
# sdk_install.sh: sourced by the Android job scripts of the QA sessions (text_size_job.sh, audit_job.sh, e2e_job.sh, android_tabs_job.sh, android_startup_job.sh, fontwait_build.sh,
# a11y_job.sh, android_build_smoke.sh):  az_sdk_install <sdkmanager> <package>...   (e.g. "$SDKM" "ndk;27.0.12077973" "build-tools;34.0.0" "platforms;android-34")
#
# Installs the SDK packages, up to three tries, and says what went wrong. 2 Dec 2026, run 46914040374: sdkmanager printed "Warning: An error occurred while preparing SDK package NDK
# (Side by side) 27.0.12077973: Archive is not a ZIP archive." (a damaged download); the line it replaces, `sdkmanager --install ... >/dev/null`, did not look at that, and the job went on
# for twelve minutes to a linker that was not there (`x86_64-linux-android24-clang not found`). Here a package that did not arrive is seen at once (the log of sdkmanager is searched
# for its error lines and the NDK's clang must exist) and tried again; after the third try the function fails and the caller stops.
az_sdk_install() {
  local sdkm="$1" try=1 log ok p
  shift
  log="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/az-sdk-install.log"
  while [ "$try" -le 3 ]; do
    : >"$log"
    "$sdkm" --install "$@" >"$log" 2>&1
    ok=1
    if grep -qE "An error occurred while preparing SDK package|Archive is not a ZIP|Failed to install" "$log"; then ok=0; fi
    for p in "$@"; do
      case "$p" in
        ndk\;*) ls "${ANDROID_HOME:-/usr/local/lib/android/sdk}/ndk/${p#ndk;}"/toolchains/llvm/prebuilt/*/bin/clang >/dev/null 2>&1 || ok=0 ;;
      esac
    done
    if [ "$ok" = 1 ]; then echo "sdk_install: $* installed (try $try)"; return 0; fi
    echo "sdk_install: try $try of 3 did not bring every package; sdkmanager said:"
    tail -n 15 "$log"
    try=$((try + 1))
    sleep "${AZ_SDK_RETRY_SLEEP:-20}"
  done
  echo "sdk_install: packages missing after 3 tries: $*"
  return 1
}
