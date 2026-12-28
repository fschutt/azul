#!/usr/bin/env python3
"""sysroot.py OUT: what engine/build.sh needs to build the engine for x86-64 and for ARM on one Linux computer of either processor, without root:

  OUT/x86_64, OUT/aarch64   the C and C++ libraries of Ubuntu 22.04, so the engine runs on every Linux with glibc 2.35 or newer
  OUT/bin/CPU-clang[++]     the clang of this computer (18 or newer) for that folder
  OUT/bin/run-CPU           starts a program of the other processor in qemu-user (the qemu-CPU of this computer, else the one of Ubuntu 24.04, unpacked
                            and not installed): whoever calls it chose to emulate
  OUT/debs                  the packages as they were fetched. With them the folder is made without a network

sysroot-packages.txt names each package with its version and SHA-256, so every build gets the same bytes. A folder that is there is not made again,
unless that list changed. Needs clang, lld and dpkg-deb.

sysroot.py pin: writes sysroot-packages.txt anew from the lists that Ubuntu signed. Needs gpgv and Ubuntu's archive key (packages gpgv and
ubuntu-keyring, on Debian ubuntu-archive-keyring).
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
# both keep every version that Ubuntu published
KEEPERS = ("https://snapshot.ubuntu.com/ubuntu/20261228T180000Z/{file}", "https://launchpad.net/ubuntu/+archive/primary/+files/{name}")
PINS = pathlib.Path(__file__).with_name("sysroot-packages.txt")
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


def pin():
    lines = [line for line in PINS.read_text().splitlines(keepends=True) if line.startswith("#")]
    for cpu, (arch, mirror) in UBUNTU.items():
        for suite, names in (("jammy", LIBRARIES), ("noble", ["qemu-user-static"])):
            found = packages(mirror, suite, arch) | packages(mirror, f"{suite}-updates", arch)
            lines += [f"{cpu} {name} {found[name]['Version']} {found[name]['SHA256']} {found[name]['Filename']}\n" for name in names]
    PINS.write_text("".join(lines))


def pinned():
    """{(processor, package): (version, sha256, file)}"""
    rows = [line.split() for line in PINS.read_text().splitlines() if line and not line.startswith("#")]
    return {(cpu, name): (version, digest, file) for cpu, name, version, digest, file in rows}


def package(debs, digest, file):
    kept = debs / file.rsplit("/", 1)[1]
    if kept.is_file() and hashlib.sha256(kept.read_bytes()).hexdigest() == digest:
        return kept
    problems = []
    for address in KEEPERS:
        try:
            data = get(address.format(file=file, name=kept.name))
        except OSError as error:
            problems.append(f"{address}: {error}")
            continue
        if hashlib.sha256(data).hexdigest() == digest:
            debs.mkdir(parents=True, exist_ok=True)
            part = kept.with_name(kept.name + ".part")
            part.write_bytes(data)
            part.rename(kept)
            return kept
        problems.append(f"{address}: another file than the pinned one")
    sys.exit(f"{kept.name}: " + "; ".join(problems))


def unpack(cpu, names, to, debs):
    rows = [(name, *pinned()[cpu, name]) for name in names]
    mark = to.with_name(to.name + ".made-from")
    text = "links inside\n" + "".join(f"{name} {version} {digest}\n" for name, version, digest, _ in rows)
    if to.exists() and mark.exists() and mark.read_text() == text:
        return
    made = to.with_name(to.name + ".part")
    shutil.rmtree(made, ignore_errors=True)
    made.mkdir(parents=True)
    for name, version, digest, file in rows:
        subprocess.run(["dpkg-deb", "-x", str(package(debs, digest, file)), str(made)], check=True)
        print(to.name, name, version, flush=True)
    for link in ("lib", "lib64"):  # Ubuntu's own base package makes these links
        if (made / "usr" / link).is_dir() and not (made / link).exists():
            (made / link).symlink_to(f"usr/{link}")
    for link in made.rglob("*"):  # /lib64/ld-linux-x86-64.so.2 names /lib/..., which is the loader of this computer
        if link.is_symlink() and os.readlink(link).startswith("/"):
            inside = made / os.readlink(link).lstrip("/")
            link.unlink()
            link.symlink_to(os.path.relpath(inside, link.parent.resolve()))
    shutil.rmtree(to, ignore_errors=True)
    made.rename(to)
    mark.write_text(text)


def program(path, text):
    path.write_text("#!/bin/sh\n" + text)
    path.chmod(0o755)


def main(argv):
    if len(argv) != 1:
        print(__doc__, file=sys.stderr)
        return 2
    ipv4_first()
    if argv == ["pin"]:
        pin()
        return 0
    if os.uname().sysname != "Linux" or os.uname().machine not in UBUNTU:
        sys.exit(f"this needs Linux on {' or '.join(UBUNTU)}")
    out = pathlib.Path(argv[0]).resolve()
    for cpu in UBUNTU:
        unpack(cpu, LIBRARIES, out / cpu, out / "debs")
    own = os.uname().machine
    (out / "bin").mkdir(exist_ok=True)
    for cpu in UBUNTU:
        for clang in ("clang", "clang++"):
            program(out / "bin" / f"{cpu}-{clang}", f'exec {clang} --target={cpu}-linux-gnu --sysroot={out}/{cpu} --gcc-install-dir={out}/{cpu}/usr/lib/gcc/{cpu}-linux-gnu/12 '
                    '-fuse-ld=lld -Wno-unused-command-line-argument "$@"\n')
        if cpu != own:
            emulator = shutil.which(f"qemu-{cpu}")
            if emulator is None:
                unpack(own, ["qemu-user-static"], out / "qemu", out / "debs")
                emulator = f"{out}/qemu/usr/bin/qemu-{cpu}-static"
            program(out / "bin" / f"run-{cpu}", f'exec {emulator} -L {out}/{cpu} "$@"\n')
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
