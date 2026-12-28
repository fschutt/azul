#!/usr/bin/env python3
"""sysroot.py OUT: what engine/build.sh needs to build the engine for x86-64 and for ARM on one Linux computer of either processor, without root:

  OUT/x86_64, OUT/aarch64   the C and C++ libraries of Ubuntu 22.04, so the engine runs on every Linux with glibc 2.35 or newer
  OUT/bin/CPU-clang[++]     the clang of this computer (18 or newer) for that folder
  OUT/bin/run-CPU           starts a program of the other processor in qemu-user (the qemu-CPU of this computer, else the one of Ubuntu 24.04, unpacked
                            and not installed): whoever calls it chose to emulate

The package lists are checked with the archive key of Ubuntu, each package with the SHA-256 of its list. A folder that is there is not made again.
Needs clang, lld, dpkg-deb, gpgv and Ubuntu's archive key (packages gpgv and ubuntu-keyring; on Debian ubuntu-archive-keyring).
"""
import gzip
import hashlib
import os
import pathlib
import re
import shutil
import socket
import subprocess
import sys
import urllib.request

KEYS = "/usr/share/keyrings/ubuntu-archive-keyring.gpg"
# processor: its name at Ubuntu, and the mirror that has it
UBUNTU = {"x86_64": ("amd64", "http://archive.ubuntu.com/ubuntu"), "aarch64": ("arm64", "http://ports.ubuntu.com/ubuntu-ports")}
LIBRARIES = "libc6 libc6-dev linux-libc-dev libgcc-s1 libgcc-12-dev libstdc++-12-dev libstdc++6 libcrypt1 libcrypt-dev libgomp1 libitm1 libatomic1".split()


def ipv4_first():
    """A server without an IPv6 route waits for minutes on the first address of the mirror."""
    every = socket.getaddrinfo
    socket.getaddrinfo = lambda *a, **k: sorted(every(*a, **k), key=lambda found: found[0] != socket.AF_INET)


def get(url):
    with urllib.request.urlopen(url, timeout=120) as answer:
        return answer.read()


def packages(base, suite, arch):
    if not shutil.which("gpgv") or not os.path.exists(KEYS):
        sys.exit(f"sysroot.py: gpgv and {KEYS} have to be there, to check what Ubuntu signed (packages gpgv and ubuntu-keyring, on Debian ubuntu-archive-keyring)")
    signed = subprocess.run(["gpgv", "--keyring", KEYS, "--output", "-", "-"], input=get(f"{base}/dists/{suite}/InRelease"), check=True, capture_output=True)
    sums = {m[2]: m[1] for m in re.finditer(r"^ ([0-9a-f]{64}) +\d+ (\S+)$", signed.stdout.decode(), re.M)}
    found = {}
    for part in ("main", "universe"):
        name = f"{part}/binary-{arch}/Packages.gz"
        data = get(f"{base}/dists/{suite}/{name}")
        if hashlib.sha256(data).hexdigest() != sums[name]:
            sys.exit(f"{base} {suite} {name}: not the list that Ubuntu signed")
        for block in gzip.decompress(data).decode().split("\n\n"):
            fields = dict(re.findall(r"^(Package|Filename|SHA256|Version): (.*)$", block, re.M))
            if fields:
                found[fields["Package"]] = fields
    return found


def unpack(base, suite, arch, names, to):
    if to.exists():
        return
    found = packages(base, suite, arch) | packages(base, f"{suite}-updates", arch)
    made = to.with_name(to.name + ".part")
    shutil.rmtree(made, ignore_errors=True)
    made.mkdir(parents=True)
    for name in names:
        data = get(f"{base}/{found[name]['Filename']}")
        if hashlib.sha256(data).hexdigest() != found[name]["SHA256"]:
            sys.exit(f"{name}: not the package of the list")
        subprocess.run(["dpkg-deb", "-x", "/dev/stdin", str(made)], input=data, check=True)
        print(to.name, name, found[name]["Version"], flush=True)
    for link in ("lib", "lib64"):  # Ubuntu's own base package makes these links
        if (made / "usr" / link).is_dir() and not (made / link).exists():
            (made / link).symlink_to(f"usr/{link}")
    made.rename(to)


def program(path, text):
    path.write_text("#!/bin/sh\n" + text)
    path.chmod(0o755)


def main(argv):
    if len(argv) != 1:
        print(__doc__, file=sys.stderr)
        return 2
    if os.uname().sysname != "Linux" or os.uname().machine not in UBUNTU:
        sys.exit(f"this needs Linux on {' or '.join(UBUNTU)}")
    out = pathlib.Path(argv[0]).resolve()
    ipv4_first()
    for cpu, (arch, mirror) in UBUNTU.items():
        unpack(mirror, "jammy", arch, LIBRARIES, out / cpu)
    own = os.uname().machine
    arch, mirror = UBUNTU[own]
    (out / "bin").mkdir(exist_ok=True)
    for cpu in UBUNTU:
        for clang in ("clang", "clang++"):
            program(out / "bin" / f"{cpu}-{clang}", f'exec {clang} --target={cpu}-linux-gnu --sysroot={out}/{cpu} --gcc-install-dir={out}/{cpu}/usr/lib/gcc/{cpu}-linux-gnu/12 '
                    '-fuse-ld=lld -Wno-unused-command-line-argument "$@"\n')
        if cpu != own:
            emulator = shutil.which(f"qemu-{cpu}")
            if emulator is None:
                unpack(mirror, "noble", arch, ["qemu-user-static"], out / "qemu")
                emulator = f"{out}/qemu/usr/bin/qemu-{cpu}-static"
            program(out / "bin" / f"run-{cpu}", f'exec {emulator} -L {out}/{cpu} "$@"\n')
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
