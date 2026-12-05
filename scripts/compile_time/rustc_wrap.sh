#!/usr/bin/env bash
# RUSTC_WRAPPER for a timing run. It adds one line per rustc call to $CT_LOG:
#   crate, crate types, wall s, user s, system s, peak memory in KiB, codegen units, opt level
# A build script is a crate named build_script_build. Calls without --crate-name pass through.
#
# Optional, and only for compilers that take -Z flags (nightly, or the pinned stable one through RUSTC_BOOTSTRAP,
# which this script sets for the one rustc process and never for a build script):
#   CT_TIME_PASSES_DIR    add -Ztime-passes; the pass lines of each call go to <dir>/<crate>.<pid>.txt
#   CT_SELF_PROFILE_DIR   add -Zself-profile into that directory
#   CT_EXTRA_RUSTC_FLAGS  more flags for every call, word split
#   CT_DUMP_ARGS          crate names, comma separated, whose command line is saved to $CT_LOG.args.<crate>
rustc="$1"; shift
name=""; ty=""; cgu=""; opt=""; prev=""
for a in "$@"; do
  case "$prev" in
    --crate-name) name="$a" ;;
    --crate-type) ty="${ty:+$ty,}$a" ;;
  esac
  case "$a" in
    codegen-units=*) cgu="${a#codegen-units=}" ;;
    opt-level=*) opt="${a#opt-level=}" ;;
  esac
  prev="$a"
done
if [ -z "$name" ] || [ "$name" = "___" ] || [ -z "${CT_LOG:-}" ]; then exec "$rustc" "$@"; fi

# CT_DUMP_ARGS: crate names (comma separated) whose full rustc command line goes to $CT_LOG.args.<crate>
case ",${CT_DUMP_ARGS:-}," in *",$name,"*) printf '%s\n' "$rustc" "$@" > "$CT_LOG.args.$name" ;; esac

extra=()
if [ -n "${CT_SELF_PROFILE_DIR:-}" ]; then
  extra+=("-Zself-profile=$CT_SELF_PROFILE_DIR" "-Zself-profile-events=default")
  export RUSTC_BOOTSTRAP=1
fi
if [ -n "${CT_EXTRA_RUSTC_FLAGS:-}" ]; then
  # shellcheck disable=SC2206
  extra+=($CT_EXTRA_RUSTC_FLAGS)
  export RUSTC_BOOTSTRAP=1
fi
tp=""
if [ -n "${CT_TIME_PASSES_DIR:-}" ]; then
  extra+=("-Ztime-passes")
  export RUSTC_BOOTSTRAP=1
  tp="$CT_TIME_PASSES_DIR/$name.$$.txt"
fi

t="$(mktemp)"
if [ -n "$tp" ]; then
  # The pass lines go to the file and not on to cargo; every other stderr line (the JSON messages cargo reads) goes on.
  /usr/bin/time -f "%e %U %S %M" -o "$t" "$rustc" "$@" ${extra[@]+"${extra[@]}"} \
    2> >(tee "$tp" | grep --line-buffered -v '^[[:space:]]*time:' >&2)
  rc=$?
  # let the filter drain before this process ends (cargo reads until the pipe closes)
  wait
else
  /usr/bin/time -f "%e %U %S %M" -o "$t" "$rustc" "$@" ${extra[@]+"${extra[@]}"}
  rc=$?
fi
read -r wall user sys rss < <(tail -n 1 "$t")
rm -f "$t"
printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$name" "$ty" "$wall" "$user" "$sys" "$rss" "$cgu" "$opt" >> "$CT_LOG"
exit "$rc"
