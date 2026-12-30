#!/usr/bin/env bash
# site_screens_job.sh: the screenshots of the Az apps for the website, from the current code.
#
#   bash scripts/ci/site_screens_job.sh
#
# What it does, in order:
#   1. It takes the libazul with the E2E scripting. AZ_SITE_LIB_DIR names a folder that holds libazul.so.
#      Without it the job builds the library the way build_dll_e2e builds it.
#   2. It builds the apps of scripts/site_screens.toml against that library. The bindings of target/codegen must be in place.
#   3. It writes one scenario per scene (scripts/site_screens.py scenarios) and runs each in its app on the headless backend.
#   4. It packs the pictures as lossy WebP with one screens.json per app, and runs the gate on size, structure and bytes.
#
# To look at apps that have no scenes yet, set SITE_SCREENS_EXPLORE=AzMail,AzNotes. The job builds those apps, takes
# the first picture of each platform and prints the HTML and the accessibility tree of the window into the logs of the
# scenes (site-screens-work/shots/<app>/<platform>.log). It packs nothing.
#
# The hero pictures (scripts/site_screens.toml, [[hero]]) are made after the pictures of the apps, into $SITE_SCREENS_OUT/heroes. A try of
# them alone is SITE_SCREENS_ONLY=heroes: it runs the scenes the heroes are composed from and nothing else.
#
# For a try with a few scenes, set SITE_SCREENS_ONLY (for example docs,sheets/desktop,present/mobile-2) and
# SITE_SCREENS_JOBS (scenes at the same time). The result of such a run is not for the site.
# SITE_SCREENS_DUMP=end (or steps) prints the HTML and the accessibility tree of the window into each log, before the
# picture (with steps also after every step): for the try of a new scene, the log shows what its next step can click.
#
# The result is the folder SITE_SCREENS_OUT (default site-screens/): <slug>/<platform>-<n>.webp and <slug>/screens.json.
# A failed scene fails the job, and the log names the scene.
# The log has one line `PHASE <name> SECONDS: <n>` for each phase.
#
# On a runner, from any ref that has this file:
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/site_screens_job.sh' --codegen --artifacts 'site-screens/**
#   site-screens-work/shots/**
#   site-screens-work/contact/**'
set -euo pipefail
OUT="${SITE_SCREENS_OUT:-site-screens}"
WORK="${SITE_SCREENS_WORK:-site-screens-work}"
# an absolute WORK is used as it is; a relative one lies in the checkout
case "$WORK" in
  /*) LINK="$WORK/link" ;;
  *) LINK="$PWD/$WORK/link" ;;
esac

phase_start=$SECONDS
phase() {
  echo "PHASE $1 SECONDS: $((SECONDS - phase_start))"
  phase_start=$SECONDS
}

if [ "${GITHUB_ACTIONS:-}" = "true" ]; then
  # The components of rust-toolchain.toml come before the first cargo call, with a retry: rustup sometimes rolls them back on a conflict.
  bash scripts/ci/rustup_components.sh
  sudo apt-get update -qq || true
  sudo apt-get install -y clang libgl1-mesa-dev libx11-dev libv4l-dev fonts-dejavu-core fonts-liberation fonts-noto-core
  # The libwebp inside Pillow decides the bytes of a picture. The version is pinned because the budgets are measured with it.
  python3 -m pip install --quiet --user tomli==2.2.1 pillow==11.3.0
  # A picture may show the data folder of its scene (the Export page of AzWriter names its folder). The scenes keep their data
  # in a plain home folder, /home/alex/.local/share/Azlin, and not in the runner's temporary place.
  sudo mkdir -p /home/alex/.local/share
  sudo chown -R "$(id -u):$(id -g)" /home/alex
  export SITE_SCREENS_DATA_PARENT=/home/alex/.local/share
fi
phase setup

python3 scripts/site_screens.py check-data
if [ -n "${SITE_SCREENS_ONLY:-}" ]; then
  echo "site screens: a partial run (SITE_SCREENS_ONLY=$SITE_SCREENS_ONLY): its result is not for the site"
fi

python3 scripts/own_folder.py "$WORK" "$OUT"
mkdir -p "$LINK" "$WORK/shots"

if [ -n "${AZ_SITE_LIB_DIR:-}" ]; then
  cp "$AZ_SITE_LIB_DIR/libazul.so" "$LINK/"
else
  # The profile and the features of build_dll_e2e in rust.yml. The e2e board runs that library.
  cargo build --profile e2e-dll -p azul-dll --features build-dll --target-dir target/e2e-dll
  cp target/e2e-dll/e2e-dll/libazul.so "$LINK/"
fi
phase library

packages=()
if [ -n "${SITE_SCREENS_EXPLORE:-}" ]; then
  # An exploring run: the apps named (AzMail,AzNotes) with no scenes yet. The logs name what a scene can click.
  IFS=',' read -r -a explored <<< "$SITE_SCREENS_EXPLORE"
  for package in "${explored[@]}"; do packages+=(-p "$package"); done
else
  while read -r package; do packages+=(-p "$package"); done < <(python3 scripts/site_screens.py cargo-packages)
fi
# The build script of azul-dll refuses a libazul in the cargo profile directory. It links the copy in $LINK.
export AZ_LINK_PATH="$LINK"
export LD_LIBRARY_PATH="$LINK${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
# --keep-going: an app that does not compile fails only its own scenes ("no binary" below), and the pictures of the other apps are made.
# A binary that needs a feature of its package (the preview window of the forge views): package/feature, as cargo takes it.
features="$(python3 scripts/site_screens.py features)"
cargo build --keep-going "${packages[@]}" ${features:+--features "$features"} || echo "site screens: an app did not build, its scenes fail below"
phase apps

if [ -n "${SITE_SCREENS_EXPLORE:-}" ]; then
  python3 scripts/site_screens.py explore "$WORK/scenarios" "$SITE_SCREENS_EXPLORE"
  python3 scripts/site_screens.py run target/debug "$WORK/scenarios" "$WORK/shots" || true
  phase explore
  exit 0
fi
python3 scripts/site_screens.py scenarios "$WORK/scenarios"
status=0
python3 scripts/site_screens.py run target/debug "$WORK/scenarios" "$WORK/shots" || status=1
phase scenes
if [ "$status" -ne 0 ]; then
  echo "site screens: a scene failed, see the lines above"
  exit 1
fi

python3 scripts/site_screens.py pack "$WORK/shots" "$OUT"
# The same scenes in German: the pictures of the German pages, <slug>/<platform>-<n>.de.webp next to the English ones.
python3 scripts/site_screens.py scenarios "$WORK/scenarios-de" --lang de
python3 scripts/site_screens.py run target/debug "$WORK/scenarios-de" "$WORK/shots-de" || { echo "site screens: a German scene failed, see the lines above"; exit 1; }
python3 scripts/site_screens.py pack "$WORK/shots-de" "$OUT" --lang de
phase german
# One picture per app for a look at the set: the phone screens, then the desktop screens, in one row.
# It is not part of the site.
python3 scripts/site_screens.py contact "$OUT" "$WORK/contact"
python3 scripts/site_screens.py contact "$OUT" "$WORK/contact" --lang de
phase pack
# The hero pictures of the products: a desktop window and a phone, composed from the pictures of the scenes. They land in $OUT/heroes, which
# rides in the same artifact. A partial run makes them only when it names `heroes`.
if [ -z "${SITE_SCREENS_ONLY:-}" ] || [[ ",$SITE_SCREENS_ONLY," == *",heroes,"* ]]; then
  python3 scripts/site_screens.py heroes "$WORK/shots" "$OUT/heroes"
  python3 scripts/site_screens.py heroes "$WORK/shots-de" "$OUT/heroes" --lang de
  phase heroes
fi
du -ab "$OUT" | sort -k2
