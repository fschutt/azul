#!/usr/bin/env bash
# Can the compile cache or the memory of the native lane make a red run green? The real thing, on a small workspace: `azci run FILE --native`.
#
#   native-cache-smoke.sh AZCI WORK [OTHER_TOOLCHAIN]
#
# AZCI is the program, WORK a folder that is not there yet. Each case is a commit of a repository made here, and runs twice, with one cache for
# all: in a working copy that never built anything (only the cache can answer), and in the one that has built every commit before (the cache, the
# build folder that stays, and the memory of what passed). A case is right when both end as they have to. OTHER_TOOLCHAIN is a second Rust that
# rustup has here. The last line is `VERDICT ok` or `VERDICT red`. Needs git, cargo, rustup, cc, ar and the tool list of tools.azlin.io.
set -uo pipefail
AZCI=$(realpath "${1:?usage: native-cache-smoke.sh AZCI WORK [OTHER_TOOLCHAIN]}"); WORK=${2:?}; OTHER=${3:-}
# the program that signs for a test repository (libs/azci/examples): beside azci, in the folder of the examples of cargo, or where APPROVE says
APPROVE=${APPROVE:-$(dirname "$AZCI")/approve_test_repository}; [ -x "$APPROVE" ] || APPROVE=$(dirname "$AZCI")/examples/approve_test_repository
[ -x "$APPROVE" ] || { echo "approve_test_repository is missing: cargo build -p azlin-azci --features mesh --example approve_test_repository"; exit 2; }
[ ! -e "$WORK" ] || { echo "$WORK is there already"; exit 2; }
mkdir -p "$WORK/repo" && chmod 700 "$WORK" && WORK=$(realpath "$WORK") || exit 2
REPO=$WORK/repo; BAD=0; N=0
export AZCI_CACHE_REMOTE=off AZCI_CACHE_DIR=$WORK/cache AZCI_CACHE_MIN_COMPILE_MS=0 AZCI_CACHE_VERIFY=0
export GIT_AUTHOR_NAME=a GIT_AUTHOR_EMAIL=a@localhost GIT_COMMITTER_NAME=a GIT_COMMITTER_EMAIL=a@localhost GIT_CONFIG_GLOBAL=/dev/null
row() { printf '%-44s %-6s %-12s %-6s %s\n' "$1" "$2" "$3" "$4" "$5"; }

cd "$REPO" && git init -q -b master && git remote add origin https://github.com/alice/shop || exit 2
package() { mkdir -p "$1/src"; printf '[package]\nname = "%s"\nversion = "0.1.0"\nedition = "2021"\n%b' "$1" "$2" > "$1/Cargo.toml"; }
printf '[workspace]\nmembers = ["one", "two", "deep", "middle", "attribute", "macros", "reader"]\nresolver = "2"\n' > Cargo.toml
package one '[features]\nloud = []\n'
package two '[dependencies]\none = { path = "../one" }\nmiddle = { path = "../middle" }\nattribute = { path = "../attribute" }\nreader = { path = "../reader" }\n'
package deep ''; package middle '[dependencies]\ndeep = { path = "../deep" }\n'; package attribute ''
package macros '[lib]\nproc-macro = true\n'; package reader '[dependencies]\nmacros = { path = "../macros" }\n'
# one: a build script that sets a variable, a file of include_str!, a feature
printf 'fn main() {\n    println!("cargo:rustc-env=MADE=first");\n    println!("cargo:rerun-if-changed=build.rs");\n}\n' > one/build.rs
printf 'hello' > one/words.txt
cat > one/src/lib.rs <<'R'
pub fn words() -> &'static str { include_str!("../words.txt") }
pub fn made() -> &'static str { env!("MADE") }
pub fn loud() -> bool { cfg!(feature = "loud") }
pub fn double(n: u32) -> u32 { n * 2 }
R
# deep: C code in an archive, two crates below the test; attribute: the same, linked by an attribute of the source
archive() { cat > "$1/build.rs" <<R
use std::{env, path::PathBuf, process::Command};
fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let run = |program: &str, args: &[&str]| assert!(Command::new(program).args(args).status().unwrap().success());
    let (object, archive) = (out.join("$2.o"), out.join("lib$2.a"));
    run("cc", &["-c", "$2.c", "-o", object.to_str().unwrap()]);
    run("ar", &["crs", archive.to_str().unwrap(), object.to_str().unwrap()]);
    println!("cargo:rerun-if-changed=$2.c");
    println!("cargo:rustc-link-search=native={}", out.display());
    $3
}
R
}
printf 'int deep_answer(void) { return 7; }\n' > deep/deep.c; archive deep deep 'println!("cargo:rustc-link-lib=static=deep");'
printf 'extern "C" { fn deep_answer() -> i32; }\npub fn answer() -> i32 { unsafe { deep_answer() } }\n' > deep/src/lib.rs
printf 'pub fn answer() -> i32 { deep::answer() }\n' > middle/src/lib.rs
printf 'int other_answer(void) { return 8; }\n' > attribute/other.c; archive attribute other ''
printf '#[link(name = "other", kind = "static")]\nextern "C" { fn other_answer() -> i32; }\npub fn answer() -> i32 { unsafe { other_answer() } }\n' > attribute/src/lib.rs
# macros: reads a file that only the build script of its user names
cat > macros/src/lib.rs <<'R'
use proc_macro::TokenStream;
#[proc_macro]
pub fn said(_: TokenStream) -> TokenStream {
    let file = format!("{}/said.txt", std::env::var("CARGO_MANIFEST_DIR").unwrap());
    format!("{:?}", std::fs::read_to_string(file).unwrap()).parse().unwrap()
}
R
printf 'fn main() {\n    println!("cargo:rerun-if-changed=said.txt");\n}\n' > reader/build.rs; printf 'told' > reader/said.txt
printf 'pub fn said() -> &%sstatic str { macros::said!() }\n' "'" > reader/src/lib.rs
cat > two/src/lib.rs <<'R'
pub fn all() -> String {
    format!("{} {} {} {} {} {} {}", one::words(), one::made(), one::loud(), one::double(21), middle::answer(), attribute::answer(), reader::said())
}
#[cfg(test)]
mod tests {
    #[test]
    fn it_says_what_the_others_hold() { assert_eq!(super::all(), "hello first false 42 7 8 told"); }
}
R
# a program whose name has a hyphen: cargo names it to its tests by a variable that a shell would drop
mkdir -p two/src/bin two/tests; printf 'fn main() {}\n' > two/src/bin/with-hyphen.rs
printf '#[test]\nfn it_is_there() { assert!(std::path::Path::new(env!("CARGO_BIN_EXE_with-hyphen")).is_file()); }\n' > two/tests/program.rs
mkdir -p .github/workflows
printf 'name: other\non: workflow_dispatch\n' > .github/workflows/other.yml
printf '#!/bin/sh\ngrep -q "^name: other$" .github/workflows/other.yml\n' > check.sh; chmod 755 check.sh
cat > .github/workflows/push.yml <<'Y'
on: { push: { branches: [master] } }
env: { CARGO_INCREMENTAL: '0', CARGO_TERM_COLOR: never }
jobs:
  test:
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@v4
      - run: ./check.sh
      - run: cargo test --workspace --no-fail-fast
Y
printf 'target/\n' > .gitignore
echo '{ "version": 1, "native": {} }' > azci.json
cargo generate-lockfile -q; git add -A; git commit -qm base; BASE=$(git rev-parse HEAD); git update-ref refs/remotes/origin/master "$BASE"

# one run of HEAD in the home $1: EXIT, and the line about rustc in LINE
run() {
  mkdir -p "$1" && chmod 700 "$1"
  AZCI_HOME=$1 "$APPROVE" > /dev/null || { echo "the approval failed"; exit 2; }
  AZCI_HOME=$1 "$AZCI" run .github/workflows/push.yml --native --ref HEAD --json > "$1/run.json" 2> "$1/run.err"; EXIT=$?
  local job; job=$(sed -n 's/.*"job": "\([a-z0-9-]*\)".*/\1/p' "$1/run.json" | head -1)
  LINE=$([ -n "$job" ] && grep -h '^== rustc: ' "$1/jobs/$job/log" | tail -1); LINE=${LINE#== rustc: }
}
# NAME WANTED(green|red) [words that the line of the new working copy has to match]
case_of() {
  N=$((N + 1)); local well=ok new same line
  run "$WORK/home$N"; new=red; [ "$EXIT" = 0 ] && new=green; line=$LINE
  [ -z "${3:-}" ] || grep -qE "$3" <<< "$line" || well=WRONG
  run "$WORK/same"; same=red; [ "$EXIT" = 0 ] && same=green
  [ "$new" = "$2" ] && [ "$same" = "$2" ] || well=WRONG
  [ "$well" = ok ] || { BAD=1; tail -3 "$WORK/home$N/run.err"; }
  row "$1" "$new" "$same" "$well" "$line"
}
change() { git checkout -q -f "$BASE"; "$@"; git add -A; git commit -qm "$*" --allow-empty; }

row CASE NEW "SAME PLACE" RIGHT "WHAT THE CACHE DID IN THE NEW WORKING COPY"
case_of "an empty cache" green ' 0 from the cache'
case_of "the same commit, another working copy" green ' [1-9][0-9]* from the cache, 0 compiled and kept'
change sed -i 's/n \* 2 }/n * 2 /' one/src/lib.rs;            case_of "an error in the first crate" red
change sed -i 's/one::words()/one::wrong()/' two/src/lib.rs;   case_of "an error in the crate behind it" red
change sed -i 's/n \* 2/n * 3/' one/src/lib.rs;                case_of "a wrong answer of the first crate" red
change sed -i 's/42 7/43 7/' two/src/lib.rs;                   case_of "a changed test that is wrong" red
change sed -i 's/hello/other/' one/words.txt;                  case_of "a changed file of include_str!" red
change sed -i 's/MADE=first/MADE=second/' one/build.rs;        case_of "a changed build script" red
change sed -i 's/path = "..\/one"/path = "..\/one", features = ["loud"]/' two/Cargo.toml; case_of "another set of features" red
change sed -i 's/return 7/return 9/' deep/deep.c;              case_of "C code two crates below the test" red
change sed -i 's/return 8/return 9/' attribute/other.c;        case_of "C code linked by an attribute" red
change sed -i 's/told/silent/' reader/said.txt;                case_of "a file that a macro reads by itself" red
change chmod 644 check.sh;                                     case_of "a script that lost its mode" red
change sed -i 's/name: other/name: changed/' .github/workflows/other.yml; case_of "another workflow file" red
change sed -i 's/^env: {/env: { RUSTFLAGS: "--cfg other",/' .github/workflows/push.yml; case_of "other flags of rustc" green ' 0 from the cache'
change sed -i "s/^env: {/env: { AZCI_RUSTC_CACHE: '0',/" .github/workflows/push.yml; case_of "a job that turns the cache off" green
if [ -n "$OTHER" ]; then
  change sed -i "s/^env: {/env: { RUSTUP_TOOLCHAIN: '$OTHER',/" .github/workflows/push.yml; case_of "another rustc ($OTHER)" green ' 0 from the cache'
fi
git checkout -q -f "$BASE"; case_of "the first commit again" green ' [1-9][0-9]* from the cache, 0 compiled and kept'
# every file of the cache gets other bytes in its middle
find "$WORK/cache" -path '*/checked-blobs/*' -type f -print0 | while IFS= read -r -d '' f; do printf 'DAMAGED' | dd of="$f" bs=1 seek=$(($(stat -c %s "$f") / 2)) conv=notrunc 2> /dev/null; done
case_of "every entry damaged" green ' 0 from the cache'
case_of "after that" green ' [1-9][0-9]* from the cache, 0 compiled and kept'
# two at once from an empty cache
export AZCI_CACHE_DIR=$WORK/cache2
( run "$WORK/pair1"; echo "$EXIT" > "$WORK/pair1.exit" ) & ( run "$WORK/pair2"; echo "$EXIT" > "$WORK/pair2.exit" ) & wait
well=ok; [ "$(cat "$WORK/pair1.exit")$(cat "$WORK/pair2.exit")" = 00 ] || { well=WRONG; BAD=1; }
row "two runs at once from an empty cache" "$(cat "$WORK/pair1.exit") $(cat "$WORK/pair2.exit")" "" $well ""
case_of "a third one takes what they kept" green ' [1-9][0-9]* from the cache, 0 compiled and kept'
[ "$BAD" = 0 ] && echo "VERDICT ok" || echo "VERDICT red"
exit "$BAD"
