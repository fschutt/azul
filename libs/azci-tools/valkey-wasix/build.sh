#!/usr/bin/env bash
# valkey-wasix/build.sh: valkey-server 9.2.1 as a WASIX program, run by ingest.sh (row "wasix-valkey", kind build_c) in the unpacked
# release (the tag archive of valkey-io/valkey), after the row's patches. The row takes src/valkey-server. Ticket VALKEYWASM9 built it
# the same way: PING, SET/GET, INCR x1000 and EVAL "return 1+1" 0 under Wasmer with --net, the native valkey-cli as client.
# What WASIX needs here (WASIX_LEARNINGS, Valkey):
#   - a compiler wrapper: wasixcc refuses -fPIC without wasm exceptions; Wasm has no common symbols, so VALKEYMODULE_ATTR_COMMON is
#     empty and every file but modules/lua/engine_lua.c (the one definition) declares the module API pointers extern; HAVE_EPOLL=1,
#     because config.h sets it only for __linux__ and the select backend refuses the default maxclients;
#   - flock: wasix-libc declares it and has no body; a stub that returns 0 is linked. It locks NOTHING: flock is a no-op until the
#     azlin wasix-libc series with patch 0009 is the pinned sysroot (one server per nodes.conf);
#   - OPTIMIZATION=-O2: with -O3 the Makefile adds -flto=auto -ffat-lto-objects, which clang for wasm32 rejects; MALLOC=libc (no jemalloc).
# The same bytes from any build folder: no debug info, __FILE__ relative to the source, SOURCE_DATE_EPOCH for the build id of
# mkreleasehdr.sh, and no git repository above the source (its sha and dirty count are 00000000 and 0).
set -euo pipefail
export WASIXCC_WASM_EXCEPTIONS=no
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1764633600}"
ROOT="$PWD"
export GIT_CEILING_DIRECTORIES="$(dirname "$ROOT")"
T="$ROOT/_azci"
mkdir -p "$T"
printf '%s\n' '/* valkey-wasix: wasix-libc declares flock but has no body; this stub holds no lock (one server per file in the engine) */' \
  '#include <sys/file.h>' 'int flock(int fd, int op) { (void)fd; (void)op; return 0; }' > "$T/flock_stub.c"
wasixcc -O2 -g0 -pthread -c "$T/flock_stub.c" -o "$T/flock_stub.o"
cat > "$T/wcc" << WRAP
#!/usr/bin/env bash
# wasixcc for Valkey: no -fPIC, no common symbols, epoll, the flock stub at every link, no debug info, paths relative to the source
a=(); src=""; for x in "\$@"; do case "\$x" in -fPIC|-fpic) ;; *) a+=("\$x");; esac; case "\$x" in *.c) src=\$x;; esac; done
a+=("-DVALKEYMODULE_ATTR_COMMON=" "-DHAVE_EPOLL=1" "-g0" "-ffile-prefix-map=$ROOT=.")
case "\$src" in *engine_lua.c) ;; *) a+=("-DVALKEYMODULE_API=extern");; esac
link=1; for x in "\${a[@]}"; do case "\$x" in -c|-E|-M|-MM) link=0;; esac; done
[ \$link -eq 1 ] && [ -n "\$src\$(printf '%s ' "\${a[@]}" | grep -o -- '-o [^ ]*')" ] && a+=("$T/flock_stub.o")
exec wasixcc "\${a[@]}"
WRAP
chmod +x "$T/wcc"
make -j"${AZCI_JOBS:-2}" CC="$T/wcc" AR=wasixar RANLIB=wasixranlib OPTIMIZATION=-O2 DEBUG= MALLOC=libc BUILD_TLS=no USE_SYSTEMD=no \
  CFLAGS="-pthread -D_WASI_EMULATED_SIGNAL -D_WASI_EMULATED_PROCESS_CLOCKS -D_WASI_EMULATED_MMAN" LDFLAGS="-pthread" valkey-server
head -c 4 src/valkey-server | od -An -c | grep -q 'a   s   m' || { echo "valkey-wasix: src/valkey-server is not a wasm module" >&2; exit 1; }
echo "valkey-wasix/build.sh: output $ROOT/src/valkey-server"
