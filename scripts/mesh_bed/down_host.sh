#!/usr/bin/env bash
# Runs ON a server of the bed: sent by `bed.sh down`, or by itself when the time of the bed is up (mesh-bed-end). Stops the units of the bed by
# their names and no other process, keeps the result rows in ~/jobs/MESH/bed, has wipe.sh delete the folder of the bed, and looks whether something
# is left. The last line is `CLEAN name` (exit 0) or `LEFT name: what` (exit 1).
set -u
[ "$HOME" = /home/azbuild ] && [ "$(id -u)" = 1000 ] || { echo "LEFT $(hostname): this is for the user azbuild, nothing was looked at"; exit 1; }
XDG_RUNTIME_DIR=/run/user/1000; export XDG_RUNTIME_DIR
UNITS="mesh-bed-suite azproxy-meshbed mesh-bed-azci mesh-bed-azrun mesh-bed-link mesh-bed-sshd mesh-bed-sshd-home"
systemctl --user stop mesh-bed-end.timer 2> /dev/null # not the service: this may be it
for u in $UNITS; do
  systemctl --user stop "$u.service" 2> /dev/null
  systemctl --user reset-failed "$u.service" 2> /dev/null
done
if [ -n "$(ls -A /home/azbuild/mesh-bed/results 2> /dev/null)" ]; then mkdir -p /home/azbuild/jobs/MESH/bed && cp -a /home/azbuild/mesh-bed/results "/home/azbuild/jobs/MESH/bed/$(date +%F-%H%M%S)"; fi
[ -f /home/azbuild/mesh-bed-end.sh ] && rm /home/azbuild/mesh-bed-end.sh
if [ -f /home/azbuild/mesh-bed/wipe.sh ]; then
  cp /home/azbuild/mesh-bed/wipe.sh /home/azbuild/mesh-bed-wipe.sh && bash /home/azbuild/mesh-bed-wipe.sh all
  rm /home/azbuild/mesh-bed-wipe.sh
fi
left=()
for u in $UNITS; do state=$(systemctl --user is-active "$u.service"); case $state in inactive | unknown) ;; *) left+=("the unit $u is $state") ;; esac; done
state=$(systemctl --user is-active mesh-bed-end.timer); case $state in inactive | unknown) ;; *) left+=("the timer mesh-bed-end is $state") ;; esac
for f in /home/azbuild/mesh-bed /home/azbuild/mesh-bed-end.sh /home/azbuild/mesh-bed-wipe.sh /run/user/1000/systemd/user/azproxy-meshbed.service /run/user/1000/systemd/user/azproxy-meshbed.service.d \
  /run/user/1000/systemd/user/default.target.wants/azproxy-meshbed.service; do [ ! -e "$f" ] && [ ! -L "$f" ] || left+=("$f"); done
ports=$(ss -Hltnu) || left+=("the ports could not be looked at")
while read -r _ _ _ _ at _; do case $at in *:28[0-9][0-9][0-9]) left+=("the port $at") ;; esac; done <<< "$ports"
# a program of the bed that no unit holds (a line of ssh ends by itself when the sshd of the bed is gone): it is named, and nobody ends it here
of_the_bed() {
  local p
  for p in /proc/[0-9]*; do
    case "$(readlink "$p/exe" 2> /dev/null) $(tr '\0' ' ' 2> /dev/null < "$p/cmdline")" in */home/azbuild/mesh-bed/*) echo "the process ${p#/proc/}: $(tr '\0' ' ' 2> /dev/null < "$p/cmdline" | cut -c1-120)" ;; esac
  done
}
for _ in 1 2 3 4 5; do run=$(of_the_bed); [ -n "$run" ] || break; sleep 2; done
while read -r line; do [ -z "$line" ] || left+=("$line"); done <<< "$run"
if [ ${#left[@]} = 0 ]; then echo "CLEAN $(hostname)"; exit 0; fi
printf 'LEFT %s:' "$(hostname)"; printf ' %s;' "${left[@]}"; echo; exit 1
