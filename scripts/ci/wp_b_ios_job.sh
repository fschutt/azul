#!/usr/bin/env bash
# wp_b_ios_job.sh <App> "<scenario file> [<scenario file> ...]": ONE macOS runner job for an app of WP-B on the iOS Simulator: the QA variant is built ONCE (scripts/ci/e2e_job.sh ios), its
# e2e SESSION runs the scenario files through the debug server (the engine's frames are the pictures), then the matrix session runs the files whose path holds `text_size` once per SYSTEM TEXT
# SIZE on the same Simulator (`simctl ui content_size`; iOS body text 17 pt at `large`, 23 pt at `extra-extra-extra-large` = x1.35 and 33 pt at `accessibility-large` = x1.9: the
# 1.0 / 1.3 / 2.0 of the brief) - demo-out/qa-textsize/.
#   scripts/remote.sh run <full sha> macos-15 'bash scripts/ci/wp_b_ios_job.sh AzNotes "examples/azul-notes/e2e/notes_device_first_look.json examples/azul-notes/e2e/notes_device_text_size.json"' --codegen \
#     --artifacts $'demo-out/qa-e2e/**\ndemo-out/qa-textsize/**\ndemo-out/results/*\n!demo-out/**/*.mp4'
set -uxo pipefail
app="${1:?an app name of the manifest, e.g. AzNotes}"; files="${2:?the scenario file(s), space separated}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
bash "$here/e2e_job.sh" ios "$app" "$files"
echo "SESSION e2e $app: exit $?"
zip="$(ls demo-out/apps/"$app"-e2e-ios-sim*.zip 2>/dev/null | head -n 1)"
[ -n "$zip" ] || { echo "no e2e Simulator app of $app"; exit 3; }
sizes="${AZ_QA_TEXT_SIZES:-large extra-extra-extra-large accessibility-large}"
AZ_QA_TEXT_SIZES="$sizes" AZ_QA_MATRIX_ONLY=text_size AZ_QA_MATRIX_APPS="$zip" bash "$here/ios_qa.sh" demo-out/qa-textsize "$zip" "$app text size" matrix
echo "SESSION text size $app: exit $?"
exit 0
