#!/usr/bin/env bash
# build-community.sh OUT_DIR
#
# Builds the Community edition of Stalwart (AGPL-3.0, no enterprise code) for our store, on a Linux host of either processor without root, and puts
# the project's own CLI files beside it. README.md says why the project's own server file may not be in the store.
# It builds one version, the one that stands below. AzWorkspace installs the same one, and stalwart_approved_test.rs of azlin-workspace-core fails
# when the two differ or when that version has a known hole.
#   OUT_DIR/stalwart-server-ARCH-linux.tar.gz   stalwart, LICENSE, NOTICE (static musl; ARCH: x86_64, aarch64)
#   OUT_DIR/stalwart-tool-ARCH-linux.tar.xz     the CLI of the project as it is, its attested hash checked against TOOL_SHA below
#   OUT_DIR/stalwart-source.tar.xz              the source of the server build and of the CLI, the forks, and this script
#   OUT_DIR/built.txt                           versions, commits, and the SHA-256 and size of each file
# WORK (default ~/warm/stalwart-release) keeps the build between runs; JOBS (default 4) is cargo's -j.
set -euo pipefail
export LC_ALL=C.UTF-8 GIT_TERMINAL_PROMPT=0
die() { printf 'build-community.sh: %s\n' "$*" >&2; exit 2; }
[ $# -eq 1 ] || die "usage: build-community.sh OUT_DIR"
HOST="$(uname -m)"
case "$(uname -s)-$HOST" in Linux-x86_64 | Linux-aarch64) ;; *) die "the build host must be Linux on x86_64 or aarch64" ;; esac
[ ! -e "$1/built.txt" ] || die "$1 holds a build already: give a new folder"

# What is built, each with the whole commit of its tag: a tag can be moved.
VERSION=v1.4.0 COMMIT=8bfeff87acb50e58a4a101fc65802dee424736d6
CLI=v2.0.1 TOOL_COMMIT=d499065a1e71bbfcddca0dc73a4ccda5aa0e9916
TOOL_SHA_x86_64=c8d7a0525b1e4ecb15554e4abaac9cd4c675cb71e046f2b8884091ea958e3827
TOOL_SHA_aarch64=50ed6fb74fccd97d42d0c0c18921b9fc2b7ea87eb33f494d2a8263ac74d3d4f7
# the project's own list of features (Dockerfile.build) without `enterprise`
FEATURES="sqlite postgres mysql rocks foundationdb s3 redis keep azure nats exchange"
ZIG=0.17.0 ZIG_SHA=1cbe9df9f27e6b78d14ccbca43b6703a404ef79ef1c463de901d7f088d4e2026
[ "$HOST" = x86_64 ] || ZIG_SHA=9e8d11661d4ae3bd57702a3832781e23ad151dde5798e16a5ccd503f65234ff8

mkdir -p "$1"; OUT="$(cd "$1" && pwd)"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORK="${WORK:-$HOME/warm/stalwart-release}"; JOBS="${JOBS:-4}"
mkdir -p "$WORK/tools"
[ -d "$HOME/.cargo/bin" ] && PATH="$HOME/.cargo/bin:$PATH"
for tool in cargo rustup rustc git clang make curl python3 sha256sum readelf xz; do command -v "$tool" > /dev/null || die "$tool is not on this host"; done
[ "$(df --output=avail -BM "$WORK" | tail -1 | tr -dc 0-9)" -ge 30000 ] || die "the build needs 30 GB free"
exec 9> "$WORK/lock"; flock -n 9 || die "another build runs in $WORK"

checked() { # FILE SHA URL
  [ -f "$1" ] && echo "$2  $1" | sha256sum -c --quiet - 2> /dev/null && return 0
  # this script goes to everyone with the source, so it has the limits of fetch.sh here: an end after a minute without data, and after an hour
  curl -fsSL --proto '=https' --connect-timeout 30 --speed-limit 1000 --speed-time 60 --max-time 3600 --retry 3 -o "$1.part" "$3" < /dev/null || die "$3 did not come"
  echo "$2  $1.part" | sha256sum -c --quiet - || die "$3 is not the pinned file"
  mv "$1.part" "$1"
}
checked "$WORK/tools/zig.tar.xz" "$ZIG_SHA" "https://ziglang.org/download/$ZIG/zig-$HOST-linux-$ZIG.tar.xz"
[ -x "$WORK/tools/zig-$HOST-linux-$ZIG/zig" ] || tar -xJf "$WORK/tools/zig.tar.xz" -C "$WORK/tools"
ZIG_PROGRAM="$WORK/tools/zig-$HOST-linux-$ZIG/zig"
export ZIG_GLOBAL_CACHE_DIR="$WORK/zig-cache" ZIG_LOCAL_CACHE_DIR="$WORK/zig-cache"
export CARGO_INCREMENTAL=0 CARGO_TERM_COLOR=never
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS # flags of this computer would make another program
# Zig compiles the C and C++ parts and links the program, for both processors: it brings musl and a C++ library for each of them. rustc and the
# build scripts of the crates write their arguments for GCC, so a small program of ours stands before zig and puts them in zig's words. The
# project's own build does the same with cargo-zigbuild; of its rules these are the ones for Linux with musl.
zig_for() { # ARCH: writes the programs for it and sets the variables that cargo, cc and bindgen read
  local arch="$1" target="$1_unknown_linux_musl" word file path paths clang_args=-nostdinc
  for word in cc c++; do
    file="$WORK/tools/zig-$word-$arch"
    printf '#!/usr/bin/env bash\nset -euo pipefail\nzig=%q word=%q target=%q\n' "$ZIG_PROGRAM" "$word" "$arch-linux-musl" > "$file"
    cat >> "$file" << 'WRAPPER'
args=() drop_next=no
for arg in "$@"; do
  if [ "$drop_next" = yes ]; then drop_next=no; continue; fi
  case "$arg" in
    --target=*) ;; # Rust's name of the target; zig's own name is set below
    -target) drop_next=yes ;;
    */self-contained/*crt*.o | -lc) ;; # the musl that comes with Rust: zig links its own
    -lgcc_s) args+=(-lunwind) ;;
    # zig's linker does not know these
    -Wl,-O1 | -Wl,--no-undefined-version | -Wl,-znostart-stop-gc | -Wl,--fix-cortex-a53-843419 | -Wl,--no-rosegment | -Wl,-plugin-opt*) ;;
    -Wl,--undefined=*) args+=("-Wl,-u,${arg#*=}") ;;
    -Wl,/*) args+=("${arg#-Wl,}") ;; # a library that is linked whole: zig wants the plain path
    -Wp,-MD* | -Wp,-MMD* | -Wp,-MT*) args+=("$arg") ;;
    -Wp,*) ;;
    -march=armv*) # -march=armv8-a+crc+crypto is -mcpu=generic+crc+crypto for zig, and +noNAME is -NAME
      IFS=+ read -r -a parts <<< "${arg#-march=}"
      cpu=generic
      for part in "${parts[@]:1}"; do
        case "$part" in no?*) cpu+="-${part#no}" ;; *) cpu+="+$part" ;; esac
      done
      args+=("-mcpu=$cpu")
      case "+$arg+" in *+crypto+*) args+=(-Xassembler "$arg") ;; esac # the assembler wants the name of GCC
      ;;
    @*linker-arguments) echo "$0: the arguments came in a file, and this program does not read it" >&2; exit 1 ;;
    *) args+=("$arg") ;;
  esac
done
exec "$zig" "$word" -g -fno-sanitize=all -target "$target" "${args[@]}"
WRAPPER
    chmod 755 "$file"
  done
  for word in ar ranlib; do
    printf '#!/usr/bin/env bash\nexec %q %s "$@"\n' "$ZIG_PROGRAM" "$word" > "$WORK/tools/zig-$word"
    chmod 755 "$WORK/tools/zig-$word"
  done
  export "CC_$target=$WORK/tools/zig-cc-$arch" "CXX_$target=$WORK/tools/zig-c++-$arch" "AR_$target=$WORK/tools/zig-ar" "RANLIB_$target=$WORK/tools/zig-ranlib"
  export "CARGO_TARGET_${target^^}_LINKER=$WORK/tools/zig-cc-$arch"
  # bindgen reads the header of RocksDB with the libclang of this host: it gets the folders of zig and none of this host
  paths="$("$WORK/tools/zig-cc-$arch" -E -v -x c /dev/null -o /dev/null 2>&1 | sed -n '/search starts here:$/,/^End of search/s/^ //p')"
  [ -n "$paths" ] || die "zig does not say where its headers for $arch are"
  while IFS= read -r path; do
    path="$(realpath -e -- "$path")" # zig names a folder below the current one without the start, and bindgen runs in another folder
    clang_args+=" -isystem $(printf %q "$path")"
  done <<< "$paths"
  export "BINDGEN_EXTRA_CLANG_ARGS_$target=$clang_args"
}

fetch() { # DIR URL COMMIT TAG
  [ -d "$1/.git" ] || git init -q "$1"
  git -C "$1" fetch -q --depth 1 "$2" "refs/tags/$4" < /dev/null
  [ "$(git -C "$1" rev-parse 'FETCH_HEAD^{commit}')" = "$3" ] || die "$4 of $2 is not the pinned commit $3"
  git -C "$1" checkout -q -f --detach 'FETCH_HEAD^{commit}' && git -C "$1" clean -q -ffdx
}
SRC="$WORK/stalwart-$VERSION-community" TOOL="$WORK/stalwart-cli-$CLI"
fetch "$SRC" https://github.com/stalwartlabs/stalwart "$COMMIT" "$VERSION"
fetch "$TOOL" https://github.com/stalwartlabs/cli "$TOOL_COMMIT" "$CLI"
# the project's own script takes the code out that is only under its enterprise licence
python3 -I "$SRC/resources/scripts/ossify.py" "$SRC/crates" > "$WORK/ossify.txt"
# the schema of the enterprise edition has no licence of its own and nothing reads it any more: it does not go into our source archive
if grep -rq 'schema/schema\.json' "$SRC/crates"; then die "the code still reads the enterprise schema"; fi
rm -f "${SRC:?}/resources/schema/schema.json.gz" "${SRC:?}/resources/schema/schema.json.sha256"
left="$(grep -rlE 'SPDX-License-Identifier: *LicenseRef-SEL *$' "$SRC/crates" || true)"
[ -z "$left" ] || die "enterprise code is left: $left"
! grep -rlE 'SPDX-License-Identifier: *LicenseRef-SEL *$' "$TOOL/src" || die "the CLI holds enterprise code"

export CARGO_TARGET_DIR="$WORK/target"
rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl > /dev/null
machine_of() { od -An -tu2 -j18 -N2 "$1" | tr -d ' '; }
TODAY="$(date -u +%Y-%m-%d)"
for arch in x86_64 aarch64; do
  zig_for "$arch"
  (cd "$SRC" && nice -n 19 cargo build --locked --release -j "$JOBS" --target "$arch-unknown-linux-musl" -p stalwart --no-default-features --features "$FEATURES" < /dev/null 9>&-)
  file="$CARGO_TARGET_DIR/$arch-unknown-linux-musl/release/stalwart"
  want=62; [ "$arch" = x86_64 ] || want=183
  [ "$(machine_of "$file")" = "$want" ] || die "$file is not a program for $arch"
  parts="$(readelf -lW "$file")" || die "readelf cannot read $file"
  if grep -q INTERP <<< "$parts"; then die "$file is not static"; fi
  pack="$WORK/pack-$arch"; mkdir -p "$pack"
  install -m 755 "$file" "$pack/stalwart"
  install -m 644 "$SRC/LICENSES/AGPL-3.0-only.txt" "$pack/LICENSE"
  cat > "$pack/NOTICE" << NOTICE
Stalwart ${VERSION#v}, Community edition. Copyright (C) 2020 Stalwart Labs <hello@stalw.art>.
License: GNU Affero General Public License, version 3 only (the file LICENSE).

This file was built by Azlin on $TODAY from commit $COMMIT of
https://github.com/stalwartlabs/stalwart. Changed on that day: the parts that are only under the Stalwart Enterprise License
were taken out with the project's own script resources/scripts/ossify.py. Nothing else was changed.
Stalwart Labs did not make this build and does not support it.

The complete source of this build, at no charge: https://tools.azlin.io/install/stalwart/stalwart-source
NOTICE
  tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$(git -C "$SRC" log -1 --format=%ct)" -C "$pack" -cf - LICENSE NOTICE stalwart | gzip -n9 > "$OUT/stalwart-server-$arch-linux.tar.gz"
  sha="TOOL_SHA_$arch"
  checked "$OUT/stalwart-tool-$arch-linux.tar.xz" "${!sha}" "https://github.com/stalwartlabs/cli/releases/download/$CLI/stalwart-cli-$arch-unknown-linux-musl.tar.xz"
done
grep -qF "${VERSION#v}" <<< "$("$WORK/pack-$HOST/stalwart" --version)" || die "the build does not say ${VERSION#v}"

# the source: both trees, the forks at the commits of the lock file, and how it was built
offer="$WORK/stalwart-source"; mkdir -p "$offer/forks"
while read -r url commit; do
  name="$(basename "$url")"
  [ -d "$WORK/fork-$name/.git" ] || git init -q "$WORK/fork-$name"
  git -C "$WORK/fork-$name" fetch -q --depth 1 "$url" "$commit" < /dev/null
  git -C "$WORK/fork-$name" checkout -q -f --detach "$commit"
  git -C "$WORK/fork-$name" submodule -q update --init --recursive --depth 1 < /dev/null
  ln -sfn "$WORK/fork-$name" "$offer/forks/$name-$commit"
done < <(sed -n 's/^source = "git+\([^?"]*\)[^#]*#\([0-9a-f]*\)"$/\1 \2/p' "$SRC/Cargo.lock" | sort -u)
ln -sfn "$SRC" "$offer/stalwart"; ln -sfn "$TOOL" "$offer/stalwart-cli"
install -m 755 "${BASH_SOURCE[0]}" "$offer/build-community.sh"; install -m 644 "$HERE/README.md" "$offer/README.md"
tar --sort=name --owner=0 --group=0 --numeric-owner --exclude=.git -h -C "$WORK" -cf - stalwart-source | xz -T2 -6 > "$OUT/stalwart-source.tar.xz"
{
  echo "version $VERSION"; echo "commit $COMMIT"; echo "tool $CLI"
  for file in "$OUT"/stalwart-*; do echo "file $(basename "$file") $(sha256sum "$file" | cut -d' ' -f1) $(stat -c %s "$file")"; done
} > "$OUT/built.txt.part"
mv "$OUT/built.txt.part" "$OUT/built.txt"; cat "$OUT/built.txt"
