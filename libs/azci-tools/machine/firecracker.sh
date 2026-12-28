#!/bin/bash
# Builds Firecracker 1.19.0, the program that makes a virtual machine for a job (libs/azci/src/vm.rs), from its sources:
#   firecracker.sh x86_64|aarch64 NEWFOLDER [JOBS]
# NEWFOLDER gets the sources, the build, and in `out` the program `firecracker` with its licence texts. On an x86-64 Linux, for both processors. The same
# bytes come out in any folder, with the compilers that are written down in ../install/SERVER-FILES.md; `out/made-with.txt` names those of this run.
# Needs: git, curl, gcc, make, clang (its library reads the kernel's headers), rustup with the toolchain below, and for aarch64 aarch64-linux-gnu-gcc.
set -euo pipefail
[ $# -ge 2 ] || { echo "firecracker.sh x86_64|aarch64 NEWFOLDER [JOBS]" >&2; exit 2; }
kind="$1" work="$2" jobs="${3:-3}"
version=v1.19.0
commit=2877ca690fcb45557ec9322bd5cca36a5883d941
tree=ae2908c27423ea7bbec307bd7a37b7d78e916842
lock=93e8957320dc18a2322bcbf53cfa0cbe254146f5d3526be2c0fa8af7799f160a
toolchain=1.100.1
# only its headers go into the program: the C library itself is the one of the Rust toolchain
musl=musl-1.2.6 musl_sum=d585fd3b613c66151fc3249e8ed44f77020cb5e6c1e635a616d3f9f82460512a
# turns the list of allowed calls in the tree into the filter that is built into the program; it runs in the build only
seccomp=libseccomp-2.6.2 seccomp_sum=6b845d352c6d7887d8d134c43d86850d40f5dcee11ad1675c18197ae4d869d42
[ "$(uname -sm)" = "Linux x86_64" ] || { echo "this build runs on an x86-64 Linux" >&2; exit 1; }
case "$kind" in
  x86_64) cross="" headers=/usr/include/x86_64-linux-gnu ;;
  aarch64) cross=aarch64-linux-gnu- headers=/usr/aarch64-linux-gnu/include ;;
  *) echo "x86_64 or aarch64" >&2; exit 2 ;;
esac
is() { # FILE SHA256
  local got; got=$(sha256sum "$1")
  [ "${got%% *}" = "$2" ] || { echo "$1 is not the file that is written down here (SHA-256 $2)" >&2; exit 1; }
}
mkdir "$work"
work="$(cd "$work" && pwd)"
mkdir "$work/get" "$work/tools" "$work/out" "$work/cargo"
export LC_ALL=C.UTF-8 TZ=UTC SOURCE_DATE_EPOCH=0

git -c advice.detachedHead=false clone --quiet --depth 1 --branch "$version" https://github.com/firecracker-microvm/firecracker "$work/tree"
[ "$(git -C "$work/tree" rev-parse HEAD)" = "$commit" ] || { echo "the tag $version is not commit $commit" >&2; exit 1; }
[ "$(git -C "$work/tree" rev-parse 'HEAD^{tree}')" = "$tree" ] || { echo "the commit has not the tree $tree" >&2; exit 1; }
is "$work/tree/Cargo.lock" "$lock"
curl -fsSL --retry 5 -o "$work/get/$musl.tar.gz" "https://musl.libc.org/releases/$musl.tar.gz"
is "$work/get/$musl.tar.gz" "$musl_sum"
curl -fsSL --retry 5 -o "$work/get/$seccomp.tar.gz" "https://github.com/seccomp/libseccomp/releases/download/v${seccomp#*-}/$seccomp.tar.gz"
is "$work/get/$seccomp.tar.gz" "$seccomp_sum"
tar -xzf "$work/get/$musl.tar.gz" -C "$work/get"
tar -xzf "$work/get/$seccomp.tar.gz" -C "$work/get"

cd "$work/get/$musl"
./configure --prefix="$work/tools/musl" --target="$kind-linux-musl" --disable-shared --enable-wrapper=gcc CROSS_COMPILE="$cross" CC="${cross}gcc" > "$work/musl.log" 2>&1
make -j"$jobs" >> "$work/musl.log" 2>&1
make install >> "$work/musl.log" 2>&1
[ -x "$work/tools/musl/bin/musl-gcc" ] || { echo "no musl-gcc was made, see $work/musl.log" >&2; exit 1; }
for name in linux asm-generic; do ln -s "$([ -d "$headers/$name" ] && echo "$headers/$name" || echo "/usr/include/$name")" "$work/tools/musl/include/$name"; done
ln -s "$headers/asm" "$work/tools/musl/include/asm"
cd "$work/get/$seccomp"
./configure --prefix="$work/tools/seccomp" --enable-static=yes --enable-shared=no > "$work/seccomp.log" 2>&1
make -j"$jobs" >> "$work/seccomp.log" 2>&1
make install >> "$work/seccomp.log" 2>&1

cd "$work/tree"
target="$kind-unknown-linux-musl"
under="${target//-/_}" upper="$(echo "${target//-/_}" | tr a-z A-Z)"
[ -f "resources/seccomp/$target.json" ] || { echo "no list of allowed calls for $target in the tree" >&2; exit 1; }
map="-ffile-prefix-map=$work/tree=/firecracker -ffile-prefix-map=$work/cargo=/cargo -ffile-prefix-map=$work/tools=/tools"
export CARGO_HOME="$work/cargo" CARGO_INCREMENTAL=0
export "CC_$under=$work/tools/musl/bin/musl-gcc" "AR_$under=${cross}ar" "CFLAGS_$under=$map"
export "CARGO_TARGET_${upper}_LINKER=${cross}gcc"
export "CARGO_TARGET_${upper}_RUSTFLAGS=--remap-path-prefix=$work/tree=/firecracker --remap-path-prefix=$work/cargo=/cargo"
export "BINDGEN_EXTRA_CLANG_ARGS_$under=--target=$kind-linux-musl -nostdlibinc -isystem $work/tools/musl/include"
# for the programs of the build itself: the crate asks for `-lseccomp`
export LIBRARY_PATH="$work/tools/seccomp/lib"
cargo "+$toolchain" fetch --locked --target "$target" > "$work/cargo.log" 2>&1 || { tail -30 "$work/cargo.log" >&2; exit 1; }
cargo "+$toolchain" build --frozen --release -j "$jobs" --target "$target" -p firecracker --bin firecracker >> "$work/cargo.log" 2>&1 || { tail -60 "$work/cargo.log" >&2; exit 1; }
[ -z "$(git status --porcelain --untracked-files=no)" ] || { echo "the build changed the sources" >&2; exit 1; }

"${cross}objcopy" --strip-debug "build/cargo_target/$target/release/firecracker" "$work/out/firecracker"
if "${cross}readelf" -lW "$work/out/firecracker" | grep -q INTERP; then echo "the program is not static" >&2; exit 1; fi
if grep -aqF "$work" "$work/out/firecracker"; then echo "the program names the folder it was built in" >&2; exit 1; fi
cp LICENSE NOTICE THIRD-PARTY "$work/out/"
# the crates that went in, each with the licence texts it brings
cargo "+$toolchain" tree --frozen --target "$target" -p firecracker -e normal --prefix none --format '{p}' | awk 'NF >= 2 && $3 !~ /^\(\// { sub(/^v/, "", $2); print $1 "-" $2 }' | LC_ALL=C sort -u > "$work/crates.txt"
while read -r crate; do
  found=("$work"/cargo/registry/src/*/"$crate")
  # a crate of Firecracker's authors that is taken from its repository, at the commit in Cargo.lock
  [ "$crate" != micro_http-0.1.0 ] || found=("$work"/cargo/git/checkouts/micro-http-*/*)
  [ -d "${found[0]}" ] || { echo "no sources of $crate" >&2; exit 1; }
  echo "==== $crate: $(sed -n 's/^license = "\(.*\)"$/\1/p' "${found[0]}/Cargo.toml" | head -1)"
  find "${found[0]}" -maxdepth 1 -type f \( -iname 'licen*' -o -iname 'copying*' -o -iname 'notice*' \) | LC_ALL=C sort | while read -r text; do cat "$text"; echo; done
done < "$work/crates.txt" > "$work/out/CRATES"
{
  echo "firecracker $version commit $commit tree $tree Cargo.lock $lock features none"
  echo "$musl $musl_sum"
  echo "$seccomp $seccomp_sum"
  rustc "+$toolchain" --version
  "${cross}gcc" --version | head -1
  "${cross}ld" --version | head -1
  clang --version | head -1
} > "$work/out/made-with.txt"
sha256sum "$work/out/firecracker"
