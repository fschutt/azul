#!/usr/bin/env bash
# Runs ON a server of the bed (bed.sh down sends it): stops the units of the bed by their names, has wipe.sh delete the folder of the bed,
# and says what is left.
set -u
[ "$HOME" = /home/azbuild ] && [ -f /home/azbuild/mesh-bed/link.json ] || { echo "$(hostname): no bed here"; exit 0; }
XDG_RUNTIME_DIR=/run/user/1000; export XDG_RUNTIME_DIR
for u in mesh-bed-suite azproxy-meshbed mesh-bed-azci mesh-bed-azrun mesh-bed-link mesh-bed-sshd mesh-bed-sshd-home; do
  systemctl --user stop "$u.service" 2> /dev/null
  systemctl --user reset-failed "$u.service" 2> /dev/null
done
cp /home/azbuild/mesh-bed/wipe.sh /home/azbuild/mesh-bed-wipe.sh && bash /home/azbuild/mesh-bed-wipe.sh all
rm /home/azbuild/mesh-bed-wipe.sh
printf '%s: ' "$(hostname)"
ss -Hltnu | grep -E ':28[0-9]{3} ' || echo 'no port of the bed is open'
systemctl --user list-units --plain --no-legend 'mesh-bed-*' azproxy-meshbed.service
ls -d /home/azbuild/mesh-bed 2> /dev/null || true
