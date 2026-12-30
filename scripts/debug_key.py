"""The key of an app's debug server, for every script that starts one and talks to it.

The debug server of an app reads files and drives the window for whoever holds its key, so it answers nobody without one. A script
makes the key, gives it to the app in the environment (`AZ_DEBUG_KEY`) and sends it with every request (`X-Azul-Key`):

    subprocess.Popen([app], env=dict(os.environ, AZ_BACKEND="headless", **debug_key.env(port)))
    debug_key.urlopen("http://127.0.0.1:%d/health" % port, timeout=5)

The key of one run is one key: a script started with `AZ_DEBUG_KEY` in its environment uses that one, so a shell script can start the
app and leave the talking to a Python script. The environment of a program is read by its own account only, its arguments by every
account of the computer: the key is never an argument, not even of `adb` (it goes in through its input).

The same for a shell script is scripts/debug_key.sh, for Node scripts/debug_key.mjs.
"""

import os
import re
import secrets
import subprocess
import urllib.parse
import urllib.request

VARIABLE = "AZ_DEBUG_KEY"
PORT_VARIABLE = "AZ_DEBUG"
HEADER = "X-Azul-Key"
# What an Android app reads as AZ_DEBUG_KEY: `debug.az.env` has no room for it (a property holds 91 characters).
PHONE_PROPERTY = "debug.az.debug_key"
THIS_COMPUTER = ("127.0.0.1", "localhost", "::1")

_made = None
# Without the proxies of the environment: the key stays on this computer.
_opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def key():
    """The key of this run: the one in the environment, else one made now and kept."""
    global _made
    given = os.environ.get(VARIABLE)
    if given is not None:
        if not re.fullmatch(r"[0-9a-f]{32}", given):
            raise SystemExit("%s is no key: it has 32 digits, 0-9 and a-f" % VARIABLE)
        return given
    if _made is None:
        _made = secrets.token_hex(16)
    return _made


def env(port):
    """The two variables that start the debug server of an app on `port` with the key of this run."""
    return {PORT_VARIABLE: str(port), VARIABLE: key()}


def simulator_env(port):
    """`env(port)` for `xcrun simctl launch`, which hands on what begins with SIMCTL_CHILD_."""
    return {"SIMCTL_CHILD_" + name: value for name, value in env(port).items()}


def urlopen(request, **more):
    """`urllib.request.urlopen` with the key. Any other computer is refused before a byte is sent, and a redirect does not carry the
    key on."""
    if isinstance(request, str):
        request = urllib.request.Request(request)
    host = urllib.parse.urlsplit(request.full_url).hostname
    if host not in THIS_COMPUTER:
        raise ValueError("the key of the debug server does not go to %s" % host)
    request.add_unredirected_header(HEADER, key())
    return _opener.open(request, **more)


def give_to_phone(adb):
    """Gives the key to the next start of an app on the Android phone behind `adb` (the command before its subcommand, a list)."""
    order = "setprop %s %s\n" % (PHONE_PROPERTY, key())
    done = subprocess.run(list(adb) + ["shell"], input=order.encode("ascii"), capture_output=True, timeout=90)
    if done.returncode != 0:
        raise RuntimeError("the phone did not take the key of the debug server: %s" % done.stderr.decode("utf-8", "replace").strip())
