#!/usr/bin/env bash
# wp_b_android_job.sh <App> "<scenario file> [<scenario file> ...]": ONE runner job for an app of WP-B on the Android emulator: the QA variant is built ONCE
# (scripts/ci/e2e_job.sh android), its e2e SESSION runs the scenario files through the debug server (their pictures: demo-out/qa-e2e/**/logs/scenario-<stem>-shot-NNN.png), then the
# AUDIT session (scripts/ci/android_qa.sh ... audit) runs on the same APK: the phone-fit audit with real touches, the dark mode, the keyboard and the app's own script
# (AzNotes: notes) - demo-out/qa-audit/swiftshader_indirect/audit/<apk name>/, then the matrix session once per SYSTEM TEXT SIZE (1.0, 1.3, 2.0: the scenario files whose path
# holds `text_size`) - demo-out/qa-textsize/.
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/wp_b_android_job.sh AzNotes "examples/azul-notes/e2e/notes_device_first_look.json examples/azul-notes/e2e/notes_device_text_size.json"' --codegen \
#     --artifacts $'demo-out/qa-e2e/**\ndemo-out/qa-audit/**\ndemo-out/qa-textsize/**\ndemo-out/results/*\n!demo-out/**/*.mp4'
set -uxo pipefail
app="${1:?an app name of the manifest, e.g. AzNotes}"; files="${2:?the scenario file(s), space separated}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bash "$here/e2e_job.sh" android "$app" "$files"
echo "SESSION e2e $app: exit $?"
apk="$(ls demo-out/apps/"$app"-e2e-android-x86_64.apk 2>/dev/null | head -n 1)"
[ -n "$apk" ] || { echo "no e2e APK of $app"; exit 3; }
timeout 3300 bash "$here/android_qa.sh" demo-out/qa-audit "$apk" swiftshader_indirect "$app audit" audit
echo "SESSION audit $app: exit $?"
AZ_QA_TEXT_SIZES="${AZ_QA_TEXT_SIZES:-1.0 1.3 2.0}" AZ_QA_MATRIX_ONLY=text_size timeout 3000 bash "$here/android_qa.sh" demo-out/qa-textsize "$apk" swiftshader_indirect "$app text size" matrix
echo "SESSION text size $app: exit $?"
exit 0
