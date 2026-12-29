#!/usr/bin/env bash
# azmail_emulator_job.sh <apk file | https url>: AzMail's APK on an Android emulator with the Pixel 8's camera cutout, portrait and turned to landscape.
#
# The APK is a file of the checkout or an URL (the release's `AzMail-android-x86_64.apk`, what a person downloads). It is not built here: this job
# is for looking at an app that exists. The sample mailbox is made from the sample mail of the tree (scripts/ci/azmail_sample_data.py: the files the
# desktop's `--sample` writes, which a phone cannot be given). The session is scripts/ci/android_qa.sh's `tabs`, with its scenario files left out:
# per orientation it starts the app, takes the device's pictures (light, dark, the system text size 1.3 and 2.0) and then runs
# scripts/ci/android_azmail.py (the sample mailbox, a message, the compose command).
#
#   scripts/remote.sh run <full sha | ref> ubuntu-22.04 'bash scripts/ci/azmail_emulator_job.sh https://github.com/fschutt/azul/releases/download/0.2.0/AzMail-android-x86_64.apk' \
#       --artifacts 'demo-out/qa-azmail/**'
set -uxo pipefail
source="${1:?an APK file or an https URL}"
if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
  sudo rm -rf /usr/share/dotnet /opt/ghc /usr/local/.ghcup /opt/hostedtoolcache/CodeQL 2>/dev/null || true
fi
export ANDROID_HOME="${ANDROID_HOME:-/usr/local/lib/android/sdk}"
SDKM="$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager"
yes | "$SDKM" --licenses >/dev/null 2>&1 || true
. "$(dirname "${BASH_SOURCE[0]}")/sdk_install.sh"
az_sdk_install "$SDKM" "build-tools;34.0.0" "platforms;android-34" || { echo "SDK INSTALL FAILED"; exit 3; }
mkdir -p demo-out/qa-azmail
case "$source" in
  https://*)
    curl -fL --retry 3 --connect-timeout 30 --speed-limit 1000 --speed-time 60 -o demo-out/AzMail.apk "$source" || { echo "the APK could not be downloaded: $source"; exit 3; }
    apk="demo-out/AzMail.apk" ;;
  *) apk="$source" ;;
esac
[ -e "$apk" ] || { echo "no APK at $apk"; exit 3; }
ls -la "$apk"
python3 scripts/ci/azmail_sample_data.py demo-out/azmail-sample --repo . && export AZ_QA_AZMAIL_DATA="demo-out/azmail-sample/azmail-data"
export AZ_QA_AZMAIL_APK="$apk"
# no scenario file of the tab strip: the name matches none, the session goes on to the device's pictures and to AzMail
export AZ_QA_TABS_FILES=none
AZ_ANDROID_DEVICE=pixel_8 AZ_ANDROID_OVERLAYS="com.android.internal.emulation.pixel_8 com.android.systemui.emulation.pixel_8" \
  timeout 3600 bash scripts/ci/android_qa.sh demo-out/qa-azmail "$apk" swiftshader_indirect "AzMail on a phone" tabs
echo "SESSION tabs: exit $?"
exit 0
