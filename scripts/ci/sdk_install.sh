#!/usr/bin/env bash
# sdk_install.sh: the CI's downloads that must not fail quietly. Sourced by the job scripts, or run as a step (see the end).
#
#   az_sdk_install <sdkmanager> <package>...   Android SDK packages ("ndk;27.0.12077973" "build-tools;34.0.0" "platforms;android-34" "emulator" "platform-tools"
#                                              "system-images;android-34;default;x86_64"): up to three tries; a try FAILS when sdkmanager exits non-zero, when it printed one of its
#                                              error lines, or when the package's folder is not there afterwards (the NDK: its clang). The log of every try is kept in $AZ_SDK_LOG
#                                              (default $RUNNER_TEMP/az-sdk-install.log), the lines of a failed try are printed. After the third failed try: return 1, and the caller stops.
#   az_retry <tries> <seconds> <command>...    any download-like command, up to <tries> times, <seconds> apart, its output visible; the status of the last try.
#   az_rustup_target_add <target>...           `rustup target add`, three tries, and the target must be in `rustup target list --installed` afterwards.
#
# WHY (2 Dec 2026, run 46914040374): sdkmanager printed "Warning: An error occurred while preparing SDK package NDK (Side by side) 27.0.12077973: Archive is not a ZIP archive."
# (a damaged download) and went on; the line `sdkmanager --install ... >/dev/null` did not look at it, and the job ran twelve minutes to a linker that was not there
# (`x86_64-linux-android24-clang not found`). In the real release run that would stop every Android job without an explanation.
#
# As a workflow step:   bash scripts/ci/sdk_install.sh "build-tools;34.0.0" "platforms;android-34"      (no package given: ndk;27.0.12077973 build-tools;34.0.0 platforms;android-34;
# the licences are accepted first; sdkmanager is taken from PATH or from $ANDROID_HOME/cmdline-tools/latest/bin; exit 3 when a package is missing after three tries).
# AZ_RETRY_SLEEP (default 20) is the pause between tries; the tests set it to 0.

az_retry() {
  local tries="$1" pause="$2" try=1 rc=0
  shift 2
  while [ "$try" -le "$tries" ]; do
    "$@"
    rc=$?
    [ "$rc" = 0 ] && return 0
    echo "az_retry: try $try of $tries failed (exit $rc): $*"
    try=$((try + 1))
    [ "$try" -le "$tries" ] && sleep "${AZ_RETRY_SLEEP:-$pause}"
  done
  echo "az_retry: failed $tries times: $*"
  return "$rc"
}

# the folder sdkmanager puts a package in: "build-tools;34.0.0" -> $ANDROID_HOME/build-tools/34.0.0 (the ids are paths with ; for /)
az_sdk_package_dir() {
  local id="$1"
  printf '%s/%s' "${AZ_SDK_ROOT:-${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/usr/local/lib/android/sdk}}}" "$(printf '%s' "$id" | tr ';' '/')"
}

az_sdk_install() {
  local sdkm="$1" try=1 log try_log ok rc p dir
  shift
  log="${AZ_SDK_LOG:-${RUNNER_TEMP:-${TMPDIR:-/tmp}}/az-sdk-install.log}"
  try_log="${log}.try"
  while [ "$try" -le 3 ]; do
    "$sdkm" --install "$@" >"$try_log" 2>&1
    rc=$?
    { echo "== az_sdk_install try $try: $* (exit $rc)"; cat "$try_log"; } >>"$log"
    ok=1
    [ "$rc" = 0 ] || ok=0
    if grep -qE "An error occurred while preparing SDK package|Archive is not a ZIP|Failed to install|Failed to download|Failed to find package" "$try_log"; then ok=0; fi
    for p in "$@"; do
      dir="$(az_sdk_package_dir "$p")"
      case "$p" in
        ndk\;*) ls "$dir"/toolchains/llvm/prebuilt/*/bin/clang >/dev/null 2>&1 || ok=0 ;;
        *) [ -d "$dir" ] || ok=0 ;;
      esac
    done
    if [ "$ok" = 1 ]; then echo "sdk_install: $* installed (try $try)"; return 0; fi
    echo "sdk_install: try $try of 3 did not bring every package (sdkmanager exit $rc); it said:"
    tail -n 15 "$try_log"
    try=$((try + 1))
    [ "$try" -le 3 ] && sleep "${AZ_RETRY_SLEEP:-${AZ_SDK_RETRY_SLEEP:-20}}"
  done
  echo "sdk_install: packages missing after 3 tries: $*"
  return 1
}

az_rustup_target_add() {
  local t
  az_retry 3 20 rustup target add "$@" || return 1
  for t in "$@"; do
    rustup target list --installed 2>/dev/null | grep -qx "$t" || { echo "az_rustup_target_add: $t is not among the installed targets after rustup said ok"; return 1; }
  done
  return 0
}

# run as a workflow step (not sourced)
if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  ANDROID_HOME="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/usr/local/lib/android/sdk}}"
  export ANDROID_HOME
  sdkm="$(command -v sdkmanager || true)"
  [ -n "$sdkm" ] || sdkm="$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager"
  if [ ! -x "$sdkm" ]; then
    echo "sdk_install: no sdkmanager on PATH or in $ANDROID_HOME/cmdline-tools/latest/bin"
    exit 2
  fi
  # the SDK the sdkmanager belongs to (an action may have put it elsewhere than the runner image's ANDROID_HOME)
  case "$sdkm" in */cmdline-tools/*/bin/sdkmanager) AZ_SDK_ROOT="$(cd "$(dirname "$sdkm")/../../.." && pwd)"; export AZ_SDK_ROOT ;; esac
  [ "$#" -gt 0 ] || set -- "ndk;27.0.12077973" "build-tools;34.0.0" "platforms;android-34" "platforms;android-36"
  yes | "$sdkm" --licenses >/dev/null 2>&1 || true
  az_sdk_install "$sdkm" "$@" || exit 3
fi
