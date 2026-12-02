#!/usr/bin/env bash
# android_files_job.sh: the emulator proof of the files / sharing / open-with work in one job on one Linux runner:
# AzSelfTest (the QA build, with the `files.*` rows) built from THIS tree, ShareLab (scripts/ci/sharelab: the test target and sender),
# the QA's x86_64 emulator, and scripts/ci/android_files_proof.py driving the steps with pictures.
#
#   bash scripts/ci/android_files_job.sh [--only share_one,share_many,...]
#
# Lands in demo-out/files/: files-proof.md / files-proof.json (every expectation, ok or FAIL, with what was seen), pictures/*.png (the
# chooser, the receiver), start logs, sharelab.apk, and demo-out/apps/AzSelfTest-e2e-android-x86_64.apk. The exit code is the proof's.
#
# On a runner (ONE of the two jobs a work package may have at once):
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/android_files_job.sh' --codegen --artifacts 'demo-out/files/**
#   demo-out/files/pictures/*
#   demo-out/results/*.json'
set -uxo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
cd "$here/../.."

# 1. the app, built from this tree (android_build_app.sh: the QA library the manifest names for AzSelfTest, then the APK)
bash scripts/ci/android_build_app.sh AzSelfTest || { echo "BUILD OF AzSelfTest FAILED"; exit 1; }
apk="demo-out/apps/AzSelfTest-e2e-android-x86_64.apk"
[ -f "$apk" ] || { echo "no $apk"; ls -la demo-out/apps; exit 1; }

# 1b. every framework call the Android Rust code makes exists in the SDK with that descriptor (a typo compiles and fails on a phone): this runner
# has the SDK and a JDK, the Linux box does not (the gate's jni_check step needs both); the result is the job's exit code, the proof runs anyway
mkdir -p demo-out/files
sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/usr/local/lib/android/sdk}}"
jar="$(ls "$sdk"/platforms/android-34/android.jar "$sdk"/platforms/android-*/android.jar 2>/dev/null | head -n 1)"
jni_code=0
if [ -n "$jar" ]; then
  { python3 -I scripts/ci/test_jni_signature_check.py \
    && python3 scripts/ci/jni_signature_check.py "$jar" dll/src/desktop/extra/share/android.rs dll/src/desktop/extra/open_files/android.rs \
      dll/src/desktop/extra/documents/android.rs dll/src/desktop/extra/file_picker/android.rs; } >demo-out/files/jni-check.txt 2>&1 || jni_code=1
else
  echo "no android.jar under $sdk: the JNI signature check was not run" >demo-out/files/jni-check.txt
fi
echo "jni signature check exit: $jni_code ($jar)"; tail -n 5 demo-out/files/jni-check.txt

# 2. the emulator and the proof (android_probe.sh boots the emulator, then runs the script named by AZ_PROBE_PY instead of its own)
export JAVA_HOME="${JAVA_HOME_17_X64:-${JAVA_HOME:-}}"
export AZ_PROBE_PY="$here/android_files_proof.py"
bash scripts/ci/android_probe.sh demo-out/files "$apk" "$@"
code=$?
echo "files proof exit: $code"
cat demo-out/files/files-proof.md 2>/dev/null | head -150 || true
[ "$code" -eq 0 ] && code="$jni_code"
exit "$code"
