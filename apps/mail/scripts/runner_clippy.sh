#!/usr/bin/env bash
# AzMail's compile gate and its lints on a GitHub runner (the bindings must be generated first):
#
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash examples/azul-mail/scripts/runner_clippy.sh' --codegen
#
# The gate of the apps (scripts/ci/sheet_gate.sh `apps_clippy`): `cargo clippy -p AzMail --all-targets
# --no-deps -- -D warnings`, after `cargo check -p AzMail --all-targets`. --no-deps: the path
# dependencies of the app (azul-appkit, azul-mail-core, ...) are not AzMail's to lint. Neither
# command links anything, so an empty stub libazul in a folder of its own satisfies azul-dll's build
# script (it refuses a library inside the cargo profile directory); the real one is only for tests
# (runner_test.sh). Prints every diagnostic that points into AzMail's own files, then the two exit
# codes; the script's own exit code is non-zero when either failed.
set +e
link=$(mktemp -d)
: > "$link/libazul.so"
export AZ_LINK_PATH="$link"

cargo check -p AzMail --all-targets > "$link/check.txt" 2>&1
check=$?
cargo clippy -p AzMail --all-targets --no-deps -- -D warnings > "$link/clippy.txt" 2>&1
lint=$?

show() {
  python3 - "$1" <<'PY'
import re, sys
text = open(sys.argv[1], encoding="utf-8", errors="replace").read()
shown = 0
for block in re.split(r"\n\n+", text):
    if re.search(r"-->\s+examples/azul-mail/", block):
        print(block.rstrip())
        print()
        shown += 1
print(f"({shown} diagnostics point into examples/azul-mail)")
PY
}

echo "=== cargo check: exit $check"
awk '/^error/ {p=1} p' "$link/check.txt" | head -80
show "$link/check.txt"
echo "=== cargo clippy -D warnings: exit $lint"
awk '/^error: could not compile/ {print}' "$link/clippy.txt"
show "$link/clippy.txt"
echo "=== exit codes: check $check, clippy $lint"
[ "$check" -eq 0 ] && [ "$lint" -eq 0 ]
