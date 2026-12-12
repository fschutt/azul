#!/usr/bin/env bash
# rust-tools-wasix.sh: Rust replacements for the tools whose C originals do not build for
# WASIX (diff, cmp, patch, awk, make, git). Builds each one and uses it under Wasmer the way
# our CI and scripts use the original.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/rust-tools-wasix.sh'
# ONLY="uu-awk gix" builds just those.
set -uo pipefail
REPO="$PWD"
T="$REPO/azci-out/rust-tools"
# The sources live outside our repository: inside it, cargo takes them for members of our
# workspace and reads our cargo settings.
SRC="${RUNNER_TEMP:-$HOME}/azci-rust-tools"
mkdir -p "$SRC" "$T/bin" "$T/wasmer" "$T/wasixcc/dl" "$T/wasixcc/bin" "$T/work"
export GITHUB_TOKEN="${GH_TOKEN:-}" # cargo-wasix and wasixccenv ask the GitHub API
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$1" "$2"; }

sudo apt-get install -y -qq lld >/dev/null
get "$T/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
tar -xzf "$T/wasmer.tar.gz" -C "$T/wasmer"
export WASMER_DIR="$T/wasmer" PATH="$T/wasmer/bin:$PATH"
command -v cargo-wasix >/dev/null || cargo install cargo-wasix --version 0.1.34 --locked >"$T/setup.log" 2>&1 || echo "no cargo-wasix"
cargo wasix download-toolchain "v2026-09-18.1+rust-1.97" >>"$T/setup.log" 2>&1 || echo "no WASIX toolchain"
get "$T/wasixcc.tar.gz" https://github.com/wasix-org/wasixcc/releases/download/v0.4.7/wasixcc-x86_64-unknown-linux-gnu.tar.gz
echo "d39db81b6b76d9567e0f61955f390b8586d932ab683816989e23305f27099c2f  $T/wasixcc.tar.gz" | sha256sum -c - || exit 1
tar -xzf "$T/wasixcc.tar.gz" -C "$T/wasixcc/dl"
"$(find "$T/wasixcc/dl" -type f -name wasixccenv | head -n 1)" install-executables "$T/wasixcc/bin" >/dev/null
"$T/wasixcc/bin/wasixccenv" download-all >>"$T/setup.log" 2>&1 || echo "wasixccenv download-all failed"
unset GITHUB_TOKEN GH_TOKEN # the projects' build scripts do not get the token

# uutils awk links the C library setjmp, which rustc does not look for in the WASIX sysroot.
# A folder with only that file, so nothing else of the sysroot is picked up.
mkdir -p "$T/setjmp"
found="$(find "$HOME" "$T/wasixcc" -name libsetjmp.a 2>/dev/null)"
echo "libsetjmp.a: $(tr '\n' ' ' <<<"$found" | cut -c1-600)"
sj="$(grep -m1 '/sysroot/' <<<"$found" || head -n 1 <<<"$found")"
[ -n "$sj" ] && cp "$sj" "$T/setjmp/"

# checkout <folder> <github repo> <commit>
checkout() {
  [ -d "$1" ] || { git clone -q --filter=blob:none "https://github.com/$2" "$1" && git -C "$1" checkout -q "$3"; }
}

# build <name> <github repo> <commit> <binaries, space separated> <cargo arguments...>
# Three ways, until one works: `cargo wasix` (the WASIX registry has patched crates), the
# same without the project's lock file (so it may pick those patched versions), then plain
# cargo with the WASIX rustc and the lock file.
build() {
  local name="$1" repo="$2" rev="$3" bins="$4" src plain b f how=""
  shift 4
  [ -z "${ONLY:-}" ] || [[ " $ONLY " == *" $name "* ]] || return 1
  # one checkout per way of building: cargo wasix changes the lock file and the cargo settings
  src="$SRC/wasix/${repo#*/}"
  plain="$SRC/plain/${repo#*/}"
  checkout "$src" "$repo" "$rev" && checkout "$plain" "$repo" "$rev" || { echo "RESULT | $name | clone | FAIL"; return 1; }
  export CARGO_TARGET_DIR="$REPO/target/rust-tools/$name"
  if (cd "$src" && git checkout -q . && RUSTFLAGS="-L $T/setjmp" cargo wasix build --release "$@") >"$T/$name.log" 2>&1; then
    how="cargo wasix"
  elif echo "note | $name | cargo wasix failed: $(grep -m1 -E '^error' "$T/$name.log" | cut -c1-200)" &&
    (cd "$src" && git checkout -q . && mv -f Cargo.lock Cargo.lock.upstream && RUSTFLAGS="-L $T/setjmp" cargo wasix build --release "$@") >"$T/$name-nolock.log" 2>&1; then
    how="cargo wasix without the lock file"
  else
    echo "note | $name | without the lock file: $(grep -m1 -E '^error' "$T/$name-nolock.log" | cut -c1-200)"
    grep -E '^error' -A6 "$T/$name-nolock.log" | head -n 24 | cut -c1-220
    if (cd "$plain" && RUSTC_BOOTSTRAP=1 RUSTC="$(rustup which --toolchain wasix rustc)" \
      CC_wasm32_wasmer_wasi="$T/wasixcc/bin/wasixcc" AR_wasm32_wasmer_wasi="$T/wasixcc/bin/wasixar" \
      CARGO_TARGET_WASM32_WASMER_WASI_RUSTFLAGS="--cfg target_env=\"p1\" -Aexplicit_builtin_cfgs_in_flags -L $T/setjmp" \
      cargo build --release --target wasm32-wasmer-wasi "$@") >"$T/$name-plain.log" 2>&1; then
      how="plain cargo with the WASIX rustc"
    else
      echo "RESULT | $name | build | FAIL"
      grep -E '^error' -A9 "$T/$name-plain.log" | head -n 36 | cut -c1-220
      grep -E 'could not compile' "$T/$name-plain.log" | head -n 4
      return 1
    fi
  fi
  for b in $bins; do
    f="$(find "$CARGO_TARGET_DIR" -path '*/release/*' -name "$b.wasm" ! -path '*/deps/*' | head -n 1)"
    [ -n "$f" ] || f="$(find "$CARGO_TARGET_DIR" -path '*/release/*' -name "$b*.wasm" ! -name '*.rustc.wasm' | head -n 1)"
    if [ -n "$f" ]; then
      cp "$f" "$T/bin/$name-$b.wasm"
      echo "RESULT | $name | build $b ($how) | ok | $(stat -c %s "$f") bytes"
    else
      echo "RESULT | $name | build $b | FAIL | no $b.wasm"
    fi
  done
}

# w <module> args...: runs it in /work. EXTRA holds more wasmer flags.
w() {
  local m="$T/bin/$1.wasm"
  shift
  timeout 120 wasmer run $m --volume "$T/work:/work" --cwd /work ${EXTRA:-} -- "$@"
}
# use <tool> <what> <expected exit> <expected text, may be empty> command...
use() {
  local tool="$1" what="$2" want="$3" text="$4" out code
  shift 4
  out="$("$@" 2>&1)"
  code=$?
  if [ $code -eq "$want" ] && grep -qF -- "$text" <<<"$out"; then
    echo "RESULT | $tool | $what | ok"
  else
    echo "RESULT | $tool | $what | FAIL | exit $code, wanted $want: $(head -n 3 <<<"$out" | tr '\n' ' ' | cut -c1-220)"
  fi
}
fresh() {
  cd "$T/work" || exit 1
  printf 'one\ntwo\nthree\n' >a.txt
  printf 'one\n2\nthree\n' >b.txt
  mkdir -p d1 d2 && cp a.txt d1/f && cp b.txt d2/f
  printf -- '--- a/a.txt\n+++ b/a.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+2\n three\n' >x.patch
  printf 'x\t1\ny\t2\nrustc\t2048\n' >t.tsv
  cd "$REPO" || exit 1
}
fresh

echo "=================== uutils diffutils (diff, cmp)"
build diffutils uutils/diffutils 74864b785f761eb8d99c4e14fafd227dcb08424a diffutils &&
  {
    d=diffutils-diffutils
    use uu-diff "diff -u" 1 "+2" w $d diff -u a.txt b.txt
    use uu-diff "diff -q" 1 "differ" w $d diff -q a.txt b.txt
    use uu-diff "diff, same files" 0 "" w $d diff a.txt a.txt
    use uu-diff "diff -r (two folders)" 1 "2" w $d diff -r d1 d2
    use uu-cmp "cmp -s, same" 0 "" w $d cmp -s a.txt a.txt
    use uu-cmp "cmp -s, different" 1 "" w $d cmp -s a.txt b.txt
  }

echo "=================== posixutils-rs"
P="rustcoreutils/posixutils-rs ed241d2f4e63646a12e1903a644775780a135503"
build posix-text $P "patch diff sed" -p posixutils-text --bin patch --bin diff --bin sed
build posix-file $P "cmp" -p posixutils-file --bin cmp
build posix-awk $P "awk" -p posixutils-awk
build posix-make $P "make" -p posixutils-make

awk_uses() { # awk_uses <label> <module>
  use "$1" "-F tab -v, exit code from END" 0 "" w "$2" -F '\t' -v c=y '$1 == c { f = 1 } END { exit !f }' t.tsv
  use "$1" "-F tab -v, print a field" 0 "2" w "$2" -F '\t' -v n=y '$1 == n { print $2 }' t.tsv
  use "$1" "NR==2 print \$NF" 0 "2" w "$2" 'NR==2{print $NF}' t.tsv
  use "$1" "sum, int(), concatenation" 0 "2 MB" w "$2" '/rustc/ {s+=$2} END {print int(s/1024) " MB"}' t.tsv
  use "$1" "printf" 0 "mem x/1" w "$2" 'NR==1{printf "mem %s/%s", $1, $2}' t.tsv
  use "$1" "/regex/ then exit" 0 "1" w "$2" '/^x/{print $2; exit}' t.tsv
}
[ -f "$T/bin/posix-awk-awk.wasm" ] && awk_uses posix-awk posix-awk-awk
if [ -f "$T/bin/posix-text-patch.wasm" ]; then
  fresh
  use posix-patch "patch -p1 -i file" 0 "" w posix-text-patch -p1 -i x.patch
  use posix-patch "  the file changed" 0 "2" cat "$T/work/a.txt"
  use posix-patch "patch -R -p1 -i file" 0 "" w posix-text-patch -R -p1 -i x.patch
  use posix-patch "  the file is back" 0 "two" cat "$T/work/a.txt"
  fresh
  use posix-patch "patch -p1 < file" 0 "" bash -c "cd '$T/work' && timeout 120 wasmer run '$T/bin/posix-text-patch.wasm' --volume '$T/work:/work' --cwd /work -- -p1 <x.patch"
fi
if [ -f "$T/bin/posix-text-diff.wasm" ]; then
  fresh
  use posix-diff "diff -u" 1 "+2" w posix-text-diff -u a.txt b.txt
  use posix-diff "diff -q" 1 "" w posix-text-diff -q a.txt b.txt
  use posix-diff "diff -r (two folders)" 1 "2" w posix-text-diff -r d1 d2
fi
[ -f "$T/bin/posix-text-sed.wasm" ] && use posix-sed "sed s///" 0 "TWO" w posix-text-sed 's/two/TWO/' a.txt
[ -f "$T/bin/posix-file-cmp.wasm" ] && use posix-cmp "cmp -s, different" 1 "" w posix-file-cmp -s a.txt b.txt

echo "=================== uutils awk"
build uu-awk uutils/awk 86cdab4507543ca0425c1435d4baf451e0504624 "awk"
[ -f "$T/bin/uu-awk-awk.wasm" ] || { f="$(find "$REPO/target/rust-tools/uu-awk" -path '*/release/*' -name '*.wasm' ! -path '*/deps/*' ! -name '*.rustc.wasm' 2>/dev/null | head -n 1)"; [ -n "$f" ] && cp "$f" "$T/bin/uu-awk-awk.wasm" && echo "note | uu-awk | the binary is $(basename "$f")"; }
[ -f "$T/bin/uu-awk-awk.wasm" ] && awk_uses uu-awk uu-awk-awk

echo "=================== make"
if [ -f "$T/bin/posix-make-make.wasm" ]; then
  # make runs its recipes with sh, which comes from the WASIX bash and coreutils packages.
  for p in bash coreutils; do
    get "$T/$p.webc" "$(python3 -c 'import json,sys; print(next(t["url"] for t in json.load(open("libs/azci-tools/tools.json"))["tools"] if t["name"] == sys.argv[1]))' $p)"
  done
  EXTRA="--use $T/bash.webc --use $T/coreutils.webc"
  printf 'GREETING = hello\nall: out.txt\nout.txt: in.txt\n\tcp in.txt out.txt\n\techo $(GREETING) from make\nin.txt:\n\techo input > in.txt\n' >"$T/work/Makefile.posix"
  use posix-make "a plain Makefile with recipes" 0 "hello from make" w posix-make-make -f Makefile.posix
  use posix-make "  the recipes made the file" 0 "input" cat "$T/work/out.txt"
  # Our only Makefile: the one azul-doc writes for the Fortran binding. Its template with two
  # modules, and echo as the Fortran compiler.
  python3 - "$T/work/Makefile" <<'PY'
import sys
s = open("doc/src/codegen/v2/lang_fortran/makefile.rs").read()
t = s.split('r#"', 1)[1].split('"#,', 1)[0]
t = t.replace("{objs}", "AZUL_OBJS := azul_a.o azul.o").replace("{rules}", "azul_a.o: azul_a.f90\nazul.o: azul.f90 azul_a.o\n")
open(sys.argv[1], "w").write(t.replace("{{", "{").replace("}}", "}"))
PY
  touch "$T/work/azul_a.f90" "$T/work/azul.f90"
  use posix-make "our Fortran Makefile: make -s -j4 azul.o" 0 "" w posix-make-make -s -j4 FC=echo azul.o
  EXTRA=""
fi

echo "=================== gitoxide"
for features in max-pure lean small; do
  build gix GitoxideLabs/gitoxide 2a18889fb1ec88afe66c5c50298bc2123083c451 "gix" --no-default-features --features "$features" --bin gix && { echo "note | gix | features: $features"; break; }
done
if [ -f "$T/bin/gix-gix.wasm" ]; then
  g="$T/work/repo"
  git init -q "$g" && (cd "$g" && git config user.name t && git config user.email t@example.com && echo one >f.txt && git add f.txt && git commit -qm first && echo two >>f.txt && git commit -qam second && echo three >>f.txt && echo new >untracked.txt)
  head_id="$(git -C "$g" rev-parse HEAD)"
  EXTRA="--cwd /work/repo"
  use gix "--version" 0 "gix" w gix-gix --version
  use gix "log (git log)" 0 "second" w gix-gix log
  use gix "rev resolve HEAD (git rev-parse)" 0 "${head_id:0:7}" w gix-gix revision resolve HEAD
  use gix "status (git status)" 0 "f.txt" w gix-gix status
  use gix "is-clean (git diff --quiet)" 1 "" w gix-gix is-clean
  use gix "index entries (git ls-files)" 0 "f.txt" w gix-gix index entries
  use gix "diff tree HEAD~1 HEAD (git diff)" 0 "f.txt" w gix-gix diff tree HEAD~1 HEAD
  use gix "cat HEAD:f.txt (git show)" 0 "two" w gix-gix cat HEAD:f.txt
  use gix "init (git init)" 0 "" w gix-gix init /work/new
  EXTRA=""
  use gix "clone, local folder" 0 "" w gix-gix clone /work/repo /work/copy
  EXTRA="--net --volume /etc/ssl/certs:/etc/ssl/certs --env SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt"
  use gix "clone over https" 0 "" w gix-gix clone https://github.com/octocat/Hello-World /work/hello
  use gix "  the clone has its file" 0 "Hello" cat "$T/work/hello/README"
  use gix "ls-remote over https (git ls-remote)" 0 "refs/heads" w gix-gix remote --name https://github.com/octocat/Hello-World refs
  EXTRA=""
  echo "--- gix commands"
  w gix-gix --help | sed -n '/Commands:/,/Options:/p' | cut -c1-120
fi
echo "=================== done"
