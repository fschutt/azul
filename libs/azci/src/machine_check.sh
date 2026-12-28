# What azci asks a Linux machine about itself. It reads and changes nothing, needs no root, and leaves out what it cannot read:
# a line that is missing means "not known". `azci check --machine` runs it here or over ssh, and `machine_check.rs` reads the lines.
say() { printf 'AZ-%s=%s\n' "$1" "$(printf '%s' "$2" | tr -d '\000-\037' | cut -c1-300)"; }
has() { command -v "$1" >/dev/null 2>&1; }
say system linux
say name "$( (. /etc/os-release && printf '%s' "$PRETTY_NAME") 2>/dev/null)"
say processor "$(uname -m)"
has nproc && say cores "$(nproc)"
[ -r /proc/meminfo ] && say memory-kb "$(sed -n 's/^MemTotal: *\([0-9]*\) kB/\1/p' /proc/meminfo)" && say memory-free-kb "$(sed -n 's/^MemAvailable: *\([0-9]*\) kB/\1/p' /proc/meminfo)"
say disk-free-kb "$(df -Pk "$HOME" 2>/dev/null | awk 'NR==2 {print $4}')"
[ "$(id -u)" = 0 ] && say rights administrator || say rights user
port=22
if [ -n "${SSH_CONNECTION:-}" ]; then
  say came ssh
  port=${SSH_CONNECTION##* }
else
  say came console
fi
# the ways in that the ssh server offers, as somebody without a key sees them: no way in is tried
if has ssh; then
  offered=$(LC_ALL=C ssh -n -F /dev/null -o BatchMode=yes -o PreferredAuthentications=none -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o GlobalKnownHostsFile=/dev/null -o ConnectTimeout=5 -p "$port" "$(id -un)@127.0.0.1" true 2>&1)
  case $offered in
    *'Permission denied ('*) say ssh-ways "$(printf '%s\n' "$offered" | sed -n 's/.*Permission denied (\([a-z,-]*\)).*/\1/p' | tail -n 1)" ;;
    *'onnection refused'*) say ssh-ways none ;;
  esac
fi
if has ss; then
  say listens "$(ss -Hltn 2>/dev/null | awk '{print $4}' | grep -Ev '^(127\.|\[::1\]|\[::ffff:127\.)' | sed 's/.*://' | sort -un | tr '\n' ' ')"
fi
if [ -r /sys/kernel/security/lsm ]; then say walls "$(cat /sys/kernel/security/lsm)"; fi
# the features of the processor on x86; on ARM the kernel has the device when it can
if grep -Eqw 'vmx|svm' /proc/cpuinfo 2>/dev/null || [ -e /dev/kvm ]; then say machines yes; elif [ -r /proc/cpuinfo ]; then say machines no; fi
if has systemctl; then
  systemctl --user show-environment >/dev/null 2>&1 && say user-service yes || say user-service no
fi
if has loginctl; then say lingers "$(loginctl show-user "$(id -un)" -p Linger --value 2>/dev/null)"; fi
here=''
for name in git cc clang cargo node python3 docker tar curl; do has "$name" && here="$here $name"; done
say programs "$here"
if [ -x "$HOME/.local/bin/azci" ] || has azci; then say azci here; else say azci missing; fi
say end yes
