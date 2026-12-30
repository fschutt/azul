#!/usr/bin/env bash
# Runs ON a server of the bed. Every deletion of the bed is here and nowhere else, each one a full path written out, below
# /home/azbuild/mesh-bed or one of the two files of the unit azproxy-meshbed in the runtime folder of the user (id 1000).
#   wipe.sh proxy | unit-only | clock | app | azci | azci-jobs | owner | second | all
set -u
[ "$(id -u)" = 1000 ] || { echo "wipe.sh is for the user azbuild (id 1000)" >&2; exit 1; }
case $HOME in /home/azbuild | /home/azbuild/mesh-bed/home) ;; *) echo "wipe.sh is for the user azbuild" >&2; exit 1 ;; esac
XDG_RUNTIME_DIR=/run/user/1000; export XDG_RUNTIME_DIR
gone() { if [ -e "$1" ]; then echo "still there: $1" >&2; exit 1; fi; }
unit() {
  [ -f /run/user/1000/systemd/user/azproxy-meshbed.service ] && rm /run/user/1000/systemd/user/azproxy-meshbed.service
  [ -L /run/user/1000/systemd/user/default.target.wants/azproxy-meshbed.service ] && rm /run/user/1000/systemd/user/default.target.wants/azproxy-meshbed.service
  systemctl --user daemon-reload
}
clock() {
  [ -d /run/user/1000/systemd/user/azproxy-meshbed.service.d ] && rm -r /run/user/1000/systemd/user/azproxy-meshbed.service.d
  systemctl --user daemon-reload
}
case ${1:-} in
  unit-only) unit ;; # the program took its unit away (systemctl.shim)
  clock) clock ;;
  proxy) # the proxy of the bed: its state, its settings, its unit, its program, and the test sites that `azproxy remove` kept
    [ -d /home/azbuild/mesh-bed/home/azproxy-kept ] && rm -r /home/azbuild/mesh-bed/home/azproxy-kept
    [ -d /home/azbuild/mesh-bed/home/.local/share/azproxy-meshbed ] && rm -r /home/azbuild/mesh-bed/home/.local/share/azproxy-meshbed
    [ -d /home/azbuild/mesh-bed/home/.config ] && rm -r /home/azbuild/mesh-bed/home/.config
    [ -f /home/azbuild/mesh-bed/home/.local/bin/azproxy ] && rm /home/azbuild/mesh-bed/home/.local/bin/azproxy
    clock; unit
    gone /home/azbuild/mesh-bed/home/.local/share/azproxy-meshbed ;;
  app) # the app runner of the bed and what the test app wrote
    [ -d /home/azbuild/mesh-bed/run ] && rm -r /home/azbuild/mesh-bed/run
    [ -f /home/azbuild/mesh-bed/runs.log ] && rm /home/azbuild/mesh-bed/runs.log
    [ -f /home/azbuild/mesh-bed/azrun ] && rm /home/azbuild/mesh-bed/azrun
    gone /home/azbuild/mesh-bed/run ;;
  azci) # the azci of the bed: jobs, keys, network, checkout, caches, program
    [ -d /home/azbuild/mesh-bed/home/azci ] && rm -r /home/azbuild/mesh-bed/home/azci
    [ -d /home/azbuild/mesh-bed/home/azci-mesh ] && rm -r /home/azbuild/mesh-bed/home/azci-mesh
    [ -d /home/azbuild/mesh-bed/home/repo ] && rm -r /home/azbuild/mesh-bed/home/repo
    [ -d /home/azbuild/mesh-bed/home/.azlin ] && rm -r /home/azbuild/mesh-bed/home/.azlin
    [ -d /home/azbuild/mesh-bed/home/.wasmer ] && rm -r /home/azbuild/mesh-bed/home/.wasmer
    [ -f /home/azbuild/mesh-bed/home/.local/bin/azci ] && rm /home/azbuild/mesh-bed/home/.local/bin/azci
    [ -f /home/azbuild/mesh-bed/home/bed_key ] && rm /home/azbuild/mesh-bed/home/bed_key
    gone /home/azbuild/mesh-bed/home/azci-mesh ;;
  azci-jobs) # only the folders of the jobs, before a test that counts them
    [ -d /home/azbuild/mesh-bed/home/azci/jobs ] && rm -r /home/azbuild/mesh-bed/home/azci/jobs
    mkdir -p /home/azbuild/mesh-bed/home/azci/jobs ;;
  owner) # on n3: the folder of azproxy of the owner's computer, the pages and their versions
    [ -d /home/azbuild/mesh-bed/owner/azproxy ] && rm -r /home/azbuild/mesh-bed/owner/azproxy
    [ -d /home/azbuild/mesh-bed/owner/sites ] && rm -r /home/azbuild/mesh-bed/owner/sites
    [ -f /home/azbuild/mesh-bed/owner/versions.json ] && rm /home/azbuild/mesh-bed/owner/versions.json
    gone /home/azbuild/mesh-bed/owner/azproxy ;;
  second) # on n3: the second computer of the owner (tests split and second)
    [ -d /home/azbuild/mesh-bed/owner/azproxy-second ] && rm -r /home/azbuild/mesh-bed/owner/azproxy-second
    gone /home/azbuild/mesh-bed/owner/azproxy-second ;;
  all) # the end: the whole folder of the bed
    clock; unit
    cd /
    [ -d /home/azbuild/mesh-bed ] && rm -r /home/azbuild/mesh-bed
    gone /home/azbuild/mesh-bed ;;
  *) sed -n '2,4p' "$0"; exit 2 ;;
esac
exit 0
