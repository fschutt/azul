#!/usr/bin/env bash
# valkey-wasix/build.sh: valkey-server 9.2.1 as a WASIX program, run by ingest.sh (row "wasix-valkey", kind build_c) in the unpacked
# release (the tag archive of valkey-io/valkey), after the row's patches. The row takes src/valkey-server. Ticket VALKEYWASM9 built it
# the same way: PING, SET/GET, INCR x1000 and EVAL "return 1+1" 0 under Wasmer with --net, the native valkey-cli as client.
# What WASIX needs here (WASIX_LEARNINGS, Valkey):
#   - a compiler wrapper: wasixcc refuses -fPIC without wasm exceptions; Wasm has no common symbols, so VALKEYMODULE_ATTR_COMMON is
#     empty and every file but modules/lua/engine_lua.c (the one definition) declares the module API pointers extern; HAVE_EPOLL=1,
#     because config.h sets it only for __linux__ and the select backend refuses the default maxclients;
#   - flock: the one of the libc (azlin9), a lock that the engine holds;
#   - OPTIMIZATION=-O2: with -O3 the Makefile adds -flto=auto -ffat-lto-objects, which clang for wasm32 rejects; MALLOC=libc (no jemalloc).
# The same bytes from any build folder: no debug info, __FILE__ relative to the source, SOURCE_DATE_EPOCH for the build id of
# mkreleasehdr.sh, and no git repository above the source (its sha and dirty count are 00000000 and 0).
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe valkey-wasix
needs wasixcc make
export WASIXCC_WASM_EXCEPTIONS=no
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1764633600}"
ROOT="$PWD"
export GIT_CEILING_DIRECTORIES="$(dirname "$ROOT")"
T="$ROOT/_azci"
mkdir -p "$T"
cat > "$T/wcc" << WRAP
#!/usr/bin/env bash
# wasixcc for Valkey: no -fPIC, no common symbols, epoll, no debug info, paths relative to the source
a=(); src=""; for x in "\$@"; do case "\$x" in -fPIC|-fpic) ;; *) a+=("\$x");; esac; case "\$x" in *.c) src=\$x;; esac; done
a+=("-DVALKEYMODULE_ATTR_COMMON=" "-DHAVE_EPOLL=1" "-g0" "-ffile-prefix-map=$ROOT=.")
case "\$src" in *engine_lua.c) ;; *) a+=("-DVALKEYMODULE_API=extern");; esac
exec wasixcc "\${a[@]}"
WRAP
chmod +x "$T/wcc"
run make make -j"$J" CC="$T/wcc" AR=wasixar RANLIB=wasixranlib OPTIMIZATION=-O2 DEBUG= MALLOC=libc BUILD_TLS=no USE_SYSTEMD=no \
  CFLAGS="-pthread -D_WASI_EMULATED_SIGNAL -D_WASI_EMULATED_PROCESS_CLOCKS -D_WASI_EMULATED_MMAN" LDFLAGS="-pthread" valkey-server
is_wasm src/valkey-server || stop "src/valkey-server is no WebAssembly file"
echo "valkey-wasix/build.sh: output $ROOT/src/valkey-server"
