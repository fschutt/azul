#!/usr/bin/env bash
# Strip embedded LLVM bitcode (.llvmbc/.llvmcmd, __LLVM,__bitcode) + debug info
# from shipped static libraries, then ASSERT none survived.
#
# Why: [profile.prod-release] lto="thin" embeds ThinLTO bitcode in every object
# — 56-89% of every shipped .a/.lib (azul.lib 295 MB -> ~110 MB, whole release
# ~1.3-1.5 GB). Consumers of a prebuilt staticlib never run Rust ThinLTO, so
# the bitcode is 100% dead weight. Stripping post-build keeps the
# ThinLTO-optimized machine code bit-identical (switching to embed-bitcode=no
# would change codegen).
#
# Handles:
#   *.a        ELF (any arch — cross too, unlike host binutils strip, which
#              silently skipped the Android archives) and Mach-O, processed
#              whole-archive by llvm-objcopy.
#   *.lib      MSVC-style archives, which llvm-objcopy rejects at the archive
#              level -> member-wise via scripts/strip_coff_lib.py.
#   *.dll.lib  import libraries: skipped (no bitcode, objcopy can't parse them).
#
# Usage: strip_staticlib.sh <lib> [<lib> ...]
# Env:   STRIP_OBJCOPY=/path/to/llvm-objcopy to override tool discovery.
set -euo pipefail

find_objcopy() {
    if [ -n "${STRIP_OBJCOPY:-}" ]; then echo "$STRIP_OBJCOPY"; return; fi
    local sysroot
    sysroot="$(rustc --print sysroot 2>/dev/null || true)"
    local c
    for c in "$sysroot"/lib/rustlib/*/bin/rust-objcopy \
             "$sysroot"/lib/rustlib/*/bin/llvm-objcopy; do
        [ -x "$c" ] && { echo "$c"; return; }
    done
    if command -v llvm-objcopy >/dev/null 2>&1; then command -v llvm-objcopy; return; fi
    # Android NDK ships one (any arch's llvm-objcopy handles all targets)
    if [ -n "${ANDROID_NDK_HOME:-}" ]; then
        c="$(ls "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*/bin/llvm-objcopy 2>/dev/null | head -1)"
        [ -n "$c" ] && { echo "$c"; return; }
    fi
    # Last resort: the rustup component that ships llvm-objcopy
    if command -v rustup >/dev/null 2>&1; then
        rustup component add llvm-tools >/dev/null 2>&1 || true
        for c in "$sysroot"/lib/rustlib/*/bin/llvm-objcopy; do
            [ -x "$c" ] && { echo "$c"; return; }
        done
    fi
    return 1
}

OBJCOPY="$(find_objcopy)" || { echo "::error::strip_staticlib.sh: no llvm-objcopy found" >&2; exit 1; }
# rust-objcopy (llvm-tools) is dynamically linked against the toolchain's
# libLLVM.so (e.g. libLLVM.so.<llvm>-rust-1.90.0-stable), which lives in
# `$sysroot/lib` but isn't on the loader path — without this it dies with
# "error while loading shared libraries: libLLVM.so...: cannot open shared
# object file". Prepend the toolchain lib dir so the strip step can run.
_azul_sysroot="$(rustc --print sysroot 2>/dev/null || true)"
if [ -n "$_azul_sysroot" ] && [ -d "$_azul_sysroot/lib" ]; then
    export LD_LIBRARY_PATH="$_azul_sysroot/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    # macOS: the loader's variable is DYLD_LIBRARY_PATH, and the rust-objcopy of Rust 1.100 asks for @rpath/libLLVM.dylib, which its
    # own folders do not hold.
    export DYLD_LIBRARY_PATH="$_azul_sysroot/lib${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}"
fi
PYTHON="$(command -v python3 || command -v python)" || true
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# Bitcode + debug sections across the three object formats. llvm-objcopy
# ignores --remove-section names that don't exist in a given format.
FLAGS=(
    --remove-section=.llvmbc
    --remove-section=.llvmcmd
    --remove-section=__LLVM,__bitcode
    --remove-section=__LLVM,__cmdline
    --strip-debug
)

assert_no_bitcode() {
    # Belt: the section NAME only appears in section headers / load commands,
    # so a raw byte scan is a sufficient (and format-agnostic) assert.
    local f="$1" pat
    for pat in ".llvmbc" "__bitcode"; do
        if grep -qF -- "$pat" "$f" 2>/dev/null; then
            echo "::error::$f still contains a '$pat' section after stripping" >&2
            return 1
        fi
    done
}

# --optional: a named archive that does not exist is a clean skip.
# Without it, a missing archive is an ERROR.
#
# This script's job is to strip embedded ThinLTO bitcode AND assert none
# survived. A silent "skip (missing)" meant that when an upstream build step
# stopped producing e.g. libazul.a for a target, the assertion simply never ran —
# and the regression it guards (a 708 MB shipped android .a) could come back with
# the step still green. Absence of the input is indistinguishable from a clean
# strip, which is the whole failure mode.
OPTIONAL=0
args=()
for a in "$@"; do
    case "$a" in
    --optional) OPTIONAL=1 ;;
    *) args+=("$a") ;;
    esac
done
set -- "${args[@]+"${args[@]}"}"

if [ "$#" -eq 0 ]; then
    if [ "$OPTIONAL" = 1 ]; then
        echo "no archives matched (--optional): nothing to strip"
        exit 0
    fi
    echo "::error::strip_staticlib.sh: no archives given - nothing was stripped or asserted" >&2
    exit 1
fi

rc=0
for f in "$@"; do
    if [ ! -f "$f" ]; then
        if [ "$OPTIONAL" = 1 ]; then
            echo "skip (missing, --optional): $f"
        else
            echo "::error::strip_staticlib.sh: archive not found: $f (pass --optional if its absence is expected)" >&2
            rc=1
        fi
        continue
    fi
    case "$f" in
    *.dll.lib)
        echo "skip (import lib): $f"
        continue
        ;;
    *.lib)
        if [ -z "$PYTHON" ]; then echo "::error::python needed for $f" >&2; rc=1; continue; fi
        "$PYTHON" "$SCRIPT_DIR/strip_coff_lib.py" "$OBJCOPY" "$f" || rc=1
        continue
        ;;
    esac
    before=$(wc -c < "$f")
    if ! "$OBJCOPY" "${FLAGS[@]}" "$f"; then
        echo "::error::llvm-objcopy failed on $f" >&2
        # say where the toolchain keeps its LLVM library, so that the next failure is read in one look
        find "$_azul_sysroot" -name 'libLLVM*' 2>/dev/null | head -5 >&2 || true
        rc=1
        continue
    fi
    after=$(wc -c < "$f")
    [ "$before" -gt 0 ] || before=1
    echo "$f: $before -> $after bytes ($(( 100 - after * 100 / before ))% smaller)"
    assert_no_bitcode "$f" || rc=1
done
exit $rc
