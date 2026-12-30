#!/usr/bin/env bash
# The mesh bed: three servers, a wire between them that the tests can break, the programs of one commit on each. Run on the computer
# that has ssh to the three (BatchMode, no root anywhere).
#
#   bash bed.sh all SHA FOLDER [SUITE[:TEST,...]...]  the whole course (suites proxy and app): programs, up, the suites, the table in FOLDER, down; ends with 0 green, 1 red
#                                              (or something is left on a server), 2 partly. The small form is `proxy:join,second` with MESH_BED_LIMIT=1h
#   bash bed.sh build SHA [azproxy|azci|all]   the programs, on the third host (build.sh); `all` takes the ones of the end run when they are there
#   bash bed.sh up SHA10                       folders, keys, the wire (link.py) and an sshd of the bed on each server; the programs on n3
#   bash bed.sh run SUITE [TEST...]            SUITE is proxy, app or azci: mesh_SUITE.py on n3, detached; results in ~/mesh-bed/results
#   bash bed.sh wait [N]                       up to N times 10 seconds, until the suite has ended; ends with 0 green, 1 red, 2 partly, 3 it still runs
#   bash bed.sh announce MESH.md "WHAT"        before a test with load: the line in MESH.md, and the permission for an hour
#   bash bed.sh table FILE                     the result rows of all suites, fetched, as a table in FILE
#   bash bed.sh heal                           starts the wire and the sshd of the bed again
#   bash bed.sh down                           everything away: services, folders, ports; each server says CLEAN, or LEFT and what; ends with 0 when all three are clean
#
# On the public address of a server listens one program, the wire: TLS 1.3, a certificate of the bed on both sides, port 28443. The sshd
# of the bed listens on the loopback address of its server, takes one key made for this bed and forwards nothing. The programs live in a
# home of their own (~/mesh-bed/home), so no azproxy or azci that another person put on the server is touched. Every unit ends by
# itself, and MESH_BED_LIMIT (5h) after `up` each server takes the whole bed away without this computer (mesh-bed-end, down_host.sh). `up` refuses
# while a job of the queue runs on one of the three (MESH_BED_BESIDE=yes for a try of the scripts). Nothing of the live
# services (azproxy.service, azrun.service, azci-listener.service) is read or changed.
set -euo pipefail
export LC_ALL=C   # `[0-9]` below is the ten digits only; in en_US.UTF-8 bash takes the digits of other writings too
read -r -a HOSTS <<< "${MESH_BED_HOSTS:-azbuild-vps1 azbuild-vps2 azbuild-vps4}" # three names of the ssh configuration; the third plays the owner's computer, builds the programs, and has no live site
IPS=()
for h in "${HOSTS[@]}"; do IPS+=("$(ssh -G "$h" 2> /dev/null | awk '$1 == "hostname" { print $2; exit }')"); done
CTL=${HOSTS[2]}
LIMIT=${MESH_BED_LIMIT:-5h}
[[ $LIMIT =~ ^[1-9][0-9]?(h|min)$ ]] || { echo "MESH_BED_LIMIT is a time as 5h or 40min"; exit 2; }
B=mesh-bed            # the folder of the bed below the home of each server
PUBLIC=28443
PORTS='[28080, 28081, 28444, 28022, 28023]'      # peer (redirect) port, spare, HTTPS, sshd, sshd with the home of the bed
FAULTY='[28080, 28081, 28444]'
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
on() { ssh -o BatchMode=yes -o ConnectTimeout=20 "$@"; }

# the bed never stands beside a job of the queue: its cuts and visitors would be in the numbers of the other, and the other way round
calm() {
  local h n; [ "${MESH_BED_BESIDE:-}" = yes ] && return 0
  for h in "${HOSTS[@]}"; do
    n=$(on "$h" 'bin/q ls | grep -c " runs "; true') || { echo "$h: the queue does not answer"; return 1; }
    [ "$n" = 0 ] || { echo "$h: $n jobs of the queue run there: the bed waits until they have ended"; return 1; }
  done
}

# the folder on n3 that has the programs of a commit: built for the bed, or by the end run
programs() { on "$CTL" "for d in ~/warm/mesh/out/$1 ~/end-run/$1/set/azproxy; do if [ -x \$d/azproxy ] && [ -x \$d/azproxy-owner ] && [ -x \$d/azrun ]; then echo \$d; exit 0; fi; done; exit 1"; }

# a bed that stands is another run's, or was left behind: nobody builds over it, and `all` does not take it away
vacant() { local h; for h in "${HOSTS[@]}"; do on "$h" "test ! -e ~/$B || { echo '$h: ~/$B is there: bash bed.sh down first'; exit 1; }" || return 1; done; }

up() {
  local sha=${1:?SHA10 of a build} from i h n
  calm || exit 1
  from=$(programs "$sha") || { echo "no build $sha on $CTL"; exit 1; }
  vacant || exit 1
  # what takes the bed away is there before the bed: a server that loses this computer in the middle is clean by itself
  for h in "${HOSTS[@]}"; do
    on "$h" "umask 077; mkdir ~/$B"; scp -q "$HERE/wipe.sh" "$h:$B/wipe.sh"; scp -q "$HERE/down_host.sh" "$h:mesh-bed-end.sh"
    on "$h" "XDG_RUNTIME_DIR=/run/user/\$(id -u) systemd-run --user --quiet --collect --unit=mesh-bed-end --on-active=$LIMIT bash /home/azbuild/mesh-bed-end.sh"
  done
  # keys: made on n3, each server gets its own; the key of the authority is deleted when the three certificates are signed
  on "$CTL" "set -e; umask 077; mkdir -p ~/$B/pki ~/$B/owner ~/$B/bin ~/$B/results; cd ~/$B/pki
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-384 -nodes -keyout ca.key -out ca.crt -days 7 -subj /CN=mesh-bed 2>/dev/null
    ssh-keygen -q -t ed25519 -N '' -C mesh-bed -f ../owner/ssh_key
    for n in n1 n2 n3; do mkdir \$n; cd \$n
      openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-384 -nodes -keyout link.key -out r.csr -subj /CN=\$n.mesh-bed 2>/dev/null
      printf 'subjectAltName=DNS:%s.mesh-bed\n' \$n > e; openssl x509 -req -in r.csr -CA ../ca.crt -CAkey ../ca.key -CAcreateserial -days 7 -extfile e -out link.crt 2>/dev/null
      cp ../ca.crt .; ssh-keygen -q -t ed25519 -N '' -C \$n -f host_key; cp ../../owner/ssh_key.pub authorized_keys; cd ..; done
    rm /home/azbuild/mesh-bed/pki/ca.key"
  for i in 0 1 2; do
    h=${HOSTS[$i]}; n=n$((i + 1))
    on "$CTL" "tar -C ~/$B/pki/$n -cf - ." | on "$h" "umask 077; mkdir -p ~/$B/home ~/$B/shim && tar -C ~/$B -xf -"
    scp -q "$HERE/link.py" "$h:$B/link.py"; scp -q "$HERE/systemctl.shim" "$h:$B/shim/systemctl"
    on "$h" "bash -s" <<REMOTE
set -euo pipefail
umask 077; cd ~/$B; export XDG_RUNTIME_DIR=/run/user/\$(id -u)
cat > link.json <<J
{"me": "$n", "port": $PUBLIC, "ports": $PORTS, "faulty": $FAULTY, "ssh": 28023,
 "nodes": {"n1": {"ip": "${IPS[0]}", "lo": "127.0.1.1"}, "n2": {"ip": "${IPS[1]}", "lo": "127.0.1.2"}, "n3": {"ip": "${IPS[2]}", "lo": "127.0.1.3"}}}
J
echo '{}' > faults.json
for p in 28022 28023; do cat > sshd_\$p.conf <<C
Port \$p
ListenAddress 127.0.1.$((i + 1))
HostKey \$HOME/$B/host_key
PidFile \$HOME/$B/sshd_\$p.pid
AuthorizedKeysFile \$HOME/$B/authorized_keys
AuthenticationMethods publickey
UsePAM no
PasswordAuthentication no
KbdInteractiveAuthentication no
AllowUsers \$(id -un)
AllowTcpForwarding no
AllowAgentForwarding no
AllowStreamLocalForwarding no
X11Forwarding no
PermitTunnel no
Subsystem sftp internal-sftp
MaxStartups 100
MaxSessions 100
C
done
chmod 755 shim/systemctl
echo "SetEnv HOME=\$HOME/$B/home PATH=\$HOME/$B/shim:\$HOME/$B/home/.local/bin:/usr/bin:/bin AZCI_SERVICE=off AZCI_HOME=\$HOME/$B/home/azci AZCI_MESH_HOME=\$HOME/$B/home/azci-mesh" >> sshd_28023.conf
# (no semicolons above: sshd reads one directive a line)
REMOTE
    on "$h" bash -s < "$HERE/units.sh"
  done
  # the programs of the build
  on "$CTL" "cp $from/* ~/$B/bin/; echo $sha > ~/$B/bin/COMMIT"
  scp -q "$HERE"/*.py "$HERE"/*.c "$CTL:$B/"
  # every server reaches the sshd of every other one through the wire
  on "$CTL" "cd ~/$B; for i in 1 2 3; do printf 'n%s ' \$i; printf '[127.0.1.%s]:28022 %s\n[127.0.1.%s]:28023 %s\n' \$i \"\$(cut -d' ' -f1,2 pki/n\$i/host_key.pub)\" \$i \"\$(cut -d' ' -f1,2 pki/n\$i/host_key.pub)\" >> owner/known_hosts
    ssh -F none -i owner/ssh_key -o IdentitiesOnly=yes -o UserKnownHostsFile=\$HOME/$B/owner/known_hosts -o BatchMode=yes -p 28022 127.0.1.\$i hostname; done"
}

down() {
  local h c bad=0
  on "$CTL" "cd ~/$B 2>/dev/null && test -f mesh_app.py && python3 -B mesh_app.py clean" || true
  on "$CTL" "cd ~/$B 2>/dev/null && test -f mesh_azci.py && python3 -B mesh_azci.py clean" || true
  mkdir -p "$HERE/../../target/mesh-bed"; scp -qr "$CTL:$B/results" "$HERE/../../target/mesh-bed/" 2>/dev/null || true
  for h in "${HOSTS[@]}"; do
    c=0; on "$h" bash -s < "$HERE/down_host.sh" || c=$?
    [ $c = 0 ] || bad=1
    [ $c != 255 ] || echo "LEFT $h: it is not reached; it takes the bed away by itself $LIMIT after the start"
  done
  return $bad
}

case ${1:-} in
  build) scp -q "$HERE/build.sh" "$CTL:warm/mesh/build.sh"; on "$CTL" "bash ~/warm/mesh/build.sh ${2:?SHA} ${3:-all} > ~/warm/mesh/build.out 2>&1; c=\$?; tail -n 12 ~/warm/mesh/build.out; exit \$c" ;;
  up) up "${2:-}" ;;
  all)
    sha=${2:?SHA}; out=${3:?FOLDER}; shift 3; [ $# -gt 0 ] || set -- proxy app
    s10=${sha:0:10}; worst=0; mkdir -p "$out"; calm || exit 1; vacant || exit 1
    programs "$s10" || bash "$0" build "$sha" azproxy
    trap 'c=$?; trap - EXIT; bash "$0" table "$out/table.md" || c=1; bash "$0" down || { echo "something is left, see above"; c=1; }; exit $c' EXIT
    bash "$0" up "$s10"
    for s in "$@"; do
      tests=; case $s in *:*) tests=${s#*:}; s=${s%%:*} ;; esac
      # shellcheck disable=SC2086 # each test is a word of its own
      bash "$0" run "$s" ${tests//,/ }; c=3
      for i in $(seq 120); do # 255: the line to the server was gone, the suite goes on there
        on "$CTL" "date +%s > ~/$B/announced" || echo "$CTL is not reached, once more after the wait"
        c=0; bash "$0" wait 20 || c=$?; case $c in 3) ;; 255) sleep 20 ;; *) break ;; esac
      done
      echo "suite $s ends with $c"; case $c in 0) ;; 2) [ $worst = 1 ] || worst=2 ;; *) worst=1 ;; esac
    done
    exit $worst ;;
  heal) # link.py again (after a change), and the units on every server (after its user manager was started again)
    for h in "${HOSTS[@]}"; do scp -q "$HERE/link.py" "$h:$B/link.py"; on "$h" bash -s < "$HERE/units.sh"; done ;;
  push) scp -q "$HERE"/*.py "$HERE"/*.c "$CTL:$B/" ;;
  run) # one suite at a time, detached on n3: a lost connection does not stop it, and nothing runs on this computer
    scp -q "$HERE"/*.py "$HERE"/*.c "$HERE/units.sh" "$CTL:$B/"
    for h in "${HOSTS[@]}"; do scp -q "$HERE/wipe.sh" "$h:$B/wipe.sh"; scp -q "$HERE/systemctl.shim" "$h:$B/shim/systemctl"; done
    on "$CTL" "export XDG_RUNTIME_DIR=/run/user/\$(id -u); systemd-run --user --quiet --collect --unit=mesh-bed-suite -p RuntimeMaxSec=3h -p WorkingDirectory=/home/azbuild/$B -p StandardOutput=append:/home/azbuild/$B/results/${2:?suite}.log -p StandardError=append:/home/azbuild/$B/results/$2.log /usr/bin/python3 -B mesh_$2.py ${*:3}" ;;
  wait) on "$CTL" "export XDG_RUNTIME_DIR=/run/user/\$(id -u); for i in \$(seq ${2:-10}); do systemctl --user is-active -q mesh-bed-suite || {
      l=\$(ls -t ~/$B/results/*.log | head -n 1); v=\$(tail -n 1 \"\$l\"); echo \"ended \${l##*/}: \$v\"; case \$v in 'VERDICT green '*) exit 0 ;; 'VERDICT partly '*) exit 2 ;; *) exit 1 ;; esac; }; sleep 10; done; echo 'it still runs'; exit 3" ;;
  announce) # a load test says so before it starts: a line in MESH.md, and the permission for one hour
    printf '%s load test announced: %s\n' "$(date '+%F %H:%M')" "${3:?what}" >> "${2:?MESH.md}"; on "$CTL" "date +%s > ~/$B/announced" ;;
  table) on "$CTL" "cd ~/$B && python3 -B rows.py results" > "${2:?file}" ;;
  down) down ;;
  *) sed -n '2,17p' "$0"; exit 2 ;;
esac
