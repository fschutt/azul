#!/usr/bin/env bash
# recipe-common-test.sh: what fetch.sh and recipe-common.sh do when something goes wrong. `bash libs/azci-tools/recipe-common-test.sh`; bash 3.2 or
# newer, python3 and curl; nothing leaves this computer: a small server on 127.0.0.1 gives whole files, cut ones and errors.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/azlin-recipe-test.XXXXXX")"
SERVER=""
trap 'if [ -n "$SERVER" ]; then kill "$SERVER"; wait "$SERVER" 2> /dev/null || true; fi; rm -r "${WORK:?}"' EXIT # drop: a server that was stopped ends with 143
bad=0
ok() { echo "ok: $1"; }
no() { echo "FAIL: $1"; bad=1; }

# recipe FOLDER WORDS...: a recipe of these lines runs in the folder; its end is in CODE, what it said in SAID
recipe_of() {
  local folder="$1"; shift
  mkdir -p "$WORK/x-wasix"
  printf '%s\n' 'set -euo pipefail' ". \"$HERE/recipe-common.sh\"; recipe test" "$@" 'echo went on to the end' > "$WORK/x-wasix/build.sh"
  CODE=0; SAID="$(cd "$folder" && AZCI_STAGE="$WORK/stage" "$BASH" "$WORK/x-wasix/build.sh" 2>&1)" || CODE=$?
}
# expect NAME CODE WORDS: the last recipe ended with CODE and said WORDS
expect() { if [ "$CODE" = "$2" ] && grep -qF -- "$3" <<< "$SAID"; then ok "$1"; else no "$1: ended with $CODE and said: $SAID"; fi; }
hasnt() { if grep -qF -- "$2" <<< "$SAID"; then no "$1: said $SAID"; else ok "$1"; fi; }

mkdir -p "$WORK/src/prog-1" "$WORK/src/zlib-1.3" "$WORK/src/twice-1" "$WORK/src/twice-2"
S="$WORK/src/prog-1"
printf '\0asm\1\0\0\0' > "$S/good"; echo text > "$S/text"

recipe_of "$S" 'run make sh -c "echo a.c:1: error: no such type; echo made nothing; exit 2"'
expect "a failed command shows the line with the error" 4 "a.c:1: error: no such type"
expect "and names the command and its end" 4 'made nothing; exit 2 ended with 2'
hasnt "and the recipe stops there" "went on to the end"
recipe_of "$S" 'run make sh -c "echo Killed; exit 137"'
expect "a failed command without a line of an error shows the end of its log" 4 "Killed"
expect "and says how it ended" 4 "ended with 137"
recipe_of "$S" 'attempt make sh -c "echo cc: error: test program; exit 1"' 'program good tool'
expect "attempt goes on when the program is there" 0 "went on to the end"
if [ -x "$WORK/stage/bin/tool" ]; then ok "and the program is in the package"; else no "the program is not in the package"; fi
recipe_of "$S" 'attempt make sh -c "echo cc: error: the program itself; exit 1"' 'program none tool'
expect "a program that was not built ends the recipe with the log" 4 "cc: error: the program itself"
expect "and is named" 4 "none was not built"
recipe_of "$S" 'program text tool'
expect "a file that is not WebAssembly is refused" 4 "text is no WebAssembly file"
recipe_of "$S" 'enter zlib-' 'pwd'
expect "enter goes into the folder of a release" 0 "/src/zlib-1.3"
recipe_of "$S" 'enter openssl-' 'echo "make runs in $PWD"'
expect "enter stops when there is no such folder" 4 "no folder openssl-*"
hasnt "and nothing runs in the folder of the step before" "make runs in"
recipe_of "$S" 'd="$(folder twice-)"' 'echo "$d"'
expect "two folders that fit are refused" 4 "more than one folder twice-*"
recipe_of "$S" 'needs sh no-such-program-1 no-such-program-2'
expect "all missing programs are named at once" 4 "this computer lacks: no-such-program-1 no-such-program-2"
recipe_of "$S" 'run read sh -c "cat; echo read to the end"'
expect "a program that reads its input gets an empty one" 0 "went on to the end"

# downloads
cat > "$WORK/server.py" <<'PY'
import http.server, sys
BODY = b"0123456789" * 1000
tries = {}
class Answer(http.server.BaseHTTPRequestHandler):
    def log_message(self, *words): pass
    def do_GET(self):
        n = tries[self.path] = tries.get(self.path, 0) + 1
        open(sys.argv[2], "a").write(self.path + "\n")
        if self.path == "/none": return self.send_error(404)
        if self.path == "/busy" and n < 3: return self.send_error(503)
        body, code = BODY, 200
        if self.headers.get("Range") and self.path != "/whole":
            first, last = map(int, self.headers["Range"].split("=")[1].split("-")); body, code = BODY[first:last + 1], 206
        self.send_response(code); self.send_header("Content-Length", str(len(body))); self.end_headers()
        self.wfile.write(body[:len(body) // 2] if self.path in ("/cut", "/cut-once", "/part-cut-once") and (self.path == "/cut" or n == 1) else body)
        self.close_connection = True
server = http.server.HTTPServer(("127.0.0.1", 0), Answer)
open(sys.argv[1], "w").write(str(server.server_port))
server.serve_forever()
PY
python3 -I "$WORK/server.py" "$WORK/port" "$WORK/asked" > "$WORK/server.log" 2>&1 & SERVER=$!
for _ in $(seq 100); do [ ! -s "$WORK/port" ] || break; sleep 0.1; done
AT="http://127.0.0.1:$(cat "$WORK/port")"
# fetch.sh asks for https only. The server here speaks http, so a curl in front of the real one takes that word away
mkdir -p "$WORK/bin"
printf '%s\n' '#!/usr/bin/env bash' 'words=(); for w in "$@"; do [ "$w" != "=https,file" ] || w="=http"; words+=("$w"); done' "exec $(command -v curl) \"\${words[@]}\"" > "$WORK/bin/curl"; chmod +x "$WORK/bin/curl"
WHOLE="$(python3 -I -c 'import hashlib; print(hashlib.sha256(b"0123456789" * 1000).hexdigest())')"
asked() { grep -cx -- "$1" "$WORK/asked" || true; } # drop: grep ends with 1 when it counts none
fetch_of() { # NAME IN SHELL WORDS...
  CODE=0; SAID="$(PATH="$WORK/bin:$PATH" AZCI_DOWNLOAD_PAUSE=0 "$BASH" -c 'set -euo pipefail; . "$0/fetch.sh"; "$@"' "$HERE" "$@" 2>&1)" || CODE=$?
}
fetch_of fetch "$AT/file" "$WHOLE" "$WORK/a"; expect "a whole file comes" 0 ""
fetch_of fetch "$AT/file" "$WHOLE" "$WORK/a"
if [ "$(asked /file)" = 1 ]; then ok "a file that is right is not asked for again"; else no "asked $(asked /file) times"; fi
echo other > "$WORK/a"; fetch_of fetch "$AT/file" "$WHOLE" "$WORK/a"
if [ "$(wc -c < "$WORK/a")" -eq 10000 ]; then ok "a file with other bytes is replaced"; else no "the file stayed: $SAID"; fi
fetch_of fetch "$AT/cut-once" "$WHOLE" "$WORK/b"; expect "a download that is cut once comes with the second try" 0 ""
fetch_of fetch "$AT/busy" "$WHOLE" "$WORK/c"; expect "a server that is busy twice is asked a third time" 0 ""
fetch_of fetch "$AT/cut" "$WHOLE" "$WORK/d"; expect "a download that is cut each time ends with a sentence" 1 "/cut did not come (tries: 5"
if [ -e "$WORK/d" ] || [ -e "$WORK/d.part" ]; then no "half a file is left"; else ok "and leaves no half file"; fi
fetch_of fetch "$AT/none" "$WHOLE" "$WORK/e"; expect "a file that is not there is asked for once" 1 "HTTP 404"
if [ "$(asked /none)" = 1 ]; then ok "404 is final"; else no "404 was asked $(asked /none) times"; fi
fetch_of fetch "$AT/file2" "${WHOLE/[0-9a-f]/x}" "$WORK/f"; expect "a file with another SHA-256 is refused" 1 "the pinned one is x"
if [ "$(asked /file2)" = 1 ] && [ ! -e "$WORK/f" ]; then ok "asked once, and it is not kept"; else no "asked $(asked /file2) times"; fi
fetch_of fetch "http://127.0.0.1:1/x" "$WHOLE" "$WORK/g"; expect "a closed port ends with a sentence" 1 "did not come (tries: 5"
: > "$WORK/h"
fetch_of eval "for f in 0 4000 8000; do l=\$((f + 3999)); fetch_part '$AT/part-cut-once' \$f \$((l > 9999 ? 9999 : l)) '$WORK/h'; done"
expect "a file in three parts, the first cut once" 0 ""
if [ "$(python3 -I -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$WORK/h")" = "$WHOLE" ]; then ok "the parts make the file"; else no "the parts make another file of $(wc -c < "$WORK/h") bytes"; fi
fetch_of fetch_part "$AT/whole" 0 99 "$WORK/i"; expect "a server that gives the whole file for a part is refused" 1 "gave 10000 bytes for the part 0-99"
CODE=0; SAID="$("$BASH" -c '. "$0/fetch.sh"; AZCI_DOWNLOAD_PAUSE=0 fetch "$1/file" "$2" "$3"' "$HERE" "$AT" "$WHOLE" "$WORK/j" 2>&1)" || CODE=$?
expect "an address without TLS is refused" 1 "did not come"

[ "$bad" = 0 ] && echo "recipe-common-test: all passed" || { echo "recipe-common-test: failed"; exit 1; }
