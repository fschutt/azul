#!/usr/bin/env bash
# common.sh: helpers of the Wasmer performance scripts. Source it.
#   . "$HERE/common.sh"; wp_setup <name>
# The patches of tools.json and the pins (Wasmer, wasixcc) come from libs/azci-tools at the pinned commit TOOLS_SHA of master, fetched into $TB.
# TOOLS_SHA is 856ed4ecd3. tools.json, pins.sh, patches.json and wasmer-bugs/ are the same bytes there as at 92618a1263, the pin of the runs of 14 Dec 2026, so no engine build changes.
# A later change of one of them on master changes no script here until this sha moves.
# Nothing here uploads anything. Output of a script: lines "RESULT | ..." and the files below azci-out/wasmer-perf.
TOOLS_SHA="${TOOLS_SHA:-856ed4ecd3b6fed27ac26ff40b26d707600a4731}"

# The token of the runner (ephemeral, contents: read and actions: read of a public repository) is kept in a shell variable that is not exported, because the scripts
# unset GH_TOKEN and GITHUB_TOKEN before they run foreign code. wp_wasixcc hands it to the one command `wasixccenv download-all`, as an environment variable of that
# command only, so that the download of the release info has the rate limit of a token. It is never put on a command line and never printed.
KEEP_TOKEN="${GH_TOKEN:-${GITHUB_TOKEN:-}}"

wp_get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 --connect-timeout 30 --speed-limit 1000 --speed-time 60 -A wasmer-perf -o "$1" "$2"; }

wp_machine() {
  local arch model part
  arch="$(uname -m)"
  model="$(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2; exit}')"
  part="$(grep -m1 -E '^CPU part' /proc/cpuinfo | tr -d '\t')"
  echo "RESULT | machine | $arch | $(nproc) cpus | $(free -g | awk '/Mem/{print $2" GB"}') | $model | $part | $(. /etc/os-release; echo "$PRETTY_NAME") | kernel $(uname -r) | image $(printenv ImageVersion || echo unknown)"
  echo "RESULT | libgcc | $(dpkg-query -W -f='${Package} ${Version}' libgcc-s1 2>/dev/null || echo unknown) | glibc $(ldd --version | head -n 1 | awk '{print $NF}')"
  echo "RESULT | cpu flags | $(grep -m1 -E '^(flags|Features)' /proc/cpuinfo | cut -d: -f2 | sed 's/^ *//')"
  echo "RESULT | cpu governor/turbo | $(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null || echo none) | $(cat /sys/devices/system/cpu/intel_pstate/no_turbo 2>/dev/null || echo na) | smt $(cat /sys/devices/system/cpu/smt/active 2>/dev/null || echo na) | threads/core $(lscpu | awk -F: '/Thread\(s\) per core/ {gsub(/ /,"",$2); print $2}')"
  lscpu | grep -E 'Model name|Thread|Core|Socket|L1|L2|L3|Vendor|BogoMIPS|Hypervisor' > "$OUTD/lscpu.txt" 2>/dev/null
}

wp_setup() {
  T="${RUNNER_TEMP:-$HOME}/wperf-$1"
  OUTD="$PWD/azci-out/wasmer-perf"
  mkdir -p "$T"/{dl,log,home,tmp} "$OUTD"
  START=$SECONDS
  wp_machine
}

# wp_tools_branch: master at TOOLS_SHA, only libs/azci-tools and scripts, in $TB
wp_tools_branch() {
  TB="$T/tb"
  [ -d "$TB/libs/azci-tools" ] && return 0
  git fetch -q --depth 1 --filter=blob:none origin "$TOOLS_SHA" 2>"$T/log/fetch-tools.log" || git fetch -q --depth 1 origin "$TOOLS_SHA" 2>>"$T/log/fetch-tools.log" || { cat "$T/log/fetch-tools.log"; return 1; }
  git worktree add -q --no-checkout --detach "$TB" FETCH_HEAD 2>>"$T/log/fetch-tools.log" || { cat "$T/log/fetch-tools.log"; return 1; }
  (cd "$TB" && git sparse-checkout set --cone libs/azci-tools scripts >/dev/null 2>&1; git checkout -q 2>>"$T/log/fetch-tools.log")
  [ -f "$TB/libs/azci-tools/tools.json" ] || { echo "tools branch checkout failed"; cat "$T/log/fetch-tools.log"; return 1; }
  echo "RESULT | tools branch | $TOOLS_SHA | $(ls "$TB/libs/azci-tools/wasmer-bugs"/*.patch | wc -l) patch files"
}

# wp_engine <run id> <dest dir>: the Wasmer file of an ingest or engine-build run, path in $WP_ENGINE_FILE
wp_engine() {
  local run="$1" dest="$2"
  mkdir -p "$dest"
  gh run download "$run" --repo fschutt/azul -n remote-Linux -D "$dest" > "$T/log/dl-engine-$run.log" 2>&1 || { cat "$T/log/dl-engine-$run.log"; return 1; }
  WP_ENGINE_FILE="$(find "$dest" -type f \( -name 'wasmer-7.6.0-*' -o -name 'wasmer-perf-*' \) | head -n 1)"
  [ -n "$WP_ENGINE_FILE" ] || { find "$dest" -type f | head; return 1; }
  chmod +x "$WP_ENGINE_FILE"
  echo "RESULT | engine | run $run | $(basename "$WP_ENGINE_FILE") | $(stat -c %s "$WP_ENGINE_FILE") bytes | sha384 $(sha384sum "$WP_ENGINE_FILE" | cut -c1-24) | $("$WP_ENGINE_FILE" --version 2>&1 | head -n 1)"
}

# wp_wasixcc: wasixcc of the pin in PATH
wp_wasixcc() {
  local url sha
  url="$(bash "$TB/libs/azci-tools/pins.sh" wasixcc-url)"; sha="$(bash "$TB/libs/azci-tools/pins.sh" wasixcc-sha256)"
  wp_get "$T/dl/wasixcc.tar.gz" "$url" || return 1
  echo "$sha  $T/dl/wasixcc.tar.gz" | sha256sum -c - >/dev/null || { echo "wasixcc sha256 mismatch"; return 1; }
  mkdir -p "$T/wasixcc/dl" "$T/wasixcc/bin"
  tar -xzf "$T/dl/wasixcc.tar.gz" -C "$T/wasixcc/dl"
  "$(find "$T/wasixcc/dl" -type f -name wasixccenv | head -n 1)" install-executables "$T/wasixcc/bin"
  export PATH="$T/wasixcc/bin:$PATH"
  local try ok=0
  # wasixccenv reads GITHUB_TOKEN for its requests to api.github.com. Without it the runners of one IP share the 60 requests an hour of an anonymous client, so
  # a 403 is answered by waiting: 30, 60, 120, 240 and 300 seconds, about 12 minutes in all (the fallback after a 403 with the token).
  for try in 1 2 3 4 5 6; do
    GITHUB_TOKEN="$KEEP_TOKEN" wasixccenv download-all > "$T/log/wasixcc-download.log" 2>&1 && { ok=1; break; }
    echo "wasixccenv download-all failed (try $try): $(grep -a -m3 -i 'error\|failed\|status\|timed' "$T/log/wasixcc-download.log" | cut -c1-200 | tr '\n' ' ')"
    case "$try" in 1) sleep 30;; 2) sleep 60;; 3) sleep 120;; 4) sleep 240;; 5) sleep 300;; esac
  done
  [ "$ok" = 1 ] || { head -n 8 "$T/log/wasixcc-download.log" | cut -c1-200; return 1; }
  wasixccenv print-sysroot 2>&1 | head -n 3
  echo "RESULT | wasixcc | $(wasixcc --version 2>&1 | head -n 1)"
}

# wp_perf_tools: perf for this kernel (stderr of apt is dropped)
wp_perf_tools() {
  sudo apt-get update -qq >/dev/null 2>&1
  sudo apt-get install -y -qq "linux-tools-$(uname -r)" linux-tools-common >/dev/null 2>&1 || sudo apt-get install -y -qq linux-tools-generic >/dev/null 2>&1
  PERF="$(command -v perf || true)"
  { [ -n "$PERF" ] && "$PERF" --version >/dev/null 2>&1; } || PERF="$(ls /usr/lib/linux-tools/*/perf 2>/dev/null | tail -n 1)"
  sudo sysctl -w kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0 >/dev/null 2>&1
  echo "RESULT | perf | ${PERF:-none} | $("$PERF" --version 2>&1 | head -n 1)"
}
