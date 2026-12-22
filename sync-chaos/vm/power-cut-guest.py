"""The guest half of power-cut.sh.

    power-cut-guest.py cut <data>     a's 200 files go up, b's first pass downloads them (the
                                      host cuts the power during it)
    power-cut-guest.py check <data>   after the reboot: every file of b is absent or exactly the
                                      drive's version; one more pass finishes; prints POWER-CUT OK
"""

import hashlib
import json
import os
import subprocess
import sys

from synchaos.remote import Remote


def refsync(*args):
    return subprocess.run([sys.executable, "-m", "synchaos.refsync", *args], check=False).returncode


def main():
    phase, data = sys.argv[1], sys.argv[2]
    a, b, remote = (os.path.join(data, x) for x in ("a", "b", "remote"))
    if phase == "cut":
        os.makedirs(os.path.join(a, "root", "big"), exist_ok=True)
        for i in range(200):
            with open(os.path.join(a, "root", "big", f"f{i:03d}.bin"), "wb") as f:
                f.write(os.urandom(256 * 1024))
        refsync("pair", "--root", f"{a}/root", "--state", f"{a}/state", "--remote", remote, "--device", "a")
        refsync("pair", "--root", f"{b}/root", "--state", f"{b}/state", "--remote", remote, "--device", "b")
        refsync("sync", "--state", f"{a}/state")
        os.sync()
        print("DOWNLOAD STARTED", flush=True)
        with open("/dev/console", "w") as console:
            console.write("DOWNLOAD STARTED\n")
        refsync("sync", "--state", f"{b}/state")
        return
    files = Remote(remote).snapshot()[1]
    bad = []
    root = os.path.join(b, "root")
    for key, entry in files.items():
        p = os.path.join(root, key)
        if not os.path.exists(p):
            continue
        with open(p, "rb") as f:
            if hashlib.sha256(f.read()).hexdigest() != entry["hash"]:
                bad.append(key)
    if bad:
        print("POWER-CUT FAIL: partial or empty files", json.dumps(bad[:10]), flush=True)
        return
    refsync("sync", "--state", f"{b}/state")
    left = [n for _, _, names in os.walk(root) for n in names if n.startswith(".azsync-tmp-")]
    count = sum(1 for k in files if os.path.exists(os.path.join(root, k)))
    if count == len(files) and not left:
        print("POWER-CUT OK", flush=True)
        with open("/dev/console", "w") as console:
            console.write("POWER-CUT OK\n")
    else:
        print(f"POWER-CUT FAIL: {count} of {len(files)} files, temp files {left[:5]}", flush=True)


if __name__ == "__main__":
    main()
