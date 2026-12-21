#!/usr/bin/env bash
# The mesh bed: three servers, a wire between them that the tests can break, the programs of one commit on each. Run on the computer
# that has ssh to the three (BatchMode, no root anywhere).
#
#   bash bed.sh build SHA [azproxy|azci|all]   the programs, on the build host (build.sh)
#   bash bed.sh up SHA10                       folders, keys, the wire (link.py) and an sshd of the bed on each server; the programs on n3
#   bash bed.sh run SUITE [TEST...]            SUITE is proxy, app or azci: mesh_SUITE.py on n3, detached; results in ~/mesh-bed/results
#   bash bed.sh wait [N]                       up to N times 10 seconds, until the suite has ended
#   bash bed.sh announce MESH.md "WHAT"        before a test with load: the line in MESH.md, and the permission for an hour
#   bash bed.sh table FILE                     the result rows of all suites, fetched, as a table in FILE
#   bash bed.sh down                           everything away: services, folders, ports; then it looks whether something is left
#
# On the public address of a server listens one program, the wire: TLS 1.3, a certificate of the bed on both sides, port 28443. The sshd
# of the bed listens on the loopback address of its server, takes one key made for this bed and forwards nothing. The programs live in a
# home of their own (~/mesh-bed/home), so no azproxy or azci that another person put on the server is touched. Every unit ends by
# itself after 12 hours. Nothing of the live services (azproxy.service, azrun.service, azci-listener.service) is read or changed, but the
# program of azproxy.service, which is copied as the old version.
set -euo pipefail
HOSTS=(azbuild-vps1 azbuild-vps2 azbuild-vps3)
IPS=(213.189.8.180 213.189.9.184 213.189.9.49)
CTL=${HOSTS[2]}
B=mesh-bed            # the folder of the bed below the home of each server
PUBLIC=28443
PORTS='[28080, 28081, 28444, 28022, 28023]'      # peer (redirect) port, spare, HTTPS, sshd, sshd with the home of the bed
FAULTY='[28080, 28081, 28444]'
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
on() { ssh -o BatchMode=yes -o ConnectTimeout=20 "$@"; }

up() {
  local sha=${1:?SHA10 of a build} i h n
  on "$CTL" "test -x ~/warm/mesh/out/$sha/azproxy" || { echo "no build $sha on $CTL"; exit 1; }
  for h in "${HOSTS[@]}"; do on "$h" "test ! -e ~/$B || { echo '$h: ~/$B is there: bash bed.sh down first'; exit 1; }"; done
  # keys: made on n3, each server gets its own; the key of the authority is deleted when the three certificates are signed
  on "$CTL" "set -e; umask 077; mkdir -p ~/$B/pki ~/$B/owner ~/$B/bin ~/$B/results; cd ~/$B/pki
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-384 -nodes -keyout ca.key -out ca.crt -days 7 -subj /CN=mesh-bed 2>/dev/null
    ssh-keygen -q -t ed25519 -N '' -C mesh-bed -f ../owner/ssh_key
    for n in n1 n2 n3; do mkdir \$n; cd \$n
      openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-384 -nodes -keyout link.key -out r.csr -subj /CN=\$n.mesh-bed 2>/dev/null
      printf 'subjectAltName=DNS:%s.mesh-bed\n' \$n > e; openssl x509 -req -in r.csr -CA ../ca.crt -CAkey ../ca.key -CAcreateserial -days 7 -extfile e -out link.crt 2>/dev/null
      rm r.csr e; cp ../ca.crt .; ssh-keygen -q -t ed25519 -N '' -C \$n -f host_key; cp ../../owner/ssh_key.pub authorized_keys; cd ..; done
    rm ca.key ca.srl"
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
run() { systemd-run --user --quiet --collect --unit="\$1" -p RuntimeMaxSec=12h -p StandardOutput=append:\$HOME/$B/\$1.log -p StandardError=append:\$HOME/$B/\$1.log "\${@:2}"; }
run mesh-bed-link /usr/bin/python3 -I \$HOME/$B/link.py \$HOME/$B/link.json
run mesh-bed-sshd /usr/sbin/sshd -D -e -f \$HOME/$B/sshd_28022.conf
run mesh-bed-sshd-home /usr/sbin/sshd -D -e -f \$HOME/$B/sshd_28023.conf
sleep 1; systemctl --user is-active mesh-bed-link mesh-bed-sshd mesh-bed-sshd-home | tr '\n' ' '; echo "$n up"
REMOTE
  done
  # the programs: the new ones of the build, the old azproxy as it runs live on n1 (copied, never touched)
  on "$CTL" "cp ~/warm/mesh/out/$sha/* ~/$B/bin/; echo $sha > ~/$B/bin/COMMIT"
  on "${HOSTS[0]}" 'cat /usr/local/bin/azproxy' | on "$CTL" "cat > ~/$B/bin/azproxy-old; chmod 755 ~/$B/bin/azproxy-old; sha256sum ~/$B/bin/azproxy-old | cut -c1-16"
  scp -q "$HERE"/*.py "$HERE"/*.c "$CTL:$B/"
  on "${HOSTS[0]}" 'cat ~/.local/bin/azci' | on "$CTL" "cat > ~/$B/bin/azci-old; chmod 755 ~/$B/bin/azci-old"
  # every server reaches the sshd of every other one through the wire
  on "$CTL" "cd ~/$B; for i in 1 2 3; do printf 'n%s ' \$i; printf '[127.0.1.%s]:28022 %s\n[127.0.1.%s]:28023 %s\n' \$i \"\$(cut -d' ' -f1,2 pki/n\$i/host_key.pub)\" \$i \"\$(cut -d' ' -f1,2 pki/n\$i/host_key.pub)\" >> owner/known_hosts
    ssh -F none -i owner/ssh_key -o IdentitiesOnly=yes -o UserKnownHostsFile=\$HOME/$B/owner/known_hosts -o BatchMode=yes -p 28022 127.0.1.\$i hostname; done"
}

down() {
  local h
  on "$CTL" "cd ~/$B 2>/dev/null && test -f mesh_app.py && python3 -B mesh_app.py clean" || true
  on "$CTL" "cd ~/$B 2>/dev/null && test -f mesh_azci.py && python3 -B mesh_azci.py clean" || true
  mkdir -p "$HERE/../../target/mesh-bed"; scp -qr "$CTL:$B/results" "$HERE/../../target/mesh-bed/" 2>/dev/null || true
  for h in "${HOSTS[@]}"; do on "$h" bash -s < "$HERE/down_host.sh"; done
}

case ${1:-} in
  build) scp -q "$HERE/build.sh" "$CTL:warm/mesh/build.sh"; on "$CTL" "bash ~/warm/mesh/build.sh ${2:?SHA} ${3:-all} > ~/warm/mesh/build.out 2>&1; tail -n 12 ~/warm/mesh/build.out" ;;
  up) up "${2:-}" ;;
  wire) # link.py again, after a change
    for h in "${HOSTS[@]}"; do scp -q "$HERE/link.py" "$h:$B/link.py"; on "$h" bash -s <<REMOTE
cd ~/$B; export XDG_RUNTIME_DIR=/run/user/\$(id -u)
python3 - <<P
import json
c = json.load(open("link.json")); c["faulty"] = $FAULTY; c["ssh"] = 28023; json.dump(c, open("link.json", "w"))
P
echo '{}' > faults.json; systemctl --user stop mesh-bed-link; sleep 1
systemd-run --user --quiet --collect --unit=mesh-bed-link -p RuntimeMaxSec=11h -p StandardOutput=append:\$HOME/$B/mesh-bed-link.log -p StandardError=append:\$HOME/$B/mesh-bed-link.log /usr/bin/python3 -I \$HOME/$B/link.py \$HOME/$B/link.json
sleep 1; systemctl --user is-active mesh-bed-link
REMOTE
    done ;;
  push) scp -q "$HERE"/*.py "$HERE"/*.c "$CTL:$B/" ;;
  run) # one suite at a time, detached on n3: a lost connection does not stop it, and nothing runs on this computer
    scp -q "$HERE"/*.py "$HERE"/*.c "$CTL:$B/"
    on "$CTL" "export XDG_RUNTIME_DIR=/run/user/\$(id -u); systemd-run --user --quiet --collect --unit=mesh-bed-suite -p RuntimeMaxSec=3h -p WorkingDirectory=/home/azbuild/$B -p StandardOutput=append:/home/azbuild/$B/results/${2:?suite}.log -p StandardError=append:/home/azbuild/$B/results/$2.log /usr/bin/python3 -B mesh_$2.py ${*:3}" ;;
  wait) on "$CTL" "export XDG_RUNTIME_DIR=/run/user/\$(id -u); for i in \$(seq ${2:-10}); do systemctl --user is-active -q mesh-bed-suite || { echo ended; break; }; sleep 10; done" ;;
  announce) # a load test says so before it starts: a line in MESH.md, and the permission for one hour
    printf '%s load test announced: %s\n' "$(date '+%F %H:%M')" "${3:?what}" >> "${2:?MESH.md}"; on "$CTL" "date +%s > ~/$B/announced" ;;
  table) on "$CTL" "cd ~/$B && python3 -B rows.py results" > "${2:?file}" ;;
  down) down ;;
  *) sed -n '2,13p' "$0"; exit 2 ;;
esac
