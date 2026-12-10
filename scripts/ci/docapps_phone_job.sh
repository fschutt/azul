#!/usr/bin/env bash
# docapps_phone_job.sh <android|ios> <audit|e2e>: ONE runner job of the phone pictures and checks of the three document apps (AzWriter, AzSheets, AzShow), the Home band of
# each on a real Android emulator (the Pixel 8 profile) or the iPhone Simulator.
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/docapps_phone_job.sh android audit' --codegen \
#       --artifacts $'demo-out/qa-*/**\n!demo-out/qa-*/**/*.mp4\ndemo-out/results/*'
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/docapps_phone_job.sh android e2e' --codegen --artifacts '...'
#   scripts/remote.sh run <full sha> macos-15 'bash scripts/ci/docapps_phone_job.sh ios e2e' --codegen --artifacts '...'
#
#   audit (Android only): the phone-fit audit of the three apps on one emulator boot (scripts/ci/audit_job.sh): portrait and landscape, the layout audit with its tap
#         targets under 48 dp, the device's own pictures. Result: demo-out/qa-audit-docapps/.
#   e2e:  per app the scenario file examples/<app>/e2e/<name>_device.json (only_on android and ios: the device is the phone, no preset and no resize) through the debug server
#         (scripts/ci/e2e_job.sh): the Home band is 106 px, the bar is in it, a phone has no status bar, the bar stays above the soft keyboard. The verdict of every test and the
#         pictures of its take_screenshot steps are in demo-out/qa-e2e-<app>/.
# The library is built once per job: the later calls find it built.
set -uo pipefail
platform="${1:?android or ios}"
phase="${2:?audit or e2e}"
export AZ_E2E_LIB=mobile-e2e
# the Pixel 8's camera cutout on the emulator (what the owner's phone has)
export AZ_ANDROID_DEVICE="${AZ_ANDROID_DEVICE:-pixel_8}"
export AZ_ANDROID_OVERLAYS="${AZ_ANDROID_OVERLAYS:-com.android.internal.emulation.pixel_8 com.android.systemui.emulation.pixel_8}"
case "$phase" in
  audit)
    [ "$platform" = android ] || { echo "the audit is Android only"; exit 2; }
    bash scripts/ci/audit_job.sh android AzWriter AzSheets AzShow
    mv demo-out/qa-audit demo-out/qa-audit-docapps ;;
  e2e)
    for pair in "AzWriter writer" "AzSheets sheets" "AzShow show"; do
      app="${pair% *}"; stem="${pair#* }"
      case "$stem" in writer) dir=examples/azul-writer ;; *) dir="apps/$stem" ;; esac
      bash scripts/ci/e2e_job.sh "$platform" "$app" "$dir/e2e/${stem}_device.json"
      mv demo-out/qa-e2e "demo-out/qa-e2e-$stem"
    done ;;
  *) echo "usage: docapps_phone_job.sh <android|ios> <audit|e2e>"; exit 2 ;;
esac
exit 0
