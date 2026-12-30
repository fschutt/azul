#!/usr/bin/env bash
# contain_abort.sh: the wall of azlin-contain in the release profile, which aborts on a panic (`cargo test` always unwinds).
# 1. abort_build: a panic on the thread of the work or on one it started is contained; a panic anywhere else still ends the program.
# 2. hostile_file: a file that makes Lepton panic is a damaged file, and a real panic of Lepton is contained; without the wall it ends the program.
# 3. hostile_office: a Word file that makes office_oxide panic is refused; the parser works on a thread of its own, which the wall does not know.
set -euo pipefail

cargo build --release -p azlin-contain --example abort_build
cargo build --release -p azlin-compress --example hostile_file
cargo build --release -p azlin-office-core --features docx --example hostile_office
programs="${CARGO_TARGET_DIR:-target}/release/examples"

fail() {
    echo "contain_abort.sh: $1" >&2
    exit 1
}

# survives PROGRAM WORD TIMES: it ends with 0, says WORD so many times at the beginning of a line, and "still here".
survives() {
    local said
    said=$("$programs/$1") || fail "$1 ended with $?"
    [[ $said == *"still here"* && $(grep -c "^$2: " <<<"$said") == "$3" ]] || fail "$1 said: $said"
}

# is_aborted PROGRAM ARGUMENT: SIGABRT, 134 from a shell.
is_aborted() {
    local code=0
    "$programs/$1" "$2" || code=$?
    [[ $code == 134 ]] || fail "$1 $2 ended with $code, not with 134"
}

survives abort_build contained 2
is_aborted abort_build other
survives hostile_file damaged 1
survives hostile_file contained 3
is_aborted hostile_file raw
survives hostile_office refused 2
echo "contain_abort.sh: ok"
