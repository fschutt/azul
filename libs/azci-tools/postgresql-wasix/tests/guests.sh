#!/usr/bin/env bash
# guests.sh <wasmer> <postgresql.webc> <folder with azci-bash, wasix-coreutils, python and node.webc> <new folder>: a PostgreSQL server in one guest, started as
# azci starts a service, and its clients in guests of their own, over the loopback that the guests of a job share. Needs an engine with --net-loopback.
set -uo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; e="$(realpath "$1")"; pg="$(realpath "$2")"; tools="$(realpath "$3")"; mkdir "$4" && cd "$4" || exit 1
mkdir -m 700 net; mkdir work; cp "$here"/client.* work/; bad=0
base=(--use "$tools/azci-bash.webc" --use "$tools/wasix-coreutils.webc" --env PATH=/usr/local/bin:/usr/local/sbin:/usr/bin:/usr/sbin:/bin:/sbin --env HOME=/tmp --volume "$PWD/work:/work" --cwd /work)
run=("$e" run --cranelift --stack-size 33554432 --net-via=127.0.0.1:9 --net-loopback="$PWD/net")
guest() { "${run[@]}" "$@"; }
cat > work/serve.sh <<'S'
set -e
export PGDATA=/tmp/pgdata; printf %s 'the secret' > /tmp/pw
initdb -U ci --pwfile=/tmp/pw -A trust --no-sync --locale=C --locale-provider=builtin --builtin-locale=C.UTF-8 -E UTF8 -D "$PGDATA"
printf 'local all all trust\nhost all all all md5\n' > "$PGDATA/pg_hba.conf"
printf 'CREATE DATABASE "app";\n' | postgres --single -j -D "$PGDATA" postgres
exec postgres -D "$PGDATA" -h 0.0.0.0 -p 5432 -k '' -c fsync=off
S
# not through guest(): the number has to be that of the engine, or the server stays after the end
"${run[@]}" "$tools/azci-bash.webc" --entrypoint bash --use "$pg" "${base[@]}" -- /work/serve.sh > server.txt 2>&1 & server=$!
trap 'kill $server 2> /dev/null' EXIT
for _ in $(seq 120); do grep -q "ready to accept connections" server.txt && [ "$(grep -c "ready to accept" server.txt)" -ge 1 ] && break; kill -0 $server 2> /dev/null || break; sleep 0.5; done
want="password: ok
CREATE TABLE []
INSERT 0 1000 []
SELECT 1 [['1000', '500500', 'row 999']]
SELECT 1 1000000
23505 []
SELECT 1 [['still here']]"
is() { if [ "$2" = "$3" ]; then echo "green $1"; else echo "RED   $1"; diff <(echo "$3") <(echo "$2") | head -8; bad=1; fi; }
is "psql" "$(guest "$pg" --entrypoint psql "${base[@]}" --env PGPASSWORD='the secret' -- -X -At -h 127.0.0.1 -U ci -d app -c "select 6 * 7" 2>&1)" 42
is "psql by the name localhost" "$(guest "$pg" --entrypoint psql "${base[@]}" --env PGPASSWORD='the secret' -- -X -At -h localhost -U ci -d app -c "select 6 * 7" 2>&1)" 42
ask() { guest "$pg" --entrypoint psql "${base[@]}" --env PGPASSWORD='the secret' -- -X -At -h 127.0.0.1 -U ci -d app -c "$1" 2>&1; }
is "letters beyond ASCII" "$(ask "select upper('ä') || lower('É') || ('Ä' ilike 'ä')")" Äétrue
start=$(date +%s)
is "a query that only computes is ended in time" "$(ask "set statement_timeout = '1s'; do 'declare i int := 0; begin loop i := i + 1; end loop; end'" | grep -c 'canceling statement due to statement timeout')$([ $(($(date +%s) - start)) -le 20 ] || echo ', late')" 1
is "a wrong password" "$(guest "$pg" --entrypoint psql "${base[@]}" --env PGPASSWORD=wrong -- -X -At -h 127.0.0.1 -U ci -d app -c "select 1" 2>&1 | grep -c 'password authentication failed')" 1
is "Python" "$(guest "$tools/python.webc" --entrypoint python "${base[@]}" -- /work/client.py 127.0.0.1 5432 ci 'the secret' app 2>&1)" "$want"
is "Node" "$(guest --experimental-napi "$tools/node.webc" --entrypoint node "${base[@]}" -- /work/client.js 127.0.0.1 5432 ci 'the secret' app 2>&1)" "$want"
guest "$pg" --entrypoint pgbench "${base[@]}" --env PGPASSWORD='the secret' -- -h 127.0.0.1 -U ci -i -q app > bench.txt 2>&1
is "pgbench with 20 clients" "$(guest "$pg" --entrypoint pgbench "${base[@]}" --env PGPASSWORD='the secret' -- -h 127.0.0.1 -U ci -c 20 -j 4 -t 50 app 2>&1 | tee -a bench.txt | grep 'actually processed')" "number of transactions actually processed: 1000/1000"
[ $bad = 0 ] && echo "all proofs hold" || { tail -5 server.txt; exit 1; }
