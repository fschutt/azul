#!/usr/bin/env bash
# linkers-wasm.sh: can a linker that is itself WebAssembly link native programs? mold and Wild are Rust linkers.
#   scripts/remote.sh run <branch> ubuntu-24.04 'STAGE=check bash libs/azci-tools/experiments/linkers-wasm.sh'
# STAGE=check   compile both linkers for wasm32-wasip1 with a native rustc 1.98.1 (the fast loop for finding what is missing)
# Only source and data of the two projects are fetched. Nothing of theirs is installed.
set -uo pipefail
STAGE="${STAGE:-check}"
T="${RUNNER_TEMP:-$HOME}/azci-linkers"
mkdir -p "$T/src" "$T/target" "$T/log"
MOLD_REV="${MOLD_REV:-84882dcf3a014be860bdbb0bacf01c02477f4825}"
WILD_REV="${WILD_REV:-f749e818824a057d71aad2f97a687b5d8801d627}"
export RUSTUP_TOOLCHAIN=1.98.1

fetch() { # <dir> <url> <rev>
  [ -d "$1/.git" ] && return 0
  mkdir -p "$1"
  (cd "$1" && git init -q && git remote add origin "$2" && git fetch -q --depth 1 origin "$3" && git checkout -q FETCH_HEAD)
}

rustup toolchain install 1.98.1 --profile minimal --no-self-update -t wasm32-wasip1 -t wasm32-wasip1-threads >/dev/null 2>&1
rustc +1.98.1 -vV | head -n 3
fetch "$T/src/mold" https://github.com/rui314/mold "$MOLD_REV"
fetch "$T/src/wild" https://github.com/wild-linker/wild "$WILD_REV"

# summarize <log>: the first error of each kind, with the file it is in
summarize() {
  local log="$1"
  echo "errors: $(grep -c '^error' "$log")  crates that failed: $(grep -c 'could not compile' "$log")"
  grep -E '^error' "$log" | sed -E 's/[0-9]+:[0-9]+:/N:N:/' | sort | uniq -c | sort -rn | head -n 40 | cut -c1-230
}

if [ "$STAGE" = "check" ]; then
  echo "=================== mold $MOLD_REV: cargo check --target wasm32-wasip1"
  cd "$T/src/mold"
  grep -n 'rust-version' Cargo.toml | head -n 2
  for tgt in wasm32-wasip1 wasm32-wasip1-threads; do
    CARGO_TARGET_DIR="$T/target/mold" cargo check --target "$tgt" --keep-going --message-format short -p mold \
      --no-default-features --features x86_64,arm64 >"$T/log/mold-check-$tgt.log" 2>&1
    echo "--- mold, target $tgt, exit $?"
    summarize "$T/log/mold-check-$tgt.log"
  done
  echo "=================== wild $WILD_REV: cargo check --target wasm32-wasip1"
  cd "$T/src/wild"
  grep -n 'rust-version' Cargo.toml | head -n 2
  for tgt in wasm32-wasip1 wasm32-wasip1-threads; do
    CARGO_TARGET_DIR="$T/target/wild" cargo check --target "$tgt" --keep-going --message-format short -p wild-linker \
      --no-default-features --ignore-rust-version >"$T/log/wild-check-$tgt.log" 2>&1
    echo "--- wild, target $tgt, exit $?"
    summarize "$T/log/wild-check-$tgt.log"
  done
fi

# STAGE=build   build Wild for wasm32-wasip1 (and -threads) with the native rustc 1.98.1, then link a C hello with it on the patched Wasmer
#   scripts/remote.sh run <branch> ubuntu-24.04 'STAGE=build WASMER_RUN=48919418008 bash libs/azci-tools/experiments/linkers-wasm.sh'
if [ "$STAGE" = "build" ]; then
  W=""
  if [ -n "${WASMER_RUN:-}" ] && gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/patched" >/dev/null 2>&1; then
    W="$(find "$T/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$W"
  fi
  unset GH_TOKEN GITHUB_TOKEN
  [ -n "$W" ] || { echo "no patched wasmer (WASMER_RUN)"; exit 1; }
  export WASMER_DIR="$T/wasmerhome"; mkdir -p "$WASMER_DIR"
  echo "engine: $("$W" --version)"
  cd "$T/src/wild"
  # a C program and the start files of the system glibc (static), made natively; only the link is done by Wild
  mkdir -p "$T/wl/sys" "$T/wl/out"
  printf '#include <stdio.h>\nint main(void){puts("hello from wild");return 0;}\n' > "$T/wl/hello.c"
  gcc -fcf-protection=none -fno-stack-protector -fno-pie -c -o "$T/wl/hello.o" "$T/wl/hello.c"
  for f in crt1.o crti.o crtn.o libc.a libm.a; do cp "$(gcc -print-file-name=$f)" "$T/wl/sys/"; done
  for f in crtbeginT.o crtend.o libgcc.a libgcc_eh.a; do cp "$(gcc -print-file-name=$f)" "$T/wl/sys/"; done
  ls "$T/wl/sys" | tr '\n' ' '; echo
  s=$SECONDS; ld -m elf_x86_64 -static -o "$T/wl/out/hello-ld" "$T/wl/sys/crt1.o" "$T/wl/sys/crti.o" "$T/wl/sys/crtbeginT.o" "$T/wl/hello.o" --start-group "$T/wl/sys/libc.a" "$T/wl/sys/libgcc.a" "$T/wl/sys/libgcc_eh.a" --end-group "$T/wl/sys/crtend.o" "$T/wl/sys/crtn.o" 2>&1 | head -n 3
  echo "RESULT | native ld | link C hello, static glibc | $("$T/wl/out/hello-ld" 2>&1 | head -n 1) | $((SECONDS - s)) s"
  for tgt in wasm32-wasip1 wasm32-wasip1-threads; do
    s=$SECONDS
    CARGO_TARGET_DIR="$T/target/wildb" cargo build --release --target "$tgt" --message-format short -p wild-linker --no-default-features --ignore-rust-version >"$T/log/wild-build-$tgt.log" 2>&1
    code=$?
    bin="$(find "$T/target/wildb/$tgt/release" -maxdepth 1 -name 'wild*.wasm' | head -n 1)"
    echo "RESULT | wild build for $tgt (native rustc 1.98.1) | $([ -n "$bin" ] && echo ok || echo FAIL) | exit $code, $((SECONDS - s)) s, $( [ -n "$bin" ] && stat -c %s "$bin" ) bytes"
    [ -n "$bin" ] || { tail -n 12 "$T/log/wild-build-$tgt.log" | cut -c1-300; continue; }
    out="$("$W" run --cranelift "$bin" -- --version 2>&1 | head -n 3 | tr '\n' ' ' | cut -c1-300)"
    echo "RESULT | wild.wasm $tgt | --version on the patched Wasmer | info | $out"
    for flags in "" "--threads=1"; do
      s=$SECONDS
      rm -f "$T/wl/out/hello-wild-$tgt" 2>/dev/null || true
      out="$("$W" run --cranelift --stack-size 33554432 "$bin" --volume "$T/wl:/wl" -- $flags -m elf_x86_64 -static -o /wl/out/hello-wild-$tgt /wl/sys/crt1.o /wl/sys/crti.o /wl/sys/crtbeginT.o /wl/hello.o --start-group /wl/sys/libc.a /wl/sys/libgcc.a /wl/sys/libgcc_eh.a --end-group /wl/sys/crtend.o /wl/sys/crtn.o 2>&1 | head -n 6 | tr '\n' ' ' | cut -c1-500)"
      f="$T/wl/out/hello-wild-$tgt"
      if [ -s "$f" ]; then chmod +x "$f"; echo "RESULT | wild.wasm $tgt $flags | link C hello (static glibc) | ok | $(file -b "$f" | cut -c1-100); $((SECONDS - s)) s; run: $(timeout 20 "$f" 2>&1 | head -n 1)"
      else echo "RESULT | wild.wasm $tgt $flags | link C hello (static glibc) | FAIL | $out"; fi
    done
  done
fi
