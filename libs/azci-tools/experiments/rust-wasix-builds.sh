#!/usr/bin/env bash
# rust-wasix-builds.sh: do the Rust replacements for our tools build for WASIX, and do they work?
# uutils coreutils, findutils, diffutils and awk, and gitoxide. Each is built by plain cargo with
# the WASIX rustc, and if that fails by cargo wasix (wasix-rust.sh). ONLY="coreutils gix" picks some.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/rust-wasix-builds.sh' \
#       --artifacts 'azci-out/rust/files/*.wasm'
set -uo pipefail
REPO="$PWD"
export WASMER_RUN="${WASMER_RUN:-48628373793}"
OUT="$REPO/azci-out/rust"
S="${RUNNER_TEMP:-$HOME}/azci-rust"
mkdir -p "$OUT/files" "$OUT/data/sub" "$S"
. "$REPO/libs/azci-tools/experiments/wasix-rust.sh"
echo "=================== setup"
wx_setup "$S" || exit 1
export CARGO_BUILD_JOBS=4

errors() { # errors <log> <lines>: the errors of a failed build, and its last lines
  grep -E '^(error|  -->|required by)' -A5 "$1" | head -n "$2" | cut -c1-200
  echo "--- the last lines of $(basename "$1")"
  tail -n 25 "$1" | cut -c1-200
}
# build <name> <github repo> <tag or commit> <binaries> <cargo args...>
build() {
  local name="$1" repo="$2" rev="$3" bins="$4" how="" b f src
  shift 4
  [ -z "${ONLY:-}" ] || [[ " $ONLY " == *" $name "* ]] || return 1
  echo "=================== $name ($repo $rev)"
  for src in plain fork wasix; do
    git clone -q --filter=blob:none "https://github.com/$repo" "$S/$name-$src" 2>/dev/null &&
      git -C "$S/$name-$src" checkout -q "$rev" 2>/dev/null || { echo "RESULT | $name | clone | FAIL"; return 1; }
    for t in rust-toolchain.toml rust-toolchain; do # use the WASIX rustc, not the project's pin
      [ -e "$S/$name-$src/$t" ] && mv -f "$S/$name-$src/$t" "$S/$name-$src/$t.off"
    done
  done
  export CARGO_TARGET_DIR="$REPO/target/rust/$name-plain"
  if [ -n "${LOCKED:-}" ]; then # a WASIX port of the project: its own lock file, cargo wasix
    export CARGO_TARGET_DIR="$REPO/target/rust/$name-locked"
    if wx_locked "$S/$name-plain" "$OUT/$name-locked.log" "$@"; then
      how="cargo wasix with the lock of the project"
    else
      echo "note | $name | cargo wasix with the lock of the project failed:"
      errors "$OUT/$name-locked.log" 40
      echo "RESULT | $name | build | FAIL"
      return 1
    fi
  elif wx_plain "$S/$name-plain" --keep-going "$@" >"$OUT/$name-plain.log" 2>&1; then
    how="plain cargo"
  else
    echo "note | $name | plain cargo failed:"
    errors "$OUT/$name-plain.log" 40
    export CARGO_TARGET_DIR="$REPO/target/rust/$name-fork"
    # again with the libc of the WASIX fork, which has signals and sockets
    if wx_libc_fork "$S/$name-fork" && wx_plain "$S/$name-fork" --keep-going "$@" >"$OUT/$name-fork.log" 2>&1; then
      how="plain cargo with the WASIX libc"
    else
      echo "note | $name | plain cargo with the WASIX libc failed too:"
      errors "$OUT/$name-fork.log" 40
      export CARGO_TARGET_DIR="$REPO/target/rust/$name-wasix"
      if WX_LOG="$OUT/$name-wasix.log" wx_wasix "$S/$name-wasix" "$@"; then
        how="cargo wasix"
      else
        echo "note | $name | cargo wasix failed too:"
        errors "$OUT/$name-wasix.log" 40
        echo "RESULT | $name | build | FAIL"
        return 1
      fi
    fi
  fi
  for b in $bins; do
    f="$(find "$CARGO_TARGET_DIR" -path '*/release/*' -name "$b.wasm" ! -path '*/deps/*' | head -n 1)"
    [ -n "$f" ] || f="$(find "$CARGO_TARGET_DIR" -path '*/release/*' -name "$b*.wasm" ! -name '*.rustc.wasm' ! -name '*.wasi.wasm' | head -n 1)"
    if [ -n "$f" ]; then
      cp "$f" "$OUT/files/$name-$b.wasm"
      echo "RESULT | $name | build $b ($how) | ok | $(stat -c %s "$f") bytes | sha256 $(sha256sum "$f" | cut -c1-64)"
    else
      echo "RESULT | $name | build $b | FAIL | no $b.wasm"
      return 1
    fi
  done
}

# check <label> <expected text> <module> <args...>: under wasmer, test data at /data
check() {
  local label="$1" expect="$2" module="$3" out code
  shift 3
  out="$(timeout 120 "$W" run "$OUT/files/$module.wasm" --volume "$OUT/data:/data" --cwd /data -- "$@" 2>&1)"
  code=$?
  if grep -qF -- "$expect" <<<"$out"; then
    echo "RESULT | $label | ok"
  else
    echo "RESULT | $label | FAIL | exit $code: $(head -n 3 <<<"$out" | tr '\n' ' ' | cut -c1-220)"
  fi
}
printf 'one\ntwo\n' >"$OUT/data/a.txt"
printf 'one\nthree\n' >"$OUT/data/b.txt"
printf 'hello' >"$OUT/data/sub/c.rs"
printf 'x\t1\ny\t2\nrustc\t2048\n' >"$OUT/data/t.tsv"

# the WASIX port of uutils coreutils 0.13.0 that is the package wasmer/coreutils 1.0.27 (its WASIX.md)
if LOCKED=1 build coreutils wasix-org/coreutils aaa0d6e50c7c84c8622d0a522334a419630c5987 coreutils --no-default-features --features feat_wasix --bin coreutils; then
  check "coreutils --version" "0.13.0" coreutils-coreutils --version
  "$W" run "$OUT/files/coreutils-coreutils.wasm" -- --list 2>/dev/null | tr '\n' ' ' | head -c 600; echo
  check "echo" "ok 42" coreutils-coreutils echo ok 42
  check "cat" "two" coreutils-coreutils cat a.txt
  check "sort -r" "two" coreutils-coreutils sort -r a.txt
  check "sha256sum" "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824" coreutils-coreutils sha256sum sub/c.rs
  check "ls" "a.txt" coreutils-coreutils ls /data
  check "cp" "" coreutils-coreutils cp a.txt copy.txt
  check "cat the copy" "two" coreutils-coreutils cat copy.txt
  check "wc -l" "2" coreutils-coreutils wc -l a.txt
  check "ln, hard link" "" coreutils-coreutils ln a.txt hard.txt
  check "mkdir -p, touch" "" coreutils-coreutils mkdir -p d/e/f
  check "date" "20" coreutils-coreutils date +%Y
  check "tr" "ONE" coreutils-coreutils tr a-z A-Z <<<"one"
  check "env FOO=bar env" "FOO=bar" coreutils-coreutils env FOO=bar env
  check "timeout" "" coreutils-coreutils timeout 5 true
fi
if build findutils uutils/findutils 0.11.0 "find xargs"; then
  check "find -name" "sub/c.rs" findutils-find /data -name '*.rs'
  check "find -type d" "/data/sub" findutils-find /data -type d
  check "xargs --version" "xargs" findutils-xargs --version
fi
if build diffutils uutils/diffutils v0.6.0 diffutils; then
  check "diff" "three" diffutils-diffutils diff a.txt b.txt
  check "cmp" "differ" diffutils-diffutils cmp a.txt b.txt
fi
# the project uses std::mem::DropGuard, which its own (newer) toolchain has and the WASIX one has as unstable
if WX_RUSTFLAGS="-Zcrate-attr=feature(drop_guard)" build awk uutils/awk 86cdab4507543ca0425c1435d4baf451e0504624 awk; then
  check "awk -F tab, print a field" "2" awk-awk -F '\t' -v n=y '$1 == n { print $2 }' t.tsv
  check "awk NR==2 print \$NF" "2" awk-awk 'NR==2{print $NF}' t.tsv
  check "awk sum, int()" "2 MB" awk-awk '/rustc/ {s+=$2} END {print int(s/1024) " MB"}' t.tsv
  check "awk printf" "mem x/1" awk-awk 'NR==1{printf "mem %s/%s", $1, $2}' t.tsv
  check "awk exit code from END" "" awk-awk -F '\t' -v c=y '$1 == c { f = 1 } END { exit !f }' t.tsv
fi
if build gix GitoxideLabs/gitoxide 2a18889fb1ec88afe66c5c50298bc2123083c451 gix --bin gix --no-default-features --features small; then
  g="$S/work-repo"
  mkdir -p "$g" && git init -q "$g" && (cd "$g" && git config user.name t && git config user.email t@example.com && echo one >f.txt && git add f.txt && git commit -qm first && echo two >>f.txt && git commit -qam second)
  g2="$OUT/data/repo"
  cp -r "$g" "$g2"
  check "gix --version" "gix" gix-gix --version
  (cd "$OUT/data" && timeout 120 "$W" run "$OUT/files/gix-gix.wasm" --volume "$OUT/data:/data" --cwd /data/repo -- log 2>&1 | head -n 4)
  (cd "$OUT/data" && timeout 120 "$W" run "$OUT/files/gix-gix.wasm" --volume "$OUT/data:/data" --cwd /data/repo -- status 2>&1 | head -n 4)
fi
echo "=================== done"
