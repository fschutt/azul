#!/usr/bin/env bash
# wasix-rust.sh: shared by the experiments that build Rust programs for WASIX. Source it:
#   . libs/azci-tools/experiments/wasix-rust.sh; wx_setup <folder>
# wx_setup puts wasmer (our patched build of run $WASMER_RUN, else the stock release), cargo-wasix,
# the WASIX toolchain and wasixcc into <folder>, and sets W, SYSLIB and STUBS.
# wx_plain <src> <cargo args>   plain cargo with the WASIX rustc and the crates of crates.io
# wx_wasix <src> <cargo args>   cargo wasix: the crates of the WASIX registry (patched for WASIX
#                               but older), with the project's lock file dropped and the
#                               versions the project asks for lowered where the registry lacks them
# Both build outside of our repository, in a folder of their own (cargo wasix writes its
# registry into the cargo settings of the folder it runs in).

wx_get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$1" "$2"; }

wx_setup() {
  local S="$1" HERE
  HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
  WX_HERE="$HERE"
  mkdir -p "$S/wasixcc/dl" "$S/wasixcc/bin" "$S/wasmer" "$S/stubs"
  sudo apt-get install -y -qq lld >/dev/null
  if [ -n "${WASMER_RUN:-}" ] && gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$S/patched" >"$S/setup.log" 2>&1; then
    W="$(find "$S/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"
    chmod +x "$W"
    echo "wasmer: our patched build of run $WASMER_RUN"
  else
    wx_get "$S/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
    tar -xzf "$S/wasmer.tar.gz" -C "$S/wasmer"
    W="$S/wasmer/bin/wasmer"
    echo "wasmer: the stock release"
  fi
  export WASMER_DIR="$S/wasmer"
  PATH="$(dirname "$W"):$PATH"
  export PATH
  export GITHUB_TOKEN="${GH_TOKEN:-}" # cargo-wasix and wasixccenv ask the GitHub API
  command -v cargo-wasix >/dev/null || cargo install cargo-wasix --version 0.1.34 --locked >>"$S/setup.log" 2>&1 || echo "no cargo-wasix"
  cargo wasix download-toolchain "v2026-09-18.1+rust-1.97" >>"$S/setup.log" 2>&1 || echo "no WASIX toolchain"
  wx_get "$S/wasixcc.tar.gz" https://github.com/wasix-org/wasixcc/releases/download/v0.4.7/wasixcc-x86_64-unknown-linux-gnu.tar.gz
  echo "d39db81b6b76d9567e0f61955f390b8586d932ab683816989e23305f27099c2f  $S/wasixcc.tar.gz" | sha256sum -c - || return 1
  tar -xzf "$S/wasixcc.tar.gz" -C "$S/wasixcc/dl"
  "$(find "$S/wasixcc/dl" -type f -name wasixccenv | head -n 1)" install-executables "$S/wasixcc/bin" >/dev/null
  WX_ENV="$S/wasixcc/bin/wasixccenv"
  "$WX_ENV" download-all >>"$S/setup.log" 2>&1 || echo "wasixccenv download-all failed"
  unset GITHUB_TOKEN GH_TOKEN # the projects' build scripts do not get the token
  WX_CC="$S/wasixcc/bin/wasixcc"
  WX_AR="$S/wasixcc/bin/wasixar"
  SYSROOT="$("$WX_ENV" print-sysroot 2>/dev/null | tail -n 1)"
  echo "sysroot: $SYSROOT"
  # where the WASIX C library keeps its start files and libraries
  SYSLIB="$(dirname "$(find "$SYSROOT" -name libc.a 2>/dev/null | head -n 1)")"
  echo "libraries: $SYSLIB: $(ls "$SYSLIB" 2>/dev/null | tr '\n' ' ' | cut -c1-500)"
  echo "setjmp in the sysroot: $(find "$SYSROOT" -iname '*setjmp*' 2>/dev/null | head -n 8 | tr '\n' ' ')"
  # a project that links `setjmp` as a library: with WASIX the functions are in libc
  [ -f "$S/stubs/libsetjmp.a" ] || "$WX_AR" rc "$S/stubs/libsetjmp.a" 2>/dev/null
  STUBS="$S/stubs"
  export W SYSLIB STUBS SYSROOT WX_CC WX_AR WX_HERE
}

# wx_libc_fork <src>: the libc crate with the WASIX additions (signals, sockets) in place of the one of
# crates.io, in that project only. The fork is of version 0.2.186; it is labelled 0.2.999 so that
# every requirement of the project's crates is met.
wx_libc_fork() {
  local src="$1" fork="${WX_LIBC:-$STUBS/libc-wasix}"
  if [ ! -d "$fork" ]; then
    git clone -q --depth 1 --branch wasix-0.2.186 https://github.com/wasix-org/libc "$fork" || return 1
    sed -i 's/^version = "0\.2\.186[^"]*"/version = "0.2.999"/' "$fork/Cargo.toml"
  fi
  if grep -q '^\[patch.crates-io\]' "$src/Cargo.toml"; then
    sed -i "/^\[patch.crates-io\]/a libc = { path = \"$fork\" }" "$src/Cargo.toml"
  else
    printf '\n[patch.crates-io]\nlibc = { path = "%s" }\n' "$fork" >>"$src/Cargo.toml"
  fi
  # a lock file keeps the libc of crates.io (cargo says: "patch was not used"): move it to the fork
  (cd "$src" && cargo update -p libc 2>&1 | tail -n 3)
  true
}

# the cfg and flags of a plain build for the WASIX target
wx_plain() {
  local src="$1"
  shift
  (cd "$src" && RUSTC_BOOTSTRAP=1 RUSTC="$(rustup which --toolchain wasix rustc)" \
    CC_wasm32_wasmer_wasi="$WX_CC" AR_wasm32_wasmer_wasi="$WX_AR" \
    WASI_SYSROOT="$SYSROOT" \
    CARGO_TARGET_WASM32_WASMER_WASI_RUSTFLAGS="--cfg target_env=\"p1\" -Aexplicit_builtin_cfgs_in_flags -L $SYSLIB -L $STUBS ${WX_RUSTFLAGS:-}" \
    cargo "${WX_VERB:-build}" --release --target wasm32-wasmer-wasi "$@")
}

wx_wasix() {
  local src="$1" log="${WX_LOG:-/dev/stdout}" i
  shift
  [ -f "$src/Cargo.lock" ] && mv -f "$src/Cargo.lock" "$src/Cargo.lock.upstream"
  for i in $(seq 1 25); do
    if (cd "$src" && RUSTFLAGS="-L $SYSLIB -L $STUBS" WASI_SYSROOT="$SYSROOT" cargo wasix build --release "$@") >"$log" 2>&1; then
      return 0
    fi
    grep -q 'failed to select a version' "$log" || return 1
    python3 "$WX_HERE/wasix-relax.py" "$src" "$log" || return 1
  done
  return 1
}

# wx_locked <src> <log> <cargo args...>: cargo wasix with the lock file of the project (a project that
# is made for WASIX has one that resolves through the WASIX registry)
wx_locked() {
  local src="$1" log="$2"
  shift 2
  (cd "$src" && RUSTFLAGS="-L $SYSLIB -L $STUBS" WASI_SYSROOT="$SYSROOT" cargo wasix build --release --locked "$@") >"$log" 2>&1
}
