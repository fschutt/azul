#!/usr/bin/env bash
# Runs ON a server of the bed (bed.sh down sends it): stops the units of the bed, deletes the folder of the bed and says what is left.
# It touches /home/azbuild/mesh-bed and units whose names start with mesh-bed or are azproxy-meshbed.service, nothing else.
set -u
BED=/home/azbuild/mesh-bed
[ "$HOME" = /home/azbuild ] && [ -f "$BED/link.json" ] || { echo "$(hostname): no bed here"; exit 0; }
XDG_RUNTIME_DIR=/run/user/$(id -u); export XDG_RUNTIME_DIR
systemctl --user stop 'mesh-bed-*' azproxy-meshbed.service 2> /dev/null
systemctl --user reset-failed 'mesh-bed-*' azproxy-meshbed.service 2> /dev/null
rm -f "$XDG_RUNTIME_DIR/systemd/user/azproxy-meshbed.service" "$XDG_RUNTIME_DIR/systemd/user/default.target.wants/azproxy-meshbed.service"
systemctl --user daemon-reload
rm -rf /home/azbuild/mesh-bed
printf '%s: ' "$(hostname)"
ss -Hltnu | grep -E ':28[0-9]{3} ' || echo 'no port of the bed is open'
systemctl --user list-units --plain --no-legend 'mesh-bed-*' azproxy-meshbed.service
ls -d /home/azbuild/mesh-bed 2> /dev/null || true
