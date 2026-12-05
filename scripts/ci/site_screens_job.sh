#!/usr/bin/env bash
# site_screens_job.sh: the screenshots of the Az apps for the website, from the current code.
#
#   bash scripts/ci/site_screens_job.sh
#
# What it does, in order:
#   1. the libazul with the E2E scripting: AZ_SITE_LIB_DIR names a folder that holds libazul.so (the CI job takes it from the
#      artifact of build_dll_e2e); without it the library is built here, the same way as build_dll_e2e builds it
#   2. the apps of scripts/site_screens.toml, linked against that library (the bindings of target/codegen must be in place)
#   3. one scenario per scene (scripts/site_screens.py scenarios), each run in its app on the headless backend
#   4. the pictures packed as lossy WebP with one screens.json per app, and the gate (sizes, structure, bytes)
#
# The result is the folder SITE_SCREENS_OUT (default site-screens/): <slug>/<platform>-<n>.webp and <slug>/screens.json.
# The exit code is not 0 when a scene fails, and the log names it. The seconds of each phase end up in the log
# as `PHASE <name> SECONDS: <n>`.
#
# On a runner, from any ref that has this file:
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/site_screens_job.sh' --codegen --artifacts 'site-screens/**
#   site-screens-work/shots/**
#   site-screens-work/contact/**'
set -euo pipefail
OUT="${SITE_SCREENS_OUT:-site-screens}"
WORK="${SITE_SCREENS_WORK:-site-screens-work}"
LINK="$PWD/$WORK/link"

phase_start=$SECONDS
phase() {
  echo "PHASE $1 SECONDS: $((SECONDS - phase_start))"
  phase_start=$SECONDS
}

if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
  sudo apt-get update -qq || true
  sudo apt-get install -y clang libgl1-mesa-dev libx11-dev libv4l-dev fonts-dejavu-core fonts-liberation fonts-noto-core
  # Pillow's libwebp decides the bytes of a picture, so the version is pinned: the budgets are measured with it.
  python3 -m pip install --quiet --user tomli==2.2.1 pillow==11.3.0
fi
phase setup

python3 scripts/site_screens.py check-data

rm -rf "$WORK" "$OUT"
mkdir -p "$LINK" "$WORK/shots"

if [ -n "${AZ_SITE_LIB_DIR:-}" ]; then
  cp "$AZ_SITE_LIB_DIR/libazul.so" "$LINK/"
else
  # The profile and the features of build_dll_e2e in rust.yml (its library is the one the e2e board runs).
  cargo build --profile e2e-dll -p azul-dll --features build-dll --target-dir target/e2e-dll
  cp target/e2e-dll/e2e-dll/libazul.so "$LINK/"
fi
phase library

packages=()
while read -r package; do packages+=(-p "$package"); done < <(python3 scripts/site_screens.py list | cut -f1 | sort -u)
# azul-dll's build script refuses a libazul in the cargo profile directory: the copy in $LINK is the one it links.
export AZ_LINK_PATH="$LINK"
export LD_LIBRARY_PATH="$LINK${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
cargo build "${packages[@]}"
phase apps

python3 scripts/site_screens.py scenarios "$WORK/scenarios"
status=0
python3 scripts/site_screens.py run target/debug "$WORK/scenarios" "$WORK/shots" || status=1
phase scenes
if [ "$status" -ne 0 ]; then
  echo "site screens: a scene failed, see the lines above"
  exit 1
fi

python3 scripts/site_screens.py pack "$WORK/shots" "$OUT"
# One picture per app, the phone screens then the desktop screens in a row, for a look at the set (not part of the site).
python3 scripts/site_screens.py contact "$OUT" "$WORK/contact"
phase pack
du -ab "$OUT" | sort -k2
