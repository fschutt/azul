#!/bin/bash
# build.sh: perl for WASIX from the folder of the perl source with perl-cross unpacked over it (the folder this script runs in), configured and built with wasixcc.
#
# perl-cross runs the compiler for the target and no target code (it reads the sizes of the types from the symbol table of an object file: readelf-wasm in this folder does that for wasm objects): miniperl comes from the compiler of the host (cc), perl itself from wasixcc. Extensions are linked in (no dlopen).
# Controls: CC (default wasixcc), AZCI_JOBS (jobs, default 2), AZCI_CONFIGURE_ONLY=1 (stop after configure), AZCI_STAGE (the folder of the install, required), AZCI_PREFIX (the path of the tree inside the guest, default /perl);
# WASIXCC_* settings of the caller are kept. The defaults WASIXCC_WASM_EXCEPTIONS=no (the sysroot declares fork() when exceptions are off) and
# WASIXCC_WASM_OPT_FLAGS=--fpcast-emu (perl calls functions through pointers of another type) are set as in libs/azci-tools/bash-wasix/build.sh.
set -euo pipefail
# Reproducible (main 2026-12-19, store tarballs are write-once): SOURCE_DATE_EPOCH fixes __DATE__/__TIME__ (perl -V "Compiled at"), Configure gets
# fixed cf_time/cf_by/myhostname/myuname/osvers, and no build path goes into Config (the forced header is named without its folder).
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1764633600}"
export WASIXCC_WASM_EXCEPTIONS="${WASIXCC_WASM_EXCEPTIONS:-no}"
export WASIXCC_WASM_OPT_FLAGS="${WASIXCC_WASM_OPT_FLAGS:---fpcast-emu}"
CC="${CC:-wasixcc}"
JOBS="${AZCI_JOBS:-2}"
PREFIX="${AZCI_PREFIX:-/perl}"
STAGE="${AZCI_STAGE:?AZCI_STAGE names the folder of the install}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
[ -f configure ] && [ -f cnf/configure ] && [ -f perl.c ] || { echo "build.sh: run it in the perl source folder with perl-cross unpacked over it" >&2; exit 2; }
# perl-cross reads cnf/hints/<osname>; its option --hint names the file "hint" in version 1.6.5, so the osname is set instead
cp "$HERE/hints-wasi" cnf/hints/wasi
# the forced header sits in the source root (found from the working directory, and through -I of the core headers for extensions)
# and is installed with the core headers, so Config names it without a build path
cp "$HERE/azci-wasi.h" azci-wasi.h
CF_TIME="$(LC_ALL=C date -u -d "@$SOURCE_DATE_EPOCH" '+%a %b %e %H:%M:%S UTC %Y')"
# The link of perl names its export option -Wl,-E; wasixcc passes it to wasm-ld as the separate word -E, which takes the next word, perlmain.o, as its value.
# The long name has the same meaning and one word.
sed -i.orig 's/^perl\$x: LDFLAGS += -Wl,-E$/perl$x: LDFLAGS += -Wl,--export-dynamic/' Makefile
grep -q '^perl\$x: LDFLAGS += -Wl,--export-dynamic$' Makefile || { echo "build.sh: the Makefile of perl-cross has no line for the export option of the perl link" >&2; exit 2; }
# The extension re is linked into perl, and its copy of regcomp.c needs a private name for every function that regcomp.c holds: re_top.h lists the older
# ones, and the linker reports the seven that perl 5.44.0 added since (duplicate symbol, libperl.a(regcomp.o) and re.a(re_comp.o)).
chmod u+w ext/re/re_top.h # the file of the release archive is read-only
cat >> ext/re/re_top.h <<'H'

#define Perl_reg_add_data                         my_reg_add_data
#define Perl_release_RExC_state                   my_release_RExC_state
#define Perl_populate_anyof_bitmap_from_invlist   my_populate_anyof_bitmap_from_invlist
#define Perl_set_ANYOF_arg                        my_set_ANYOF_arg
#define Perl_add_above_Latin1_folds               my_add_above_Latin1_folds
#define Perl_get_ANYOFM_contents                  my_get_ANYOFM_contents
#define Perl_get_ANYOFHbbm_contents               my_get_ANYOFHbbm_contents
H
# the four-argument select gives bits, the libc wants a list of numbers (azci-wasi.h)
chmod u+w pp_sys.c
sed -i.orig -e 's/^    nfound = PerlSock_select($/    nfound = azci_select_bits(/' \
  -e '1i #ifndef AZCI_WASI_H /* miniperl of the host */\n#define azci_select_bits PerlSock_select\n#endif' pp_sys.c
[ "$(grep -c '^    nfound = azci_select_bits($' pp_sys.c)" = 2 ] || { echo "build.sh: pp_sys.c of this perl calls select in another way" >&2; exit 2; }
# errno-patch begin
# ext/Errno/Errno_pm.PL runs under miniperl of the host, so its $^O is linux and it reads /usr/include/errno.h of the host. The values of the
# errno names of perl are the ones of the target: the script reads the errno.h of the sysroot of the compiler (AZCI_ERRNO_H names another file),
# and its preprocessor call (wasixcc -E -P -, the source on standard input) gets the sysroot as a flag (AZCI_ERRNO_FLAGS names other flags).
SYSROOT="${AZCI_SYSROOT:-$(wasixccenv print-sysroot 2>/dev/null | tail -n 1)}"
case "$SYSROOT" in *" "*) echo "build.sh: the sysroot path '$SYSROOT' holds a space" >&2; exit 2 ;; esac
export AZCI_ERRNO_H="${AZCI_ERRNO_H:-$SYSROOT/include/errno.h}"
export AZCI_ERRNO_FLAGS="${AZCI_ERRNO_FLAGS---sysroot=$SYSROOT}"
[ -f "$AZCI_ERRNO_H" ] || { echo "build.sh: no errno.h at $AZCI_ERRNO_H (the sysroot of the compiler, AZCI_SYSROOT names it)" >&2; exit 2; }
chmod u+w ext/Errno/Errno_pm.PL
sed -i.orig -e 's/^    my \$linux_errno_h;$/    my $linux_errno_h = $ENV{AZCI_ERRNO_H};/' \
  -e "s/^    if (\\\$^O eq 'linux') {\$/    if (\\\$^O eq 'linux' \\&\\& !\\\$linux_errno_h) {/" \
  -e 's/^    return "\$cppstdin \$Config{cppflags} \$Config{cppminus}";$/    return "$cppstdin $Config{cppflags} " . ($ENV{AZCI_ERRNO_FLAGS} || "") . " $Config{cppminus}";/' ext/Errno/Errno_pm.PL
grep -q 'my \$linux_errno_h = \$ENV{AZCI_ERRNO_H};$' ext/Errno/Errno_pm.PL && grep -q "if (\\\$^O eq 'linux' && !\\\$linux_errno_h) {\$" ext/Errno/Errno_pm.PL \
  && grep -q 'ENV{AZCI_ERRNO_FLAGS}' ext/Errno/Errno_pm.PL \
  || { echo "build.sh: Errno_pm.PL of this perl has no lines for the errno.h and the preprocessor call of the host" >&2; exit 2; }
# errno-patch end
# static-dynaloader begin
# perl-cross leaves DynaLoader out of a build that has static extensions only, and perl then lacks DynaLoader::boot_DynaLoader. Cwd.pm, re.pm,
# if.pm and Unicode/UCD.pm boot their XS code when that sub exists, so Cwd needs it (its Perl fallback returned an empty result). A static perl
# takes all XS code from its own binary: dl_none.xs (named in the hints) gives DynaLoader the shape of a loader for static extensions only, and
# the edit below lets Makefile.config.SH list DynaLoader for this build, as the Configure of perl does for -Uusedl.
chmod u+w Makefile.config.SH
sed -i.orig "s/^\tdynaloader=''\$/\tdynaloader=DynaLoader/" Makefile.config.SH
grep -q "^[[:space:]]dynaloader=DynaLoader\$" Makefile.config.SH || { echo "build.sh: Makefile.config.SH of this perl-cross has no line dynaloader='' for a build without dynamic loading" >&2; exit 2; }
# static-dynaloader end
t0=$(date +%s)
# the compile and link tests of configure run the compiler a thousand times; the link step of wasixcc skips wasm-opt for them
READELF="$HERE/readelf-wasm" OBJDUMP="$(command -v objdump)" WASIXCC_RUN_WASM_OPT=no ./configure --target=wasm32-unknown-wasi --targetarch=wasm32-unknown-wasi --prefix="$PREFIX" \
  --cc="$CC" --ar=wasixar --ranlib=wasixranlib -Dosname=wasi --no-dynaloader -Duse64bitint \
  "-Dcf_time=$CF_TIME" -Dcf_by=azci -Dcf_email=azci@localhost -Dperladmin=azci@localhost -Dmyhostname=localhost -Dmydomain=.localdomain \
  -Dmyuname=wasi -Dosvers=wasix \
  "-Dccflags=-D_GNU_SOURCE -D_LARGEFILE_SOURCE -D_FILE_OFFSET_BITS=64 -DNO_ENV_ARRAY_IN_MAIN -DNO_LOCALE -include azci-wasi.h" "-Doptimize=-O2 -fwrapv -fno-strict-aliasing" "-Dcccdlflags=-Wno-unused-function" > configure.out 2>&1 || { tail -n 40 configure.out >&2; echo "build.sh: configure failed" >&2; exit 3; }
echo "build.sh: configured in $(( $(date +%s) - t0 )) s"
[ -z "${AZCI_CONFIGURE_ONLY:-}" ] || { echo "build.sh: AZCI_CONFIGURE_ONLY set, stop after configure"; exit 0; }
t0=$(date +%s)
# MakeMaker ends a run with "Please rerun the make command" when it has made a new Makefile of an extension (Time::HiRes does after its own tests); build.sh follows that line at most twice.
for round in 1 2 3; do
  if make -j"$JOBS" > "make$round.out" 2>&1; then break; fi
  grep -q 'Please rerun the make command' "make$round.out" && [ "$round" -lt 3 ] && { echo "build.sh: make asked for a rerun (round $round)"; continue; }
  tail -n 60 "make$round.out" >&2; echo "build.sh: make failed" >&2; exit 4
done
# perl-cross makes a static extension with "make static", which builds its library and leaves the .pm files of the extension in its own
# folder. pm_to_blib copies them into lib/ (List/Util.pm, POSIX.pm, Cwd.pm, ...), where the install takes them from. The stamp that
# perl-cross touches is older than the Makefile after the touch below, so the rule runs.
for ext_dir in $(sed -n "s/^fullpath_static_ext='\(.*\)'\$/\1/p" config.sh); do
  [ -f "$ext_dir/Makefile" ] || continue
  touch "$ext_dir/Makefile"
  make -C "$ext_dir" PERL_CORE=1 LIBPERL=libperl.a LINKTYPE=static pm_to_blib > "pm-to-blib-$(echo "$ext_dir" | tr / -).out" 2>&1 \
    || { tail -n 30 "pm-to-blib-$(echo "$ext_dir" | tr / -).out" >&2; echo "build.sh: pm_to_blib of $ext_dir failed" >&2; exit 4; }
done
for pm in lib/List/Util.pm lib/POSIX.pm lib/Cwd.pm lib/Data/Dumper.pm lib/Digest/SHA.pm lib/File/Spec.pm; do
  [ -f "$pm" ] || { echo "build.sh: $pm is not in the build tree after pm_to_blib" >&2; exit 4; }
done
# Errno_pm.PL writes an Errno.pm with an empty list of names when its preprocessor call fails; make finishes green anyway
ERRNO_N=$(grep -c -E '^[[:space:]]*E[A-Z0-9_]+ => [0-9]+' ext/Errno/Errno.pm || true)
[ "$ERRNO_N" -ge 100 ] || { echo "build.sh: ext/Errno/Errno.pm holds $ERRNO_N error names (at least 100 are expected)" >&2; exit 4; }
echo "build.sh: made in $(( $(date +%s) - t0 )) s"
t0=$(date +%s)
[ -z "$(ls -A "$STAGE" 2>/dev/null)" ] || { echo "build.sh: $STAGE holds files, name an empty folder" >&2; exit 2; }
mkdir -p "$STAGE"
make DESTDIR="$STAGE" install > install.out 2>&1 || { tail -n 40 install.out >&2; echo "build.sh: install failed" >&2; exit 5; }
CORE_DIR="$(find "$STAGE" -type f -name perl.h -path '*/CORE/*' | head -n 1)"
[ -n "$CORE_DIR" ] || { echo "build.sh: no CORE/perl.h in the install for azci-wasi.h" >&2; exit 5; }
CORE_DIR="$(dirname "$CORE_DIR")"
# installperl copies every *.h of the source root into CORE/, azci-wasi.h too (it sits there since configure)
cmp -s azci-wasi.h "$CORE_DIR/azci-wasi.h" || { echo "build.sh: CORE/azci-wasi.h is missing or differs after the install" >&2; exit 5; }
BP="$(grep -rl --exclude='*.a' -F "$PWD" "$STAGE" 2>/dev/null | head -n 5 || true)"
[ -z "$BP" ] || echo "build.sh: WARNING the build path $PWD is in: $BP"
echo "build.sh: installed in $(( $(date +%s) - t0 )) s"
OUT="$(find "$STAGE" -type f -name 'perl*' -path '*/bin/*' | sort | head -n 1)"
[ -n "$OUT" ] && [ -s "$OUT" ] || { echo "build.sh: the install holds no perl program under bin/" >&2; exit 6; }
echo "build.sh: output $OUT"
