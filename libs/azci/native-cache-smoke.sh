#!/usr/bin/env bash
# What the compile cache of the native lane does to a small workspace, through the real thing: `azci run FILE --native`.
#
#   native-cache-smoke.sh AZCI WORK [OTHER_TOOLCHAIN]
#
# AZCI is the program, WORK a folder that is not there yet. Each case is a commit of a repository made here, and runs in a working copy that
# never built it (a new AZCI_HOME) with one cache for all, so that nothing but the cache can answer. A case is right when the job ends as it
# has to: a fault in the commit is red, whatever the cache holds. OTHER_TOOLCHAIN is a second Rust that rustup has here.
# The last line is `VERDICT ok` or `VERDICT red`. Needs git, cargo, rustup and the tool list of tools.azlin.io.
set -uo pipefail
AZCI=$(realpath "${1:?usage: native-cache-smoke.sh AZCI WORK [OTHER_TOOLCHAIN]}"); WORK=${2:?}; OTHER=${3:-}
[ ! -e "$WORK" ] || { echo "$WORK is there already"; exit 2; }
mkdir -p "$WORK/repo" && chmod 700 "$WORK" && WORK=$(realpath "$WORK") || exit 2
REPO=$WORK/repo; BAD=0; N=0
export AZCI_CACHE_REMOTE=off AZCI_CACHE_DIR=$WORK/cache AZCI_CACHE_MIN_COMPILE_MS=0 AZCI_CACHE_VERIFY=0
export GIT_AUTHOR_NAME=a GIT_AUTHOR_EMAIL=a@localhost GIT_COMMITTER_NAME=a GIT_COMMITTER_EMAIL=a@localhost GIT_CONFIG_GLOBAL=/dev/null
say() { printf '%-46s %-6s %-6s %s\n' "$1" "$2" "$3" "$4"; }

mkdir -p "$REPO/one/src" "$REPO/two/src" "$REPO/.azci/workflows"; cd "$REPO" || exit 2
git init -q -b master; git remote add origin https://github.com/alice/shop
printf '[workspace]\nmembers = ["one", "two"]\nresolver = "2"\n' > Cargo.toml
printf '[package]\nname = "one"\nversion = "0.1.0"\nedition = "2021"\n[features]\nloud = []\n' > one/Cargo.toml
printf '[package]\nname = "two"\nversion = "0.1.0"\nedition = "2021"\n[dependencies]\none = { path = "../one" }\n' > two/Cargo.toml
printf 'fn main() {\n    println!("cargo:rustc-env=MADE=first");\n    println!("cargo:rerun-if-changed=build.rs");\n}\n' > one/build.rs
printf 'hello' > one/words.txt
cat > one/src/lib.rs <<'R'
pub fn words() -> &'static str { include_str!("../words.txt") }
pub fn made() -> &'static str { env!("MADE") }
pub fn loud() -> bool { cfg!(feature = "loud") }
pub fn double(n: u32) -> u32 { n * 2 }
R
cat > two/src/lib.rs <<'R'
pub fn all() -> String { format!("{} {} {} {}", one::words(), one::made(), one::loud(), one::double(21)) }
#[cfg(test)]
mod tests {
    #[test]
    fn it_says_what_the_first_crate_holds() { assert_eq!(super::all(), "hello first false 42"); }
}
R
cat > .azci/workflows/push.yml <<'Y'
on: { push: { branches: [master] } }
env: { CARGO_INCREMENTAL: '0', CARGO_TERM_COLOR: never }
jobs:
  test:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@v4
      - run: cargo test --workspace --no-fail-fast
Y
printf 'target/\n' > .gitignore
cargo generate-lockfile -q; git add -A; git commit -qm base; BASE=$(git rev-parse HEAD)

# one run of HEAD in the home $1: EXIT, and the line about rustc in LINE
run() {
  mkdir -p "$1" && chmod 700 "$1"
  AZCI_HOME=$1 "$AZCI" native allow repo alice/shop --yes > /dev/null || { echo "allow failed"; exit 2; }
  AZCI_HOME=$1 "$AZCI" run .azci/workflows/push.yml --native --ref HEAD --json > "$1/run.json" 2> "$1/run.err"; EXIT=$?
  LINE=$(cat "$1"/jobs/*/log 2>/dev/null | grep -h '^== rustc: ' | tail -1); LINE=${LINE#== rustc: }
}
# NAME WANTED(green|red) [words that the line has to match]
case_of() {
  N=$((N + 1)); run "$WORK/home$N"; local got=red; [ "$EXIT" = 0 ] && got=green
  local well=ok; [ "$got" = "$2" ] || well=WRONG; [ -z "${3:-}" ] || grep -qE "$3" <<< "$LINE" || well=WRONG
  [ "$well" = ok ] || { BAD=1; tail -5 "$WORK/home$N/run.err"; }
  say "$1" "$got" "$well" "$LINE"
}
change() { git checkout -q -f "$BASE"; "$@"; git add -A; git commit -qm "$*" --allow-empty; }

say CASE RESULT RIGHT "WHAT THE CACHE DID"
case_of "empty cache" green ' 0 from the cache'
case_of "the same commit, another working copy" green ' [1-9][0-9]* from the cache, 0 compiled and kept'
change sed -i 's/n \* 2 }/n * 2 /' one/src/lib.rs;            case_of "an error in the first crate" red
change sed -i 's/one::words()/one::wrong()/' two/src/lib.rs;   case_of "an error in the crate behind it" red
change sed -i 's/n \* 2/n * 3/' one/src/lib.rs;                case_of "a wrong answer of the first crate" red
change sed -i 's/false 42/false 43/' two/src/lib.rs;           case_of "a changed test that is wrong" red
change sed -i 's/hello/other/' one/words.txt;                  case_of "a changed file of include_str!" red
change sed -i 's/MADE=first/MADE=second/' one/build.rs;        case_of "a changed build script" red
change sed -i 's/path = "..\/one"/path = "..\/one", features = ["loud"]/' two/Cargo.toml; case_of "another set of features" red
change sed -i 's/^env: {/env: { RUSTFLAGS: "--cfg other",/' .azci/workflows/push.yml; case_of "other flags of rustc" green ' 0 from the cache'
if [ -n "$OTHER" ]; then
  change sed -i "s/^env: {/env: { RUSTUP_TOOLCHAIN: '$OTHER',/" .azci/workflows/push.yml; case_of "another rustc ($OTHER)" green ' 0 from the cache'
fi
git checkout -q -f "$BASE"; case_of "the first commit again" green ' [1-9][0-9]* from the cache, 0 compiled and kept'
# every file of the cache gets other bytes in its middle
find "$WORK/cache" -path '*/blobs/*' -type f -print0 | while IFS= read -r -d '' f; do printf 'DAMAGED' | dd of="$f" bs=1 seek=$(($(stat -c %s "$f") / 2)) conv=notrunc 2> /dev/null; done
case_of "every entry damaged" green ' 0 from the cache'
case_of "after that" green ' [1-9][0-9]* from the cache'
# two at once from an empty cache
export AZCI_CACHE_DIR=$WORK/cache2
( run "$WORK/pair1"; echo "$EXIT" > "$WORK/pair1.exit" ) & ( run "$WORK/pair2"; echo "$EXIT" > "$WORK/pair2.exit" ) & wait
well=ok; [ "$(cat "$WORK/pair1.exit")$(cat "$WORK/pair2.exit")" = 00 ] || { well=WRONG; BAD=1; }
say "two runs at once from an empty cache" "$(cat "$WORK/pair1.exit") $(cat "$WORK/pair2.exit")" $well ""
case_of "a third one takes what they kept" green ' [1-9][0-9]* from the cache, 0 compiled and kept'
[ "$BAD" = 0 ] && echo "VERDICT ok" || echo "VERDICT red"
exit "$BAD"
