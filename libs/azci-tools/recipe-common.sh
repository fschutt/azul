#!/usr/bin/env bash
# recipe-common.sh: what the recipes of the store (*/build.sh) share, for bash 3.2 and newer. A recipe reads it after `set -euo pipefail`:
#
#   . "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe m4-wasix
#
#   recipe NAME              the name in front of each message
#   needs make m4            stops with the names of all programs that this computer lacks
#   run NAME COMMAND...      the output goes to NAME.log. When the command fails, the lines with an error and the end of the log are shown, and the
#                            recipe ends
#   attempt NAME COMMAND...  for `make -k`, where a part of the source fails that the package does not need (a test program): the recipe goes on, and
#                            `program` decides
#   d="$(folder zlib-)"      ../zlib-1.3.1, the one folder of that release beside the source; stops when there is none, or two
#   enter zlib-              goes into it. (`cd "$(folder zlib-)"` stays where it is when there is no folder: cd takes the empty word.)
#   program src/m4 m4        src/m4 has to be WebAssembly and becomes bin/m4 of the package
#   stop WORDS...            ends the recipe with a sentence
#   fetch URL SHA256 FILE    a pinned download (fetch.sh)
#   HOST                     the words of configure for a guest: ./configure "${HOST[@]}"
#   J                        how many commands make starts at once
#
# LOGS is the folder of the logs: the one where the recipe begins, or what the recipe sets.
. "$(dirname "${BASH_SOURCE[0]}")/fetch.sh"

# The processor of --build is always the same word. An ARM server that says its own would make another ruby: configure keeps its words in the program.
HOST=(--host=wasm32-wasmer-wasi --build=x86_64-pc-linux-gnu)
J="${AZCI_JOBS:-2}"
RECIPE=recipe
LOGS="$PWD"
LAST_LOG=""

recipe() { RECIPE="$1"; }
stop() { echo "$RECIPE: $*" >&2; exit 4; }

needs() {
  local name missing=""
  for name in "$@"; do command -v "$name" > /dev/null || missing="$missing $name"; done
  [ -z "$missing" ] || stop "this computer lacks:$missing"
}

# A program can fail without a line that names an error ("Killed", when the memory was full): the end of the log is shown in any case.
show_log() {
  local lines
  lines="$(grep -a -m 20 -A 3 -E 'error:|Error [0-9]|CMake Error|undefined|duplicate symbol|[*][*][*]' "$1" | cut -c1-300)" || lines=""
  [ -z "$lines" ] || printf '%s\n--\n' "$lines" >&2
  tail -n 20 "$1" | cut -c1-300 >&2
}

run() {
  local log="$LOGS/$1.log" code=0 words
  shift; words="$*"
  "$@" > "$log" 2>&1 < /dev/null || code=$?
  [ "$code" != 0 ] || return 0
  show_log "$log"
  stop "${words:0:200} ended with $code (log $log)"
}

attempt() {
  local code=0 words
  LAST_LOG="$LOGS/$1.log"
  shift; words="$*"
  "$@" > "$LAST_LOG" 2>&1 < /dev/null || code=$?
  [ "$code" = 0 ] || echo "$RECIPE: ${words:0:200} ended with $code; the programs of the package are checked next" >&2
}

folder() {
  local top found
  top="$(cd .. && pwd)"
  found=("${SOURCES:-$top}/$1"*/)
  [ -d "${found[0]}" ] || stop "no folder $1* in ${SOURCES:-$top}"
  [ "${#found[@]}" = 1 ] || stop "more than one folder $1* in ${SOURCES:-$top}"
  printf '%s\n' "${found[0]%/}"
}

enter() { local d; d="$(folder "$1")" || exit 4; cd "$d"; }

is_wasm() { [ "$(head -c 4 "$1" | od -An -tx1 | tr -d ' \n')" = 0061736d ]; }

program() {
  local to="${AZCI_STAGE:?}/bin"
  if [ ! -f "$1" ]; then
    [ -z "$LAST_LOG" ] || show_log "$LAST_LOG"
    stop "$1 was not built"
  fi
  is_wasm "$1" || stop "$1 is no WebAssembly file"
  mkdir -p "$to"; cp "$1" "$to/$2"; chmod 0755 "$to/$2"
}
