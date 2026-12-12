#!/usr/bin/env bash
# The startup timeline of AzWidgets on the X11 shell under Xvfb with the CPU renderer, a RELEASE build, starts nobody touches: every layout
# pass after the first picture with the exit it took and why it did not take the cheaper ones (`layout_exit`, E78), who asked for it
# (`by=<file>:<line> via=<event>`, E76), and one start with the layout profile (AZ_PROFILE=cpu: the spans of each pass).
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/x11_start_timeline.sh' --codegen --artifacts 'out/*.txt'
set +e
echo "=== runner: $(uname -a), cores $(nproc)"
[ "${GITHUB_ACTIONS:-}" = "true" ] && sudo apt-get install -y -qq xvfb xauth libegl1 libegl-mesa0 libgl1 libgl1-mesa-dri libglx-mesa0 libgles2 libxkbcommon0 libxkbcommon-x11-0 libx11-6 libx11-xcb1 libxext6 libxrender1 libxrandr2 libxi6 libxcursor1 fonts-dejavu-core fonts-liberation libv4l-dev >/dev/null 2>&1
mkdir -p out
echo "=== libazul (release, build-dll)"
cargo build -p azul-dll --features build-dll --release 2>&1 | tail -4
# a GitHub runner has RUNNER_TEMP; the Linux box has not
cabi="${RUNNER_TEMP:-$PWD/out}/azul-cabi"
mkdir -p "$cabi"
cp target/release/libazul.so "$cabi/" || { echo "NO libazul.so"; ls target/release | head -30; }
echo "=== AzWidgets (release, linked dynamically)"
AZ_LINK_PATH="$cabi" cargo build -p azlin-widgets --release 2>&1 | tail -4
ls -la target/release/AzWidgets
Xvfb :99 -screen 0 1280x800x24 >/dev/null 2>&1 &
sleep 2
export DISPLAY=:99
export LD_LIBRARY_PATH="$cabi"
export XDG_CACHE_HOME="$(mktemp -d)"
for run in 1 2 3; do
  echo "=== X11 start $run (AZ_STARTUP=1, 25 s, nobody touches it)"
  AZ_STARTUP=1 timeout 25 target/release/AzWidgets > "out/x11-$run.txt" 2>&1
  grep -aE "^\[startup\] (late|first_present at|layout passes)|layout_begin|layout_phases|layout_exit|layout_end" "out/x11-$run.txt" | cut -c1-1600 | head -40
done
echo "=== X11 start with the layout profile (AZ_PROFILE=cpu AZ_STARTUP=1)"
AZ_PROFILE=cpu AZ_STARTUP=1 timeout 25 target/release/AzWidgets > out/x11-profile.txt 2>&1
grep -aE "layout pass|^\[startup\] late: layout_(begin|phases|exit|end)" out/x11-profile.txt | cut -c1-1200 | head -40
echo "=== done"
