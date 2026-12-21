#!/usr/bin/env bash
# Runs ON a server of the bed: starts the wire and the two sshd of the bed again (bed.sh up, wire, heal). A server whose user manager was
# started again has lost them. `units.sh sshd` on the server: only the sshd of the programs.
set -eu
cd /home/azbuild/mesh-bed
XDG_RUNTIME_DIR=/run/user/$(id -u); export XDG_RUNTIME_DIR
run() { systemd-run --user --quiet --collect --unit="$1" -p RuntimeMaxSec=11h -p StandardOutput=append:/home/azbuild/mesh-bed/"$1".log -p StandardError=append:/home/azbuild/mesh-bed/"$1".log "${@:2}"; }
if [ "${1:-}" = sshd ]; then # only the sshd that azproxy and azci use, after a test had stopped it
  systemctl --user stop mesh-bed-sshd-home 2> /dev/null || true
  systemctl --user reset-failed mesh-bed-sshd-home 2> /dev/null || true
  run mesh-bed-sshd-home /usr/sbin/sshd -D -e -f /home/azbuild/mesh-bed/sshd_28023.conf
  sleep 0.5; exit 0
fi
echo '{}' > faults.json
systemctl --user stop mesh-bed-link mesh-bed-sshd mesh-bed-sshd-home 2> /dev/null || true
systemctl --user reset-failed mesh-bed-link mesh-bed-sshd mesh-bed-sshd-home 2> /dev/null || true
run mesh-bed-link /usr/bin/python3 -I /home/azbuild/mesh-bed/link.py /home/azbuild/mesh-bed/link.json
run mesh-bed-sshd /usr/sbin/sshd -D -e -f /home/azbuild/mesh-bed/sshd_28022.conf
run mesh-bed-sshd-home /usr/sbin/sshd -D -e -f /home/azbuild/mesh-bed/sshd_28023.conf
sleep 1
echo "$(hostname): $(systemctl --user is-active mesh-bed-link mesh-bed-sshd mesh-bed-sshd-home | tr '\n' ' ')"
