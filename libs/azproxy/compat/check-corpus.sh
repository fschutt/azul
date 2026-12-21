#!/bin/bash
# Runs the corpus of old PHP (compat/corpus) on a PHP 8.3 before and after azproxy package, and counts what is right.
#   compat/check-corpus.sh AZPROXY PHP... : AZPROXY is the program; PHP... is a command that runs a PHP which sees the folder WORK/app as
#   /app (the prepend file is named by that path). With PHP=native the php of this computer runs with the path of the folder instead.
# The file NAME.out is what PHP 5 prints, written by hand from the manual. mysql.php needs DB_HOST, DB_PORT, DB_NAME, DB_USER and
# DB_PASSWORD of a database for tests; without them it is left out. Prints no variable of the environment.
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
AZPROXY=$1; shift
WORK=$(mktemp -d); trap 'rm -rf "$WORK"' EXIT
right() { # FOLDER NAME: 0 when the file prints what it should and ends with 0
  local app=$1 name=$2; shift 2
  "$@" "$name" > "$WORK/got" 2> "$WORK/err" && cmp -s "$WORK/got" "$HERE/corpus/$name.out"
}
run_before() { if [ "${PHP[0]}" = native ]; then php -d short_open_tag=On -d display_errors=0 "$WORK/before/$1.php"; else APP="$WORK/before" "${PHP[@]}" -d short_open_tag=On -d display_errors=0 "/app/$1.php"; fi; }
run_after() {
  if [ "${PHP[0]}" = native ]; then
    php -c "$WORK/native.ini" "$APP_DIR/$1.php"
  else
    APP="$APP_DIR" "${PHP[@]}" -c /app/azrun.ini "/app/$1.php"
  fi
}
PHP=("$@")
total=0 before=0 after=0
for mode in "" --lenient; do
  rm -rf "$WORK/site"; mkdir -p "$WORK/site" "$WORK/before"
  for file in "$HERE"/corpus/*.php; do
    name=$(basename "$file" .php)
    [ "$name" = mysql ] && [ -z "${DB_HOST:-}" ] && continue
    case "$mode:$name" in :lenient_*) continue;; --lenient:lenient_*) ;; --lenient:*) continue;; esac
    cp "$file" "$WORK/site/"; cp "$file" "$WORK/before/"
  done
  # shellcheck disable=SC2086
  HOME="$WORK" AZPROXY_HOME="$WORK/home" "$AZPROXY" package "$WORK/site" --site corpus.example.test --no-history --dry-run $mode > "$WORK/report" 2>&1 || { cat "$WORK/report"; exit 1; }
  APP_DIR="$WORK/site/.azproxy/build/app"
  sed "s#/app/#$APP_DIR/#" "$APP_DIR/azrun.ini" > "$WORK/native.ini"
  for file in "$WORK"/site/*.php; do
    name=$(basename "$file" .php); total=$((total + 1)); was=fails; is=fails
    right "$WORK/before" "$name" run_before && { was=runs; before=$((before + 1)); }
    if right "$APP_DIR" "$name" run_after; then is=runs; after=$((after + 1)); else head -c 600 "$WORK/err"; diff "$WORK/got" "$HERE/corpus/$name.out" | head -12; fi
    printf '%-26s before: %-6s after: %s\n' "$name" "$was" "$is"
  done
done
echo "corpus: $total files, right before: $before, right after: $after"
[ "$after" = "$total" ]
