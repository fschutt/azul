#!/bin/bash
# run.sh WASMER php.webc: files, locks, SQLite, sessions, mail(), programs, certificates, big uploads, 40 visitors with one session, pictures. The answers have to be the ones of answers.txt.
# run.sh WASMER php.webc FILE: writes the answers to FILE instead
set -uo pipefail
E=$(realpath "$1") W=$(realpath "$2"); H=$(cd "$(dirname "$0")" && pwd); J=$(mktemp -d) || exit 2; K=$J/keys; P=(); mkdir "$K" "$J/app" "$J/get"
end() { local p; for p in "${P[@]}"; do kill "$p" 2> /dev/null; done; wait 2> /dev/null; rm -rf "${J:?}"; }
trap end EXIT
(cd "$K" && openssl req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.pem -days 60 -subj "/CN=test authority" && openssl req -newkey rsa:2048 -nodes -keyout s.key -out s.csr -subj "/CN=localhost" && printf 'subjectAltName=DNS:localhost\n' > ext \
  && openssl x509 -req -in s.csr -CA ca.pem -CAkey ca.key -CAcreateserial -days 60 -extfile ext -out s.pem) > "$J/openssl.log" 2>&1 || { cat "$J/openssl.log"; exit 2; }
cat > "$J/server.py" <<'PY'
import http.server, ssl, sys
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(s): s.answer(b'hello')
    def do_POST(s):
        n = int(s.headers.get('Content-Length', 0)); m = 0
        if s.headers.get('Expect'): s.send_response_only(100); s.end_headers()
        while m < n: m += len(s.rfile.read(min(1 << 20, n - m)))
        s.answer(f'{m} bytes'.encode())
    def answer(s, b): s.send_response(200); s.send_header('Content-Length', str(len(b))); s.end_headers(); s.wfile.write(b)
    def log_message(s, *a): pass
h = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H); print(h.server_port, flush=True)
if len(sys.argv) > 1: c = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER); c.load_cert_chain(sys.argv[1], sys.argv[2]); h.socket = c.wrap_socket(h.socket, server_side=True)
h.serve_forever()
PY
rss() { sed -n 's/^VmRSS:[^0-9]*\([0-9]*\).*/\1/p' "/proc/${P[2]}/status"; }
serve() { python3 -I "$J/server.py" "${@:2}" > "$J/$1.port" 2> /dev/null & P+=($!); for _ in $(seq 50); do [ -s "$J/$1.port" ] && return; sleep 0.1; done; echo "no server for $1"; exit 2; }
serve tls "$K/s.pem" "$K/s.key"; serve plain; T=$(cat "$J/tls.port"); PORT=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
export WASMER_DIR=$J/wasmer WASMER_CACHE_DIR=${WASMER_CACHE_DIR:-$J/cache}; O=$J/answers
php() { "$E" run --cranelift --net "${V[@]}" "$W" --entrypoint php -- "$@"; }
exec_php() { exec "$E" run --cranelift --net "${V[@]}" "$W" --entrypoint php -- "$@"; }   # in the background: the engine itself is the process that is ended
V=(--volume "$H:/test" --volume "$K:/keys" --env "TLS_GOOD=$T" --env "TLS_BAD=$T" --env "PLAIN=$(cat "$J/plain.port")")
{ php -d memory_limit=512M /test/live.php 2>&1 || echo "live.php ended with $?"; php /test/fibers.php 2>&1 || echo "fibers.php ended with $?"; php /test/limits.php 2>&1 || echo "limits.php ended with $?"; php /test/pic.php 2>&1 || echo "pic.php ended with $?"; php -d memory_limit=512M /test/leftover.php 2>&1 || echo "leftover.php ended with $?"; } | grep -v '^peak of memory' > "$O"
cp "$H/live-up.php" "$J/app/index.php"; cp "$H/fibers-page.php" "$J/app/fibers.php"; cp "$H/big.php" "$H/limits.php" "$H/hard.php" "$J/app/"; mkdir "$J/pictures"
V=(--volume "$H:/test" --volume "$J/pictures:/pictures"); php -d memory_limit=512M /test/big.php /pictures 2>&1 | grep -v '^made$' >> "$O"; V=(--volume "$J/app:/app" --volume "$J/pictures:/pictures")
exec_php -d upload_max_filesize=300M -d post_max_size=310M -d opcache.enable_cli=1 -d session.save_path=/tmp -S "127.0.0.1:$PORT" -t /app > "$J/php.log" 2>&1 & P+=($!)
U=http://127.0.0.1:$PORT C=PHPSESSID=abcdefabcdefabcdefabcdef12
for _ in $(seq 240); do curl -s -o "$J/first" "$U/" && break; sleep 0.5; done
head -c 150000000 /dev/zero | openssl enc -aes-128-ctr -K 00112233445566778899aabbccddeeff -iv 00000000000000000000000000000000 > "$J/up"
{ echo "upload of 150 MB: $(curl -s -F "f=@$J/up" "$U/" | sed 's/ peak .*//')"
  W2=(); for _ in $(seq 40); do curl -s -b "$C" -o "$J/get/$_" "$U/?count=1" & W2+=($!); done; for q in "${W2[@]}"; do wait "$q"; done
  echo "session after 40 at once: $(curl -s -b "$C" "$U/?count=1")"; curl -s -o "$J/limit" "$U/?limit=1"; echo "above the memory limit: $(grep -c 'Allowed memory size of 67108864 bytes exhausted' "$J/php.log" "$J/limit" | cut -d: -f2 | sort -n | tail -1)"
  # Recursions without an end, then the pictures one after the other: a site has 1152 MiB, and PHP with many plugins takes 600 of them before the first picture
  A=$(curl -s "$U/limits.php?fibers=no" | md5sum); [ "$A" = "$(curl -s "$U/limits.php?fibers=no" | md5sum)" ] && echo "too deep and too large, twice in the server: $(curl -s "$U/limits.php?fibers=no" | grep -c 'deep enough') recursions end with an error"
  M=$(rss); for f in $(ls "$J/pictures"); do curl -s -D "$J/head" "$U/big.php?f=$f"; echo; echo "$f: $(tr -d '\r' < "$J/head" | grep -E '^X-(Why|Ms)' | tr '\n' ' ') $(rss) KiB" >> "$J/pictures.txt"; done
  N=$(sed -n 's/^VmHWM:[^0-9]*\([0-9]*\).*/\1/p' "/proc/${P[2]}/status"); echo "memory for pictures: $([ $((N - M)) -lt 532480 ] && echo "under 520 MiB" || echo "$((N - M)) KiB")"
  # Requests that ask for far more memory than they may have: each gets an error, the process lives and answers the next one right
  curl -s "$U/hard.php" > "$J/hard"; far() { local w e; while read -r w; do e=$(curl -s -G --data-urlencode "what=$w" "$U/hard.php" | tr '\n' ' '); echo "far too much memory, $w: $(grep -o 'Allowed memory size of 134217728 bytes exhausted' <<< "$e" | head -1), then $(curl -s "$U/hard.php?what=right")"; done; }
  grep -v fiber "$J/hard" | far
  # Fibers come last: after a fiber the engine no longer says how much of its stack is left, and a recursion without an end in a later request ends the process (ledger N493, the engine after 24)
  # Ten times a thousand fibers alive at once, each request leaves one behind. A stack is 1 MiB, the server may hold 200 MiB more in the end
  B=$(rss); F=$(for _ in 1 2 3 4 5 6 7 8 9 10; do curl -s "$U/fibers.php"; done | sort | uniq -c | tr -s ' '); Z=$(rss); echo "10 requests with 1000 fibers:$F, $([ $((Z - B)) -lt 204800 ] && echo "little memory" || echo "$((Z - B)) KiB more")"
  grep fiber "$J/hard" | far
  echo "the server lives: $(curl -s "$U/" | sed 's/ peak .*//')"; } >> "$O"
cat "$J/pictures.txt"; echo "at most $((N - M)) KiB for pictures"
[ -z "${3:-}" ] || { cp "$O" "$3"; exit 0; }
if diff "$H/answers.txt" "$O"; then echo "PHP ok: $(wc -l < "$O") answers"; else echo "PHP red"; exit 1; fi
