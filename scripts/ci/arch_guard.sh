#!/usr/bin/env bash
# The architecture guard of a CI job: does the program the job is about to run match the machine it runs on?
#
# A program of another architecture does not fail loudly. On an Apple Silicon runner an x86_64 program runs under Rosetta,
# on a Windows ARM64 runner under the x64 emulation, on a Linux runner under qemu when binfmt is set up. It runs, and it runs
# several times slower. The Racket installer of the macOS e2e job was x86_64 on an arm64 runner for months: the shell test
# took 24 minutes and then failed, because the x86_64 Racket could not load the arm64 libazul.dylib.
#
# Usage:
#   arch_guard.sh [options] <file | directory> ...
#   arch_guard.sh [options] --on-path <command> ...      the file a command name resolves to; a command that is not installed is skipped
#   arch_guard.sh --classify                             read one line of `file -b` output from stdin, print the architecture
#
# Options:
#   --allow 'GLOB|reason'   a mismatch of a path that matches GLOB is allowed; the reason is required and is printed
#   --warn                  report mismatches as warnings and exit 0 (the first rollout of the guard in a job)
#   --quiet                 print only mismatches
# Env:
#   ARCH_GUARD_ALLOW        more allow entries, one 'GLOB|reason' per line
#   ARCH_GUARD=off          do nothing, exit 0
#
# What it prints: `uname -m`, on macOS `sysctl sysctl.proc_translated` (1 = this shell itself runs under Rosetta) and the
# hardware architecture, then one line per file: OK, ALLOWED or MISMATCH.
# Exit: 0 all fine (or --warn), 1 a mismatch that is not allowed, 2 a wrong call.
#
# The guard cannot make a job red by accident: no `file`, a file that does not exist, a script, an archive, a wasm module and
# a file that `file` cannot tell are all skipped with a line saying so. Only a binary of a known other architecture fails.
# It reads each file once with `file -b` and finishes in seconds. A directory is scanned two levels deep, at most 200 files.
# Written for bash 3.2 (the macOS default).
set -uo pipefail

MAX_FILES=200
warn_only=0
quiet=0
allow=""
inputs=""
mode=check

die() { echo "arch_guard: $*" >&2; exit 2; }

add_allow() {
  case "$1" in
    *'|'*?) ;;
    *) die "--allow needs 'GLOB|reason', with a reason: got '$1'" ;;
  esac
  allow="${allow}${1}
"
}

# `file -b` output on stdin -> one word: x86_64 arm64 i386 arm32 ppc s390x riscv64 mips, or universal:<a>+<b>, or
# script / archive / wasm / unknown (nothing to check).
classify() {
  local line
  line="$(cat)"
  case "$line" in
    *'Mach-O universal binary'*)
      local a=""
      case "$line" in *x86_64*) a="x86_64" ;; esac
      case "$line" in *arm64*) a="${a:+$a+}arm64" ;; esac
      case "$line" in *i386*) a="${a:+$a+}i386" ;; esac
      echo "universal:${a:-unknown}"; return ;;
    *Mach-O*arm64*) echo arm64; return ;;
    *Mach-O*x86_64*) echo x86_64; return ;;
    *Mach-O*i386*) echo i386; return ;;
    *ELF*x86-64*|*ELF*x86_64*) echo x86_64; return ;;
    *ELF*'80386'*) echo i386; return ;;
    *ELF*'ARM aarch64'*|*ELF*aarch64*) echo arm64; return ;;
    *ELF*'ARM,'*) echo arm32; return ;;
    *ELF*PowerPC*) echo ppc; return ;;
    *ELF*'S/390'*) echo s390x; return ;;
    *ELF*RISC-V*) echo riscv64; return ;;
    *ELF*MIPS*) echo mips; return ;;
    *PE32+*x86-64*|*PE32+*x86_64*) echo x86_64; return ;;
    *PE32+*[Aa]arch64*|*PE32+*ARM64*|*PE32+*Arm64*) echo arm64; return ;;
    *PE32*'80386'*) echo i386; return ;;
    *PE32*ARM*) echo arm32; return ;;
    *WebAssembly*|*'wasm'*) echo wasm; return ;;
    *'ar archive'*|*'current ar archive'*) echo archive; return ;;
    *script*|*'ASCII text'*|*'UTF-8'*|*'text executable'*) echo script; return ;;
  esac
  echo unknown
}

host_arch() {
  case "$(uname -s)" in
    Darwin)
      # `uname -m` says x86_64 in a shell that runs under Rosetta, on arm64 hardware. The hardware flag is not fooled.
      if [ "$(sysctl -n hw.optional.arm64 2>/dev/null || echo 0)" = 1 ]; then echo arm64; else echo x86_64; fi ;;
    Linux)
      case "$(uname -m)" in
        x86_64|amd64) echo x86_64 ;;
        aarch64|arm64) echo arm64 ;;
        i?86) echo i386 ;;
        armv7*|armv8l|armv6*) echo arm32 ;;
        *) uname -m ;;
      esac ;;
    MINGW*|MSYS*|CYGWIN*)
      case "${PROCESSOR_ARCHITEW6432:-${PROCESSOR_ARCHITECTURE:-}}" in
        ARM64) echo arm64 ;;
        AMD64|x86_64) echo x86_64 ;;
        x86) echo i386 ;;
        *) uname -m ;;
      esac ;;
    *) uname -m ;;
  esac
}

# How a program of arch $2 runs on a machine of arch $1: native | how-it-is-emulated | no (cannot run at all)
verdict() {
  local host="$1" bin="$2" os
  os="$(uname -s)"
  case "$bin" in
    script|archive|wasm|unknown) echo skip; return ;;
    universal:*)
      case "+${bin#universal:}+" in *"+${host}+"*) echo native; return ;; esac
      bin="${bin#universal:}" ;;
  esac
  [ "$host" = "$bin" ] && { echo native; return; }
  case "$host:$bin:$os" in
    x86_64:i386:Linux|x86_64:i386:MINGW*|x86_64:i386:MSYS*|x86_64:i386:CYGWIN*) echo native; return ;;
    arm64:x86_64:Darwin) echo "emulated by Rosetta 2"; return ;;
    arm64:x86_64:MINGW*|arm64:x86_64:MSYS*|arm64:x86_64:CYGWIN*) echo "emulated by the Windows x64 layer"; return ;;
    arm64:i386:MINGW*|arm64:i386:MSYS*|arm64:i386:CYGWIN*) echo "emulated by the Windows x86 layer"; return ;;
    arm64:*:Linux|x86_64:*:Linux) echo "emulated by qemu-user, or cannot run (exec format error)"; return ;;
  esac
  echo "cannot run on this machine"
}

allowed_reason() {
  # the first allow entry whose glob matches the path or the file's name
  local entry glob reason path="$1"
  while IFS= read -r entry; do
    [ -n "$entry" ] || continue
    glob="${entry%%|*}"; reason="${entry#*|}"
    # shellcheck disable=SC2254
    case "$path" in $glob) echo "$reason"; return 0 ;; esac
    # shellcheck disable=SC2254
    case "$(basename "$path")" in $glob) echo "$reason"; return 0 ;; esac
  done <<EOF
${allow}${ARCH_GUARD_ALLOW:-}
EOF
  return 1
}

# The files of one argument: the file itself, or the executables and libraries of a directory.
expand() {
  local p="$1"
  if [ -d "$p" ]; then
    find "$p" -maxdepth 2 -type f \( -perm -u+x -o -name '*.so' -o -name '*.so.*' -o -name '*.dylib' -o -name '*.dll' -o -name '*.exe' -o -name '*.pyd' \) 2>/dev/null | sort | head -n "$MAX_FILES"
  else
    printf '%s\n' "$p"
  fi
}

annotate() { # level message
  if [ -n "${GITHUB_ACTIONS:-}" ]; then echo "::$1::$2"; else echo "$1: $2"; fi
}

[ "${ARCH_GUARD:-}" = off ] && { echo "arch_guard: off (ARCH_GUARD=off)"; exit 0; }

while [ $# -gt 0 ]; do
  case "$1" in
    --classify) mode=classify ;;
    --warn) warn_only=1 ;;
    --quiet) quiet=1 ;;
    --allow) shift; [ $# -gt 0 ] || die "--allow needs an argument"; add_allow "$1" ;;
    --on-path)
      shift
      [ $# -gt 0 ] || die "--on-path needs a command name"
      while [ $# -gt 0 ] && [ "${1#--}" = "$1" ]; do
        if p="$(command -v "$1" 2>/dev/null)" && [ -n "$p" ]; then
          inputs="${inputs}${p}
"
        else
          echo "skip   $1: not installed"
        fi
        shift
      done
      continue ;;
    --help|-h) sed -n '2,29p' "$0"; exit 0 ;;
    --*) die "unknown option $1" ;;
    *) inputs="${inputs}${1}
" ;;
  esac
  shift
done

if [ "$mode" = classify ]; then classify; exit 0; fi

host="$(host_arch)"
translated=""
if [ "$(uname -s)" = Darwin ]; then
  translated="$(sysctl -n sysctl.proc_translated 2>/dev/null || echo n/a)"
fi
echo "arch_guard: uname -m = $(uname -m), machine = $host${translated:+, sysctl sysctl.proc_translated = $translated}"

bad=0
if [ "$translated" = 1 ]; then
  if r="$(allowed_reason "shell")"; then
    echo "ALLOWED this shell runs under Rosetta ($r)"
  else
    annotate error "this job's shell runs under Rosetta: an x86_64 process on an arm64 machine (sysctl.proc_translated = 1)"
    bad=1
  fi
fi

if ! command -v file >/dev/null 2>&1; then
  echo "arch_guard: no 'file' on this machine, the files are not checked"
  [ "$bad" = 0 ] && exit 0 || { [ "$warn_only" = 1 ] && exit 0; exit 1; }
fi

count=0
checked=0
while IFS= read -r arg; do
  [ -n "$arg" ] || continue
  if [ ! -e "$arg" ]; then echo "skip   $arg: does not exist"; continue; fi
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    count=$((count + 1))
    if [ "$count" -gt "$MAX_FILES" ]; then echo "arch_guard: more than $MAX_FILES files, the rest are not checked"; break 2; fi
    desc="$(file -b -L "$f" 2>/dev/null | head -n 1)"
    kind="$(printf '%s\n' "$desc" | classify)"
    v="$(verdict "$host" "$kind")"
    case "$v" in
      skip) [ "$quiet" = 1 ] || echo "skip   $f: $kind"; continue ;;
      native) checked=$((checked + 1)); [ "$quiet" = 1 ] || echo "OK     $f: $kind on $host, native"; continue ;;
    esac
    checked=$((checked + 1))
    if r="$(allowed_reason "$f")"; then
      echo "ALLOWED $f: $kind on $host, $v ($r)"
    else
      annotate error "MISMATCH $f is $kind, this machine is $host: $v. [$desc]"
      bad=1
    fi
  done <<EOF2
$(expand "$arg")
EOF2
done <<EOF3
${inputs}
EOF3

echo "arch_guard: $checked file(s) checked"
if [ "$bad" = 1 ]; then
  if [ "$warn_only" = 1 ]; then echo "arch_guard: mismatches found, --warn: not failing"; exit 0; fi
  exit 1
fi
exit 0
