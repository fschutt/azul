#!/bin/bash
# Runs the corpus of old PHP (compat/corpus) on a PHP 8.3 before and after azproxy package, and counts what is right.
#   compat/check-corpus.sh AZPROXY PHP... : AZPROXY is the program; PHP... is a command that runs PHP with the folder $APP as /app,
#   as the app runner does.
# The file NAME.txt is what PHP 5 prints, written by hand from the manual. mysql*.php need DB_HOST, DB_PORT, DB_NAME, DB_USER and
# DB_PASSWORD of a database for tests; without them it is left out. Prints no variable of the environment.
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
AZPROXY=$1; shift
WORK=$(mktemp -d); trap 'rm -rf "${WORK:?}"' EXIT
right() { # NAME COMMAND: 0 when the file prints what it should and ends with 0
  local name=$1; shift
  "$@" "$name" > "$WORK/got" 2> "$WORK/err" && cmp -s "$WORK/got" "$HERE/corpus/$name.txt"
}
run_before() { APP="$WORK/before" "${PHP[@]}" -d short_open_tag=On -d display_errors=0 "/app/$1.php"; }
run_after() { APP="$APP_DIR" "${PHP[@]}" -c /app/azrun.ini "/app/$1.php"; }
PHP=("$@")
total=0 before=0 after=0
for mode in "" --lenient; do
  rm -rf "${WORK:?}/site"; mkdir -p "$WORK/site" "$WORK/before"
  for file in "$HERE"/corpus/*.php; do
    name=$(basename "$file" .php)
    case "$name" in mysql*) [ -z "${DB_HOST:-}" ] && continue;; esac
    case "$mode:$name" in :lenient_*) continue;; --lenient:lenient_*) ;; --lenient:*) continue;; esac
    cp "$file" "$WORK/site/"; cp "$file" "$WORK/before/"
  done
  # shellcheck disable=SC2086
  HOME="$WORK" "$AZPROXY" package "$WORK/site" --site corpus.example.test --no-history --dry-run $mode > "$WORK/report" 2>&1 || { cat "$WORK/report"; exit 1; }
  APP_DIR="$WORK/site/.azproxy/build/app"
  for file in "$WORK"/site/*.php; do
    name=$(basename "$file" .php); total=$((total + 1)); was=fails; is=fails
    right "$name" run_before && { was=runs; before=$((before + 1)); }
    if right "$name" run_after; then is=runs; after=$((after + 1)); else head -c 600 "$WORK/err"; diff "$WORK/got" "$HERE/corpus/$name.txt" | head -12; fi
    printf '%-26s before: %-6s after: %s\n' "$name" "$was" "$is"
  done
done
echo "corpus: $total files, right before: $before, right after: $after"
[ "$after" = "$total" ]
