#!/bin/bash
# build.sh: bash.wasm from the source folder of wasix-bash (the folder this script runs in), compiled and linked with wasixcc.
#
# The tree of wasix-bash holds the generated files (y.tab.c, syntax.c, builtins/builtext.h and the .c file of each builtin)
# and its own Makefiles, which name clang-19 and the sysroot of an older wasix-libc. This script compiles the same file lists
# (the OBJS of the top Makefile) with the same defines and include folders, with wasixcc and the sysroot that wasixcc brings.
# Controls: CC (default wasixcc), AZCI_JOBS (compile jobs, default 2), AZCI_SYNTAX_ONLY=1 (stop after the syntax pass), AZCI_ONLY_LINK=1 (link the object files of an earlier run), AZCI_STRICT=1 (an implicit declaration is an error that names the function; the syntax pass then lists every one); WASIXCC_* settings of the caller are kept.
# A call of a function that no header declares compiles as `int f()`; when the function takes or returns a 64-bit value, wasm-ld only warns
# "function signature mismatch" and the call traps when it runs. The link step therefore stops with exit 5 when its output holds that warning.
# Every file of the list is first checked once with -fsyntax-only, so one run shows all errors; then the files are compiled and linked.
# fork() is declared by the sysroot only when exception handling is off (unistd.h: !__wasm_exception_handling__), and bash forks for every
# external command, so the default here is WASIXCC_WASM_EXCEPTIONS=no (setjmp then uses asyncify), as the git row does.
# The source calls functions through pointers of another type (the -Wno-incompatible-function-pointer-types flag above); WebAssembly traps on that
# ("indirect call type mismatch"), so wasm-opt gets --fpcast-emu, as in the wasm-opt line of the tree's own Makefile.
set -euo pipefail
export WASIXCC_WASM_EXCEPTIONS="${WASIXCC_WASM_EXCEPTIONS:-no}"
export WASIXCC_WASM_OPT_FLAGS="${WASIXCC_WASM_OPT_FLAGS:---fpcast-emu}"
CC="${CC:-wasixcc}"
JOBS="${AZCI_JOBS:-2}"
[ -f Makefile ] && [ -f config.h ] && [ -f shell.c ] || { echo "build.sh: run it in the source folder of wasix-bash" >&2; exit 2; }

# version.h of the tree is a placeholder (DEFAULT_COMPAT_LEVEL 1, DISTVERSION "dist", no RELSTATUS): shell_compatibility_level was 1, so every
# compat31..compat50 behaviour was on (quotes inside ${...} in double quotes, pattern-substitution quote removal, the old RANDOM sequence)
# and BASH_VERSION read "dist.16(0)". It is made here as `make version.h` of bash's own Makefile makes it: mkversion.sh -b, version 5.1, release.
rm -f .build  # the number of the build: a second run in this folder gives the same version
sh support/mkversion.sh -b -S . -s release -d 5.1 -o version.h.new && mv version.h.new version.h
grep -q '^#define DEFAULT_COMPAT_LEVEL 51$' version.h && grep -q '^#define SCCSVERSION "@(#)Bash version 5.1.16(1) release GNU"$' version.h \
  || { echo "build.sh: version.h is not the one of bash 5.1.16 release:" >&2; cat version.h >&2; exit 6; }

# the config.h of the tree is of an older libc: without HAVE_TZSET a TZ that the script sets counts for the programs it starts, and not for printf %()T
sed -i 's|^/\* #undef HAVE_TZSET \*/$|#define HAVE_TZSET 1|' config.h && grep -q '^#define HAVE_TZSET 1$' config.h || { echo "build.sh: config.h has no line for HAVE_TZSET" >&2; exit 6; }

# the object files of the top Makefile, one per line, as dir/name (the top folder is "."): the SRC list and the OBJS list
python3 - > objects.list <<'PY'
import re
text = open("Makefile").read().replace("\\\n", " ")
def words(name):
    m = re.search(r"^%s\s*=(.*)$" % name, text, re.M)
    return [w for w in re.sub(r"#.*", "", m.group(1)).split() if w]
src = words("SRC")
# the libc of the wasixcc sysroot has these functions (wasm-ld: duplicate symbol); the Makefile of the tree was written for an older sysroot without them
skip = {"lib/sh/dprintf", "lib/sh/snprintf", "lib/sh/strdup", "lib/sh/strftime", "lib/sh/strstr"}
for w in words("OBJS"):
    if w == "$(SRC:=.o)":
        for s in src:
            print("./" + s)
    elif w.endswith(".o"):
        o = w[:-2] if "/" in w else "./" + w[:-2]
        if o not in skip:
            print(o)
PY
echo "build.sh: $(wc -l < objects.list) objects named by the Makefile (5 replacement objects of lib/sh left out, the libc of the sysroot has them)"
missing=0
while read -r o; do [ -f "$o.c" ] || { echo "build.sh: no source file $o.c" >&2; missing=1; }; done < objects.list
[ "$missing" = 0 ] || exit 3

# the warnings of the tree: the old code of bash raises many that name no defect, so they are silenced; with AZCI_STRICT=1 an implicit declaration is an error
QUIET='-w -Wno-incompatible-function-pointer-types -Wno-implicit-function-declaration -Wno-int-conversion -Wno-deprecated-non-prototype'
[ -z "${AZCI_STRICT:-}" ] || QUIET='-Werror=implicit-function-declaration -Wno-incompatible-function-pointer-types -Wno-int-conversion -Wno-deprecated-non-prototype'

# OSTYPE is that of a runner of GitHub: `[[ $OSTYPE == linux* ]] && make test` left the tests out, and the step passed
# starts the compiler with the defines of every Makefile of the tree, the flags of one folder and the arguments that follow it
cc_in() { # FOLDER ARGUMENT..
  local folder; folder="$(flags_of "$1")" || return 1
  shift
  # QUIET and the flags of a folder are lists of words of this script, without a space inside a word
  # shellcheck disable=SC2086
  "$CC" -O2 $QUIET -fno-trapping-math '-DPACKAGE="bash"' '-DLOCALEDIR="/usr/local/share/locale"' '-DCONF_HOSTTYPE="wasm32"' '-DCONF_OSTYPE="linux-gnu"' \
    '-DCONF_MACHTYPE="wasm32-wasmer-wasi"' '-DCONF_VENDOR="wasmer"' -D_WASI_EMULATED_MMAN -D_WASI_EMULATED_SIGNAL -D_WASI_EMULATED_PROCESS_CLOCKS \
    ${HAS_SIGINTERRUPT:+"$HAS_SIGINTERRUPT"} $folder "$@"
}

# config.h was made with a libc that had no siginterrupt; nojobs.c then brings a static one, which clashes with the libc that has it
HAS_SIGINTERRUPT=''
printf '#include <signal.h>\nint f(void) { return siginterrupt(2, 0); }\n' > has-siginterrupt.c
if "$CC" -Werror=implicit-function-declaration -c -fsyntax-only has-siginterrupt.c 2>/dev/null; then
  HAS_SIGINTERRUPT=-DHAVE_SIGINTERRUPT=1
fi

# the flags of one folder, as its own Makefile has them: its folder, the folder above it, the top folder, include and lib
flags_of() {
  case "$1" in
    .) echo "-include ./config.h -I. -I./include -I./lib" ;;
    builtins) echo "-include ./config.h -Ibuiltins -I. -I./include -I./lib" ;;
    lib/sh) echo "-include ./config.h -Ilib/sh -Ilib -I. -I./include -I./lib" ;;
    lib/glob) echo "-include strmatch.h -include ./config.h -Ilib/glob -Ilib -I. -I./include -I./lib" ;;
    lib/readline|lib/termcap) echo "-include ./config.h -I$1 -Ilib -I. -I./include -I./lib -I./lib/termcap -DNEED_EXTERN_PC" ;;
    *) echo "build.sh: no flags for the folder $1" >&2; return 1 ;;
  esac
}
compile() {
  mode="$1"; o="$2"; d="$(dirname "$o")"; d="${d#./}"; [ "$d" = "" ] && d=.
  if [ "$mode" = syntax ]; then
    cc_in "$d" -c -fsyntax-only "$o.c" || { echo "build.sh: syntax check failed: $o.c" >&2; return 1; }
  else
    cc_in "$d" -c "$o.c" -o "$o.o" || { echo "build.sh: compile failed: $o.c" >&2; return 1; }
  fi
}
export -f compile cc_in flags_of
export CC QUIET HAS_SIGINTERRUPT
if [ -z "${AZCI_ONLY_LINK:-}" ]; then
  # every file once with -fsyntax-only (the objects and shell.c), so that one run shows all errors
  { cat objects.list; echo ./shell; } > syntax.list
  t0=$(date +%s)
  if ! xargs -P "$JOBS" -n 1 bash -c 'compile syntax "$1"' _ < syntax.list; then
    echo "build.sh: the syntax pass failed, the lines 'syntax check failed' name the files" >&2
    exit 4
  fi
  echo "build.sh: syntax pass over $(wc -l < syntax.list) files ok in $(( $(date +%s) - t0 )) s"
  [ -z "${AZCI_SYNTAX_ONLY:-}" ] || { echo "build.sh: AZCI_SYNTAX_ONLY set, stop before the compile"; exit 0; }
  t0=$(date +%s)
  xargs -P "$JOBS" -n 1 bash -c 'compile object "$1"' _ < objects.list
  echo "build.sh: compiled in $(( $(date +%s) - t0 )) s"
else
  echo "build.sh: AZCI_ONLY_LINK set, the object files of an earlier run are linked"
fi

objs=()
while read -r o; do objs+=("$o.o"); done < objects.list
t0=$(date +%s)
# shell.c is the main program: it is compiled in the link step, as in the Makefile
# the output of the link is kept in link.log: wasm-ld reports a function that two objects declare with different signatures as a warning only
cc_in . shell.c "${objs[@]}" -Wl,--max-memory=4294967296 -Wl,-z,stack-size=8388608 -o bash.wasm 2>&1 | tee link.log
if grep -q 'signature mismatch' link.log; then
  echo "build.sh: the link reported function signature mismatches (link.log), a call of such a function traps when it runs:" >&2
  grep -A3 'signature mismatch' link.log | head -n 60 >&2
  mv bash.wasm bash.wasm.rejected
  exit 5
fi
echo "build.sh: linked in $(( $(date +%s) - t0 )) s: $(wc -c < bash.wasm | tr -d ' ') bytes"
echo "build.sh: output $(pwd)/bash.wasm"
