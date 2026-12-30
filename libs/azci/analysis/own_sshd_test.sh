#!/usr/bin/env bash
# own_sshd_test.sh: the ssh server of the proofs. It starts two real ones on 127.0.0.1 and logs in. Without an sshd on the machine it says so and ends green.
set -u
cd "$(dirname "$0")" || exit 1
command -v sshd > /dev/null || [ -x /usr/sbin/sshd ] || { echo "own_sshd_test: no sshd on this machine, so nobody tried it"; exit 0; }
W=$(mktemp -d) || exit 1
trap 'rm -r "$W"' EXIT
mkdir "$W/home"
fail=0
check() { if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: $2 instead of $3"; fail=1; fi; }
# The script that a proof is, in a shell of its own: the servers have to end with it.
cat > "$W/proof.sh" <<'P'
set -eu
. ./own_sshd.sh
W=$1
own_sshd "$W/ssh" "$2" || exit 3
own_sshd "$W/ssh" "$3" "AZCI_CACHE_DIR=$W/a folder" SECOND=two || exit 3
go() { ssh -F none -i "$W/ssh/key" -p "$1" -o BatchMode=yes -o StrictHostKeyChecking=accept-new -o "UserKnownHostsFile=$W/known" -o ConnectTimeout=10 "$(id -un)@127.0.0.1" "$2" 2> /dev/null; }
echo "first=$(go "$2" 'echo in')"
echo "second=$(go "$3" 'echo "$AZCI_CACHE_DIR $SECOND"')"
ssh-keygen -q -t ed25519 -N '' -f "$W/other"
ssh -F none -i "$W/other" -o IdentitiesOnly=yes -p "$2" -o BatchMode=yes -o StrictHostKeyChecking=accept-new -o "UserKnownHostsFile=$W/known" -o ConnectTimeout=10 "$(id -un)@127.0.0.1" true 2> /dev/null && echo "other-key=0" || echo "other-key=$?"
echo "pids=$OWN_SSHD_PIDS"
# one is gone before the end, as in mesh-smoke.sh
kill "$(cat "$W/ssh/pid-$3")"; sleep 1
P
one=$((20000 + $$ % 20000)); two=$((one + 1))
before=$(cat ~/.ssh/authorized_keys 2> /dev/null | cksum)
bash "$W/proof.sh" "$W" "$one" "$two" > "$W/said" || { echo "FAIL the proof ended with $?"; exit 1; }
said() { sed -n "s/^$1=//p" "$W/said"; }
check "the key of the folder opens it" "$(said first)" "in"
check "the variables reach the session" "$(said second)" "$W/a folder two"
check "another key is refused" "$(said other-key)" "255"
check "~/.ssh/authorized_keys is as before" "$(cat ~/.ssh/authorized_keys 2> /dev/null | cksum)" "$before"
check "it listens on 127.0.0.1 only" "$(grep -c '^ListenAddress 127.0.0.1$' "$W/ssh/config-$one")" "1"
sleep 1
alive=0; for pid in $(said pids); do kill -0 "$pid" 2> /dev/null && alive=$((alive + 1)); done
check "both ended with the script" "$alive" "0"
exit $fail
