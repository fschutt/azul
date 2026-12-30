#!/usr/bin/env bash
# Builds the programs of the mesh bed on a build host, in the slot `mesh`: bash build.sh FULLSHA [azproxy|azci|all|test]
# Out: ~/warm/mesh/out/SHA10/: azproxy (static, the program of a server), azproxy-owner (glibc, with `install`; also the server that the
# clock test starts, because a static program takes no preloaded clock), azrun, azci (static) and azci-glibc (for the
# clock test); both hold the public release key of the repository. The musl headers are the ones of the package musl-dev, installed or unpacked.
set -euo pipefail
export LC_ALL=C   # `[0-9]` below is the ten digits only; in en_US.UTF-8 bash takes the digits of other writings too
SHA=${1:?full commit id}; WHAT=${2:-all}
[[ $SHA =~ ^[0-9a-f]{40}$ ]] || { echo "not a full commit id: $SHA"; exit 2; }
W=$HOME/warm/mesh; SRC=$W/src; OUT=$W/out/${SHA:0:10}; T=x86_64-unknown-linux-musl
mkdir -p "$W" "$OUT"
export PATH=$HOME/.cargo/bin:$PATH RUSTUP_TOOLCHAIN=1.100.1 RUSTUP_AUTO_INSTALL=0 CARGO_INCREMENTAL=0 CARGO_TERM_COLOR=never
export CARGO_TARGET_DIR=$W/target CARGO_PROFILE_RELEASE_DEBUG=false CARGO_PROFILE_RELEASE_STRIP=symbols GIT_TERMINAL_PROMPT=0
exec 9> "$HOME/warm/mesh.lock"; flock -w 7200 9 || { echo "the slot mesh is busy"; exit 1; }
[ "$(df --output=avail -BG "$HOME" | tail -1 | tr -dc 0-9)" -ge 20 ] || { echo "less than 20 GB free"; exit 1; }
[ -d "$SRC/.git" ] || { git init -q "$SRC"; git -C "$SRC" remote add origin https://github.com/fschutt/azul; }
timeout 900 git -C "$SRC" fetch -q --depth 3 origin "$SHA"
git -C "$SRC" checkout -q -f --detach "$SHA"
cd "$SRC"
C() { nice -n 19 cargo "$@" --locked -j "${JOBS:-5}" 9>&- < /dev/null; }
# gcc as a compiler for musl: the headers of musl in place of the ones of glibc. rustc links with its own musl.
for MUSL in /usr/include/x86_64-linux-musl "$HOME/warm/azci-release/musl-x86_64/usr/include/x86_64-linux-musl" none; do [ -f "$MUSL/stdio.h" ] && break; done
[ "$MUSL" != none ] || { echo "no musl headers: the package musl-dev is missing"; exit 1; }
cat > "$W/musl-cc" <<CC
#!/bin/sh
exec gcc -nostdinc -isystem $MUSL -isystem $(gcc -print-file-name=include) -U_FORTIFY_SOURCE "\$@"
CC
chmod 755 "$W/musl-cc"
export CC_x86_64_unknown_linux_musl=$W/musl-cc
if [ "$WHAT" = test ]; then # the tests of the two crates that the bed changes
  export CARGO_PROFILE_DEV_DEBUG=0; bad=0
  C test -p azlin-azproxy -p azlin-sdt --lib --no-fail-fast || bad=1
  C test -p azlin-azproxy --lib --no-default-features --features server --no-fail-fast || bad=1
  C test -p azlin-azci --lib --no-default-features --features metrics-db,mesh,test-hooks --no-fail-fast || bad=1
  echo "TESTED $SHA $([ $bad = 0 ] && echo green || echo RED)"; exit $bad
fi
put() { cp -f "$1" "$OUT/$2.part" && mv -f "$OUT/$2.part" "$OUT/$2"; }
if [ "$WHAT" != azci ]; then
  export CARGO_PROFILE_RELEASE_PANIC=unwind # as the programs for servers are built (libs/azproxy/build-servers.sh)
  C build --release -p azlin-azproxy --bin azproxy
  put "$CARGO_TARGET_DIR/release/azproxy" azproxy-owner
  C build --release --target $T -p azlin-azproxy --no-default-features --features server --bin azproxy
  put "$CARGO_TARGET_DIR/$T/release/azproxy" azproxy
  C build --release --target $T -p azlin-azrun --bins
  put "$CARGO_TARGET_DIR/$T/release/azrun" azrun
fi
if [ "$WHAT" != azproxy ]; then
  # the public release key, as in a release: the nodes take the signed tools of tools.azlin.io with it
  AZCI_RELEASE_PUBLIC_KEY=$(cat scripts/release_custody/release_public_key_suite3.hex); AZCI_COMMIT=$SHA; export AZCI_RELEASE_PUBLIC_KEY AZCI_COMMIT
  C build --profile azci-node --target $T -p azlin-azci --no-default-features --features metrics-db,mesh
  put "$CARGO_TARGET_DIR/$T/azci-node/azci" azci
  C build --profile azci-node -p azlin-azci --no-default-features --features metrics-db,mesh
  put "$CARGO_TARGET_DIR/azci-node/azci" azci-glibc
fi
(cd "$OUT" && sha256sum -- *) | tee "$OUT.sha256"
echo "BUILT $SHA $WHAT"
