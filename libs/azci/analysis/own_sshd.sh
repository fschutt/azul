# own_sshd.sh: an ssh server for a proof, started by the user himself. The scripts of this folder read it with `.`:
#
#   . "$HERE/libs/azci/analysis/own_sshd.sh"
#   own_sshd "$W/ssh" 2411 || exit 1                    key: "$W/ssh/key"
#   own_sshd "$W/ssh" 2412 AZCI_CACHE_DIR=/some/folder  a second one with the same key; its sessions get this variable
#
# It listens on 127.0.0.1 only, and only the key of the folder opens it. The key stands in that folder and not in ~/.ssh/authorized_keys, so
# the ssh server of the machine does not know it, and nothing stays when the folder is gone. Every server ends with the script that started it.
OWN_SSHD_PIDS=""

own_sshd() { # own_sshd FOLDER PORT [NAME=VALUE]...
  local dir=$1 port=$2 server set i
  shift 2
  server=$(command -v sshd || echo /usr/sbin/sshd)
  [ -x "$server" ] || { echo "own_sshd: there is no sshd on this machine" >&2; return 1; }
  case "$dir" in *' '*) echo "own_sshd: a folder with a space does not work in sshd_config: $dir" >&2; return 1 ;; esac
  (umask 077 && mkdir -p "$dir") || return 1
  [ -f "$dir/key" ] || ssh-keygen -q -t ed25519 -N '' -f "$dir/key" || return 1
  [ -f "$dir/hostkey" ] || ssh-keygen -q -t ed25519 -N '' -f "$dir/hostkey" || return 1
  {
    printf '%s\n' "Port $port" "ListenAddress 127.0.0.1" "HostKey $dir/hostkey" "PidFile $dir/pid-$port" "AuthorizedKeysFile $dir/key.pub" \
      "PasswordAuthentication no" "KbdInteractiveAuthentication no" "UsePAM no" "StrictModes no" "AllowUsers $(id -un)"
    # sshd takes the first SetEnv line only, so all of them stand in one
    if [ $# -gt 0 ]; then printf 'SetEnv'; for set in "$@"; do printf ' "%s"' "$set"; done; printf '\n'; fi
  } > "$dir/config-$port"
  "$server" -f "$dir/config-$port" -E "$dir/log-$port" || { cat "$dir/log-$port" >&2; return 1; }
  # sshd writes the file a moment after it went to the background
  for i in 1 2 3 4 5 6 7 8 9 10; do [ -s "$dir/pid-$port" ] && break; sleep 0.5; done
  [ -s "$dir/pid-$port" ] || { echo "own_sshd: no server on port $port:" >&2; cat "$dir/log-$port" >&2; return 1; }
  OWN_SSHD_PIDS="$OWN_SSHD_PIDS $(cat "$dir/pid-$port")"
  trap own_sshd_stop EXIT
}

own_sshd_stop() {
  local pid
  # drop: a server that has ended by itself is not there to be stopped
  for pid in $OWN_SSHD_PIDS; do kill "$pid" 2> /dev/null || true; done
  OWN_SSHD_PIDS=""
}
