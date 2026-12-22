#!/usr/bin/env python3
"""power_cut_engine.py: cuts the power of a computer that gets many small files with the engine AzDrive runs.

    power_cut_engine.py --work DIR --bench azsync_bench --server versitygw --kernel vmlinuz --modules /lib/modules/VERSION
                        [--fs ext4|btrfs] [--files 20000] [--cuts 50] [--within 40] [--seed 1] [--port 39500]
                        [--hours 3] [--leave-gb 5] [--forget-syncs yes]

Computer `a` (this one) sends the files to an encrypted drive in an S3 server here. Computer `b` is a QEMU guest with
nothing but a kernel, busybox and azsync_bench; it gets them. At a random moment the guest is ended with SIGKILL: what
it had not written to its disk is gone, as in a power cut. (What the disk itself had been given stays: a disk that
loses its own cache is not played.) Then the guest starts again from the same disk, and before its next pass:

  1. every file that the state calls complete (the base, and the steps that landed after it) is there and whole;
  2. no name holds an empty, short or wrong file, whether the state knows it or not;
  3. a pass of `a` finds nothing to get, nothing to send and no file less: nothing of `b` went over a good version.

The next pass goes on where the cut one stopped and is cut as well. A pass that ends by itself must say that it sent
nothing; the power goes within three seconds after it, and then all files must be there. Then a new disk.

--forget-syncs yes is the control: the guest's fsync and fdatasync do nothing, and the drill must find faults. A drill
that finds none then proves nothing.

Needs on the host: qemu-system-x86_64 and /dev/kvm, busybox (static), cpio, zstd, strip, mkfs of the file system, gcc
for the control. No root. Exit 0: every cut was clean; 1: a fault (DIR keeps the disk and the state); 2: could not run.
"""

import argparse
import hashlib
import json
import os
import random
import secrets
import shutil
import socket
import subprocess
import sys
import tarfile
import time

INIT = """#!/bin/busybox sh
/bin/busybox --install -s /bin
export PATH=/bin
mkdir -p /proc /sys /dev /data /tmp
mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev
exec >/dev/ttyS0 2>&1 </dev/null
for p in $(cat /proc/cmdline); do case "$p" in fs=*) FS=${p#fs=};; preload=*) PRE=${p#preload=};; esac; done
for m in xor raid6_pq libblake2b btrfs; do [ "$FS" = btrfs ] && [ -f /modules/$m.ko ] && insmod /modules/$m.ko; done
ip link set lo up; ip addr add 10.0.2.15/24 dev eth0; ip link set eth0 up; ip route add default via 10.0.2.2
mount -t "$FS" /dev/vda /data || { echo "DRILL NO-MOUNT"; sleep 1000; }
mkdir -p /tmp/r/state /data/home/b/folder
[ -d /data/home/b/state ] && cp -r /data/home/b/state /tmp/r/
(cd /data/home/b/folder && find . -type f -exec sha256sum {} +) > /tmp/r/sums
tar -C /tmp/r -cf /dev/vdb . && sync
cp /seed/place.json /seed/keyring.json /data/home/ && sync
echo "DRILL CHECKED"
read go < /dev/ttyS0
echo "DRILL STARTED"
if [ -n "$PRE" ]; then export LD_PRELOAD=/lib/forget.so; fi
/bin/azsync_bench pass --home /data/home --device b --folder /data/home/b/folder > /tmp/out 2> /tmp/err
echo "DRILL DONE $(tail -n 1 /tmp/out) $(tail -c 300 /tmp/err | tr '\\n' ' ')"
sleep 100000
"""

FORGET = "int fsync(int f){(void)f;return 0;}\nint fdatasync(int f){(void)f;return 0;}\n"


def sh(*args, **kw):
    return subprocess.run([str(a) for a in args], check=True, **kw)


class Drill:
    def __init__(self, o):
        self.o = o
        self.work = os.path.abspath(o.work)
        self.server = None
        self.guest = None
        self.end = time.time() + o.hours * 3600
        self.draw = random.Random(o.seed)
        self.truth = {}

    def at(self, *names):
        return os.path.join(self.work, *names)

    # --- what the runs need ---------------------------------------------------------------------

    def prepare(self):
        o = self.o
        os.mkdir(self.work)
        os.makedirs(self.at("s3", "bench"))
        access, secret = "bench", secrets.token_hex(16)
        with open(os.open(self.at("keys"), os.O_WRONLY | os.O_CREAT, 0o600), "w") as f:
            f.write(f"{access}\n{secret}\n")
        with socket.socket() as s:
            if s.connect_ex(("127.0.0.1", o.port)) == 0:
                raise SystemExit(f"port {o.port} is taken")
        env = dict(os.environ, ROOT_ACCESS_KEY=access, ROOT_SECRET_KEY=secret)
        log = open(self.at("server.log"), "w")
        self.server = subprocess.Popen(
            [o.server, "--port", f"127.0.0.1:{o.port}", "posix", self.at("s3")], env=env, stdout=log, stderr=log
        )
        for _ in range(100):
            with socket.socket() as s:
                if s.connect_ex(("127.0.0.1", o.port)) == 0:
                    break
            time.sleep(0.1)
        home = self.at("run")
        sh(o.bench, "init", "--home", home, "--server", f"http://127.0.0.1:{o.port}", "--bucket", "bench",
           "--keys", self.at("keys"), "--delay-ms", o.delay_ms)
        folder = self.at("run", "a", "folder")
        for i in range(o.files):
            key = f"many/{i // 100:03d}/{i:06d}.bin"
            data = self.draw.randbytes(1024 + self.draw.randrange(19 * 1024))
            path = os.path.join(folder, key)
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "wb") as f:
                f.write(data)
            self.truth[key] = hashlib.sha256(data).hexdigest()
        told = self.pass_of_a()
        if told.get("up") != o.files:
            raise SystemExit(f"a did not send its files: {told}")
        self.say(f"a sent {o.files} files in {told['seconds']:.0f} s")
        self.initramfs(home)

    def initramfs(self, home):
        o, root = self.o, self.at("guest")
        for d in ("bin", "lib", "lib64", "modules", "seed"):
            os.makedirs(os.path.join(root, d))
        shutil.copy(shutil.which("busybox"), os.path.join(root, "bin", "busybox"))
        sh("strip", "-o", os.path.join(root, "bin", "azsync_bench"), o.bench)
        listed = subprocess.run(["ldd", o.bench], check=True, capture_output=True, text=True).stdout
        for line in listed.splitlines():
            for word in line.split():
                if word.startswith("/"):
                    folder = "lib64" if "ld-linux" in word else "lib"
                    shutil.copy(word, os.path.join(root, folder, os.path.basename(word)))
        if o.fs == "btrfs":
            for name in ("xor", "raid6_pq", "libblake2b", "btrfs"):
                at = subprocess.run(["find", o.modules, "-name", f"{name}.ko*"], capture_output=True, text=True).stdout.split()
                if not at:
                    continue
                to = os.path.join(root, "modules", f"{name}.ko")
                if at[0].endswith(".zst"):
                    sh("zstd", "-q", "-d", at[0], "-o", to)
                else:
                    shutil.copy(at[0], to)
        if o.forget_syncs:
            with open(self.at("forget.c"), "w") as f:
                f.write(FORGET)
            sh("gcc", "-shared", "-fPIC", "-O1", "-o", os.path.join(root, "lib", "forget.so"), self.at("forget.c"))
        with open(os.path.join(home, "place.json")) as f:
            place = json.load(f)
        place["server"] = f"http://10.0.2.2:{o.port}"
        with open(os.path.join(root, "seed", "place.json"), "w") as f:
            json.dump(place, f)
        shutil.copy(os.path.join(home, "keyring.json"), os.path.join(root, "seed", "keyring.json"))
        with open(os.path.join(root, "init"), "w") as f:
            f.write(INIT)
        os.chmod(os.path.join(root, "init"), 0o755)
        names = subprocess.run(["find", "."], cwd=root, check=True, capture_output=True).stdout
        with open(self.at("initramfs"), "wb") as f:
            subprocess.run(["cpio", "-o", "-H", "newc", "--quiet"], cwd=root, input=names, stdout=f, check=True)

    def new_disk(self):
        disk = self.at("disk.img")
        with open(disk, "wb") as f:
            f.truncate(3 << 30)
        sh(f"mkfs.{self.o.fs}", "-q", disk)

    # --- one computer's passes ------------------------------------------------------------------

    def pass_of_a(self):
        out = subprocess.run(
            [self.o.bench, "pass", "--home", self.at("run"), "--device", "a", "--folder", self.at("run", "a", "folder")],
            capture_output=True, text=True, timeout=1800,
        )
        try:
            return json.loads(out.stdout.splitlines()[-1])
        except (IndexError, ValueError):
            return {"error": out.stderr[-500:] or out.stdout[-500:]}

    def boot(self):
        with open(self.at("out.img"), "wb") as f:
            f.truncate(256 << 20)
        self.console = self.at("console.log")
        log = open(self.console, "wb")
        o = self.o
        words = f"console=ttyS0 quiet loglevel=3 panic=-1 random.trust_cpu=on net.ifnames=0 fs={o.fs}"
        if o.forget_syncs:
            words += " preload=forget"
        # cache=unsafe: the guest's flushes do not wait for this computer's disk. What the guest wrote is in this
        # computer's memory, and this computer goes on: nothing the guest was promised is lost by it.
        self.guest = subprocess.Popen(
            ["qemu-system-x86_64", "-machine", "q35,accel=kvm", "-cpu", "host", "-m", str(o.memory_mb), "-smp", "2",
             "-display", "none", "-monitor", "none", "-no-reboot", "-serial", "stdio",
             "-kernel", o.kernel, "-initrd", self.at("initramfs"), "-append", words,
             "-drive", f"file={self.at('disk.img')},if=virtio,format=raw,cache=unsafe",
             "-drive", f"file={self.at('out.img')},if=virtio,format=raw,cache=unsafe",
             "-netdev", "user,id=n0", "-device", "virtio-net-pci,netdev=n0"],
            stdin=subprocess.PIPE, stdout=log, stderr=log,
        )

    def wait_for(self, word, limit):
        """The console's line with `word`, None when the time is over."""
        until = time.time() + limit
        while True:
            with open(self.console, "rb") as f:
                for line in f.read().decode("utf-8", "replace").splitlines():
                    if line.startswith(f"DRILL {word}"):
                        return line
                    if line.startswith("DRILL NO-MOUNT"):
                        raise Fault("the disk could not be mounted after the cut")
            if self.guest.poll() is not None:
                raise Fault(f"the guest ended by itself (exit {self.guest.returncode})")
            if time.time() >= until:
                return None
            time.sleep(0.02)

    def cut(self):
        self.guest.kill()
        self.guest.wait()
        self.guest = None

    # --- what must hold -------------------------------------------------------------------------

    def after_the_cut(self, whole):
        """Looks at what the guest told after its start; the numbers of files there and called complete."""
        sums, base, journal = {}, None, []
        with tarfile.open(self.at("out.img")) as t:
            for m in t.getmembers():
                name = os.path.basename(m.name)
                if name == "sums" and m.isfile():
                    for line in t.extractfile(m).read().decode().splitlines():
                        digest, path = line.split("  ", 1)
                        sums[path.removeprefix("./")] = digest
                elif name == "index.json" and m.isfile():
                    raw = t.extractfile(m).read()
                    try:
                        base = json.loads(raw)
                    except ValueError as e:
                        raise Fault(f"the base cannot be read: {e}, {len(raw)} bytes") from e
                elif name == "journal.jsonl" and m.isfile():
                    for line in t.extractfile(m).read().decode("utf-8", "replace").splitlines():
                        try:
                            journal.append(json.loads(line))
                        except ValueError:
                            pass
        said = {k for k, e in (base or {}).get("files", {}).items() if not e.get("cloud_only")}
        begun = {}
        for line in journal:
            if line.get("saved"):
                continue
            if line.get("intent"):
                begun[line["id"]] = line["intent"]
            step = begun.get(line["id"], {})
            if line.get("landed") and step.get("op") == "download":
                said.add(step["key"])
        wrong = []
        for key in sorted(said):
            if sums.get(key) != self.truth.get(key):
                wrong.append(f"the state calls it complete, it is {'not there' if key not in sums else 'empty, short or wrong'}: {key}")
        there = {k: d for k, d in sums.items() if not k.startswith(".azlin/")}
        empty = hashlib.sha256(b"").hexdigest()
        temps = 0
        for key, digest in sorted(there.items()):
            if ".azul-storage-" in key and key.endswith(".tmp"):
                temps += 1
            elif key not in self.truth:
                wrong.append(f"a name that nobody made: {key}")
            elif digest != self.truth[key]:
                wrong.append(f"{'an empty' if digest == empty else 'a short or wrong'} file under its name: {key}")
        if whole and len(said) != len(self.truth):
            wrong.append(f"the pass had ended, and the state knows {len(said)} of {len(self.truth)} files")
        if wrong:
            raise Fault(f"{len(wrong)} times wrong:\n    " + "\n    ".join(wrong[:12]))
        return len(there) - temps, len(said), temps

    def nothing_went_up(self):
        told = self.pass_of_a()
        count = sum(len(names) for d, _, names in os.walk(self.at("run", "a", "folder")) if ".azlin" not in d)
        good = not told.get("error") and not told["errors"] and not told["waits_for_the_user"]
        if not good or told["up"] or told["down"] or told["conflicts"] or told["held"] or count != len(self.truth):
            raise Fault(f"a's pass after the cut: {told}, {count} files")

    # --- the run --------------------------------------------------------------------------------

    def say(self, line):
        line = f"{time.strftime('%H:%M:%S')} {line}"
        print(line, flush=True)

    def run(self):
        o = self.o
        self.prepare()
        cuts, ended, disks, faults = 0, 0, 1, []
        self.new_disk()
        whole = False
        while cuts < o.cuts:
            if time.time() > self.end:
                self.say("the time is over")
                break
            if shutil.disk_usage(self.work).free < o.leave_gb << 30:
                self.say(f"less than {o.leave_gb} GB left on the disk")
                break
            try:
                self.boot()
                if self.wait_for("CHECKED", 600) is None:
                    raise Fault("no answer after the start")
                there, said, temps = self.after_the_cut(whole)
                if whole:
                    self.cut()
                    ended += 1
                    disks += 1
                    whole = False
                    self.new_disk()
                    self.say(f"      all {there} files are there after a cut right behind the pass; a new disk")
                    continue
                self.guest.stdin.write(b"go\n")
                self.guest.stdin.flush()
                self.wait_for("STARTED", 60)
                wait = self.draw.uniform(0, o.within)
                line = self.wait_for("DONE", wait)
                if line:
                    told, _ = json.JSONDecoder().raw_decode(line[line.index("{"):]) if "{" in line else ({"error": line}, 0)
                    if told.get("error") or told["errors"] or told["up"] or told["conflicts"] or told["held"] or told["waits_for_the_user"]:
                        raise Fault(f"the pass after the cuts: {told}")
                    whole = True
                    time.sleep(self.draw.uniform(0, 3))
                self.cut()
                cuts += 1
                self.nothing_went_up()
                self.say(f"cut {cuts:3d}: {'after the pass had ended' if line else f'{wait:4.1f} s into the pass'}; "
                         f"before it {there} files whole, {said} in the state, {temps} half ones")
            except Fault as e:
                faults.append(str(e))
                self.say(f"FAULT after cut {cuts}, disk {disks}: {e}")
                if self.guest:
                    self.cut()
                if not o.forget_syncs:
                    return 1
                self.new_disk()
                disks += 1
                whole = False
        if self.guest:
            self.cut()
        self.say(f"{'OK' if not faults else 'FAULTS'} {o.fs}: {cuts} power cuts, {len(faults)} with faults, {ended} passes to their end, {disks} disks")
        return 1 if faults else 0

    def close(self):
        for p in (self.guest, self.server):
            if p and p.poll() is None:
                p.kill()
                p.wait()


class Fault(Exception):
    pass


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    for name in ("work", "bench", "server", "kernel", "modules"):
        p.add_argument(f"--{name}", required=True)
    p.add_argument("--fs", choices=("ext4", "btrfs"), default="ext4")
    for name, kind, default in (("files", int, 20000), ("cuts", int, 50), ("within", float, 40.0), ("seed", int, 1),
                                ("port", int, 39500), ("hours", float, 3.0), ("leave-gb", int, 5), ("memory-mb", int, 1536),
                                ("delay-ms", int, 0)):
        p.add_argument(f"--{name}", type=kind, default=default)
    p.add_argument("--forget-syncs", type=lambda v: v == "yes", default=False)
    drill = Drill(p.parse_args())
    try:
        return drill.run()
    finally:
        drill.close()


if __name__ == "__main__":
    sys.exit(main())
