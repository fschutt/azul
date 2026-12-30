#!/bin/bash
# Start (or repair) ydotoold so that REAL pointer and keyboard input can be
# replayed into a running azul window on Wayland - the one thing the E2E
# `mouse_move` / `key_down` ops cannot do, because they only write window
# state and never run the platform's own input handlers.
#
#   ./scripts/ydotool_start.sh          # start the daemon, self-test
#   ./scripts/ydotool_start.sh restart  # stop, then start
#   ./scripts/ydotool_start.sh stop     # stop it again
#
# Afterwards (ydotool 0.1.x syntax - the version Ubuntu/Mint ship), with the
# `export YDOTOOL_SOCKET=...` that the script prints at its end:
#   ydotool mousemove -- -10000 -10000  # relative; a big negative move parks it top-left
#   ydotool mousemove 960 540           # ... so this lands on (960, 540)
#   ydotool click 1                     # 1 left, 2 right, 3 middle (press + release)
#   ydotool type --key-delay 20 'text'
#   ydotool key Esc                     # key names, combos as ctrl+a
# The 0.1.x CLI cannot HOLD a button, so it cannot drag. The daemon itself
# replays any `struct input_event` a client writes to its socket, which can:
# scripts/ydotool_input.py speaks that directly (down / move / up / wheel).
#
# WHO MAY TYPE. Whoever can open the daemon's socket types and clicks in the
# session of the person at the screen. So the socket (0600) lies in a folder
# of this user (0700) below XDG_RUNTIME_DIR, e.g.
# /run/user/1000/azul-ydotool/socket. A socket in /tmp would be open to every
# account of the computer, and an account that puts one of its own there reads
# what a client types.
#
# Why a script: /dev/uinput is root-only, so the start needs sudo. The daemon
# itself runs as this user, with the one right to pass that lock, and of the
# devices it gets /dev/uinput only. `systemd-run` keeps it alive as a
# transient unit: a daemon started with a trailing `&` from an interactive
# helper dies with that shell and leaves a stale socket file behind.
#
# THE POINTER: KWin applies the pointer ACCELERATION profile to the virtual
# device like to any mouse, so a relative move of N pixels lands anywhere
# but N pixels away - one large "go to (x, y)" jump pins the cursor in a
# screen corner. The script gives THAT device a flat profile at neutral
# speed (1:1); the real mouse keeps its settings.
set -u

UNIT=ydotoold-azul
ME=$(id -u)

# The folder that systemd makes for each user at the login, closed to the others.
RUNTIME=${XDG_RUNTIME_DIR:-}
if [ -z "$RUNTIME" ] || [ "$(LC_ALL=C stat -c '%F %u %a' "$RUNTIME" 2>/dev/null)" != "directory $ME 700" ]; then
    echo "XDG_RUNTIME_DIR (${RUNTIME:-not set}) is no folder that only you can open." >&2
    echo "Start this in a terminal of your own session, and not with sudo in front." >&2
    exit 1
fi
FOLDER=$RUNTIME/azul-ydotool
SOCKET=$FOLDER/socket

if ! command -v ydotoold >/dev/null 2>&1; then
    echo "ydotoold is not installed (apt install ydotool)" >&2
    exit 1
fi

stop_daemon() {
    sudo systemctl stop "$UNIT.service" 2>/dev/null
    rm -f "$SOCKET"
    # Where this script listened for every account before 29 December 2026. A
    # daemon that is left from then can no longer be reached without the file.
    sudo rm -f /tmp/.ydotool_socket
}

case "${1:-}" in
    stop) stop_daemon; echo "ydotoold stopped"; exit 0 ;;
    restart) stop_daemon ;;
esac

if ! { systemctl is-active --quiet "$UNIT.service" && [ -S "$SOCKET" ]; }; then
    # Also ends a daemon of this name whose socket lies somewhere else.
    stop_daemon
    mkdir -p -m 0700 "$FOLDER" && chmod 0700 "$FOLDER" || exit 1
    echo "starting ydotoold as transient unit $UNIT (needs sudo)"
    sudo systemd-run --quiet --unit="$UNIT" --collect \
        --uid="$ME" --gid="$(id -g)" \
        -p AmbientCapabilities=CAP_DAC_OVERRIDE \
        -p CapabilityBoundingSet=CAP_DAC_OVERRIDE \
        -p NoNewPrivileges=yes \
        -p DevicePolicy=closed -p "DeviceAllow=/dev/uinput rw" \
        -p UMask=0177 \
        "$(command -v ydotoold)" --socket-path="$SOCKET" --socket-perm=0600 \
        || { echo "systemd-run did not start ydotoold, so there is no input service" >&2; exit 1; }
fi

for _ in $(seq 1 50); do [ -S "$SOCKET" ] && break; sleep 0.1; done
if [ ! -S "$SOCKET" ]; then
    echo "no socket at $SOCKET after 5s - is the daemon running? (journalctl -u $UNIT)" >&2
    exit 1
fi
rights=$(stat -c '%u %a' "$FOLDER" "$SOCKET" | tr '\n' ' ')
if [ "$rights" != "$ME 700 $ME 600 " ]; then
    stop_daemon
    echo "folder and socket have to be $ME 700 and $ME 600, and they are: $rights- stopped" >&2
    exit 1
fi

export YDOTOOL_SOCKET="$SOCKET"
if [[ "$(ydotool mousemove 0 0 2>&1)" != *'Using ydotoold backend'* ]]; then
    echo "the client still cannot reach the daemon (socket $SOCKET)" >&2
    exit 1
fi
echo "ydotoold running (unit $UNIT), only this user can open $SOCKET"
# Flat acceleration for the virtual device (see THE POINTER above).
dev=$(grep -l 'ydotoold virtual device' /sys/class/input/event*/device/name 2>/dev/null | head -1)
if [ -n "$dev" ]; then
    kdev=/org/kde/KWin/InputDevice/$(basename "$(dirname "$(dirname "$dev")")")
    if busctl --user introspect org.kde.KWin "$kdev" >/dev/null 2>&1; then
        busctl --user set-property org.kde.KWin "$kdev" org.kde.KWin.InputDevice \
            pointerAccelerationProfileFlat b true
        busctl --user set-property org.kde.KWin "$kdev" org.kde.KWin.InputDevice \
            pointerAcceleration d 0
        echo "pointer: flat 1:1 acceleration on $kdev"
    else
        echo "pointer: not KWin - check that the compositor does not accelerate the virtual device" >&2
    fi
fi
echo "export YDOTOOL_SOCKET=$SOCKET"
