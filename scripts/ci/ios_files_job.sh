#!/usr/bin/env bash
# ios_files_job.sh: the iOS Simulator proof of the share / open-with work in one macOS job: the QA library and the
# AzSelfTest app built for the Simulator from THIS tree (what scripts/ci/ios_sim_selftest_job.sh builds), then
# scripts/ci/ios_files_proof.py drives the rows and the links with pictures.
#
#   bash scripts/ci/ios_files_job.sh              (AZ_FILES_IDB=1 bash ... installs idb 1.8.0, the prebuilt companion and the client, for the tap on the links' alert)
#
# On a runner (ONE of the two jobs a work package may have at once):
#   scripts/remote.sh run <ref> macos-15 'bash scripts/ci/ios_files_job.sh' --codegen --artifacts 'demo-out/ios-files/**
#   demo-out/results/*
#   demo-out/ios-files/pictures/*'
# ~15 to 25 minutes cold (the library), the proof ~5 minutes. The exit code is the proof's (or 1: the build).
set -uo pipefail
app=AzSelfTest
target=aarch64-apple-ios-sim
col=ios-sim

if ! python3 scripts/demo_apps.py qa-only "$app"; then
  echo "$app is not a qa_only app of the manifest" >&2
  exit 2
fi
mkdir -p demo-out/libs demo-out/apps demo-out/results
rustup target add "$target"
lib="$(python3 scripts/demo_apps.py e2e-lib "$app")"
features="$(python3 scripts/demo_apps.py features "$col" "$lib")"
echo "== build $app on $lib: $features"
bash scripts/demo_lib.sh ios "$target" "$features" "demo-out/libs/demolib-$col-$lib" || { echo "BUILD_EXIT=lib"; exit 1; }
python3 scripts/demo_build.py ios --target "$target" --apps "$app" --libs demo-out/libs --out demo-out/apps \
  --results demo-out/results --variant "$lib" || { echo "BUILD_EXIT=app"; exit 1; }
zip="demo-out/apps/$app-e2e-$col.app.zip"
ls -la "$zip" || { echo "BUILD_EXIT=nozip"; exit 1; }
mkdir -p demo-out/files-app
unzip -q -o "$zip" -d demo-out/files-app
bundle="$(find demo-out/files-app -maxdepth 2 -name '*.app' -type d | head -n 1)"
[ -n "$bundle" ] || { echo "the zip holds no .app"; exit 1; }
echo "== the app: $bundle"
# AZ_FILES_IDB=1: idb (the tool that gives a Simulator a real tap) for the one tap of the proof, the system's "Open in <app>?" alert of a link.
# Off by default: the proof then says that it did not send the links (an alert nobody answers would keep the app inactive in every step after it).
# The companion is the prebuilt one of idb's own release (idb-companion.macos-arm64.tar.gz, run 47907288131 showed why not Homebrew: no bottle for this macOS, and a
# build from source wants /Applications/Xcode.app 26.0, which the runner does not have under that name) and the client is the wheel of the same release.
# The client starts the companion of a Simulator itself when idb_companion is on the PATH.
if [ "${AZ_FILES_IDB:-0}" = "1" ]; then
  idbver=1.8.0   # with the SHA-256 of its two files below
  idbdir="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/idb-$idbver"
  mkdir -p "$idbdir/companion" demo-out
  idburl="https://github.com/facebook/idb/releases/download/v$idbver"
  . "$(dirname "${BASH_SOURCE[0]}")/../../libs/azci-tools/fetch.sh"
  wheel="$idbdir/fb_idb-$idbver-py3-none-any.whl"
  if { fetch "$idburl/idb-companion.macos-arm64.tar.gz" 0c6712efea15926e163160bce2295c02a01dd26b2e488089536e2f18028c4c3a "$idbdir/companion.tgz" \
       && fetch "$idburl/${wheel##*/}" fed69e59527b6ad3e860363bf28d93b93dc67db1f98b35415899118bc3299afe "$wheel"; } >demo-out/idb-install.log 2>&1 \
     && tar -xzf "$idbdir/companion.tgz" -C "$idbdir/companion" >>demo-out/idb-install.log 2>&1; then
    export PATH="$idbdir/companion:$PATH"
    idbenv="$idbdir/venv"
    if python3 -m venv "$idbenv" >>demo-out/idb-install.log 2>&1 \
       && "$idbenv/bin/pip" install "$wheel" >>demo-out/idb-install.log 2>&1; then
      export PATH="$idbenv/bin:$PATH"
    fi
  fi
  { command -v idb_companion && idb_companion --help 2>&1 | head -n 3; command -v idb && idb --help 2>&1 | head -n 3; } >demo-out/idb-version.txt 2>&1 || true
  command -v idb >/dev/null 2>&1 && command -v idb_companion >/dev/null 2>&1 && echo "idb $idbver is installed" || { echo "idb did not install (demo-out/idb-install.log)"; tail -n 8 demo-out/idb-install.log; }
fi
python3 scripts/ci/ios_files_proof.py --app "$bundle" --device "iPhone 16 Pro" --out demo-out/ios-files
code=$?
echo "ios files proof exit: $code"
cat demo-out/ios-files/files-proof.md 2>/dev/null | head -80 || true
exit "$code"
