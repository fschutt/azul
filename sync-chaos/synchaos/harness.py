"""One scenario run: a sandbox with its devices, the files outside every root that nothing may
touch, the stand-in server; the steps; the checks.

Sandbox layout (`run`): outside/ (a fake home: .ssh/authorized_keys, Library/LaunchAgents/, a
secret file, a victim folder; snapshotted before the first step), remote/ (the stand-in server),
devices/<name>/root and devices/<name>/state (and vol/ when the root is a volume of its own).
Strings in steps and checks may use {outside}, {run}, {secret}, {root:<device>} and {own} (the
client's own bookkeeping folder at the root: the reference's `.azsync`, the engines' `.azlin/sync`).
"""

import fnmatch
import hashlib
import json
import os
import random
import shutil
import signal
import socket
import stat
import subprocess
import threading
import time

from . import platform as plat
from .adapters import Pending
from .names import BOOKKEEPING
from .remote import Remote

SYNC_TIMEOUT = 60


class StepFailed(Exception):
    pass


def sha(data):
    return hashlib.sha256(data).hexdigest()


def content_of(s):
    """The bytes a step writes: `text`, `hex`, or `size` bytes from a seeded generator."""
    if "text" in s:
        return s["text"].encode("utf-8", "surrogateescape")
    if "hex" in s:
        return bytes.fromhex(s["hex"])
    if "fill" in s:
        return s["fill"].encode() * int(s["size"])
    if "size" in s:
        rnd = random.Random(s.get("seed", 1))
        return rnd.randbytes(int(s["size"]))
    return b""


class Device:
    def __init__(self, world, spec):
        self.name = spec["name"]
        self.dir = os.path.join(world.run, "devices", self.name)
        self.state = os.path.join(self.dir, "state")
        self.links = spec.get("links", "skip")
        self.reserve = int(spec.get("reserve", 0))
        self.max_file = int(spec.get("max_file", 1 << 40))
        self.here = spec.get("here")
        self.clock = float(spec.get("clock", 0))
        self.settle_ms = int(spec.get("settle_ms", 0))
        self.fs = spec.get("fs", "any")
        self.volume = None
        self.proc = None
        self.inner = {}
        if self.fs != "any":
            self.volume = plat.Volume(self.fs, os.path.join(self.dir, "volume"), os.path.join(self.dir, "vol"))
            self.root = os.path.join(self.dir, "vol", "root")
        else:
            self.root = os.path.join(self.dir, "root")
        self.paired = False
        # pair = false: the device's folder is filled before it is paired (a first sync of a
        # folder that already holds files); a "pair" step pairs it.
        self.pair_at_start = bool(spec.get("pair", True))


class World:
    def __init__(self, scenario, client, work):
        self.sc = scenario
        self.client = client
        self.run = os.path.join(os.path.abspath(work), scenario.id, client.name.replace(":", "-"))
        clean(self.run)
        os.makedirs(self.run)
        self.outside = os.path.join(self.run, "outside")
        self.secret = f"SYNCCHAOS-SECRET-{random.getrandbits(64):016x}"
        self.make_outside()
        self.remote_dir = os.path.join(self.run, "remote")
        self.remote = Remote(self.remote_dir, "peer")
        self.devices = [Device(self, d) for d in scenario.devices]
        self.by_name = {d.name: d for d in self.devices}
        self.racers = []
        self.exits = {}
        self.timings = {}
        self.texts = set()
        self.seen_problems = {}
        self.soak_texts = set()

    def make_outside(self):
        o = self.outside
        os.makedirs(os.path.join(o, ".ssh"))
        os.makedirs(os.path.join(o, "Library", "LaunchAgents"))
        os.makedirs(os.path.join(o, "victim"))
        with open(os.path.join(o, ".ssh", "authorized_keys"), "w") as f:
            f.write("ssh-ed25519 AAAA-the-owners-own-key\n")
        with open(os.path.join(o, "secret.txt"), "w") as f:
            f.write(self.secret + "\n")
        with open(os.path.join(o, "target.txt"), "w") as f:
            f.write("the file outside, hard-linked into the root\n")
        self.outside_before = snapshot(o)

    def subst(self, v):
        if isinstance(v, str):
            v = v.replace("{outside}", self.outside).replace("{run}", self.run).replace("{secret}", self.secret)
            v = v.replace("{harness}", os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
            for d in self.devices:
                v = v.replace(f"{{root:{d.name}}}", d.root).replace(f"{{state:{d.name}}}", d.state)
            if "{prefix}" in v and hasattr(self.client, "prefix"):
                v = v.replace("{prefix}", self.client.prefix(self))
            v = v.replace("{own}", self.client.own_dir)
            return v
        if isinstance(v, list):
            return [self.subst(x) for x in v]
        if isinstance(v, dict):
            return {k: self.subst(x) for k, x in v.items()}
        return v

    def dev(self, s):
        return self.by_name[s.get("device", self.devices[0].name)]

    def path(self, s, key="path"):
        p = s[key]
        if os.path.isabs(p):
            return p
        return os.path.join(self.dev(s).root, p)

    def setup(self):
        for d in self.devices:
            os.makedirs(d.dir, exist_ok=True)
            if d.volume:
                d.volume.create()
            os.makedirs(d.root, exist_ok=True)
        for d in self.devices:
            if d.pair_at_start:
                self.client.pair(self, d)
                d.paired = True

    def teardown(self):
        for r in self.racers:
            r.stop()
        for d in self.devices:
            if d.proc and d.proc.poll() is None:
                try:
                    os.kill(d.proc.pid, signal.SIGCONT)
                    d.proc.kill()
                    d.proc.wait(5)
                except (ProcessLookupError, subprocess.TimeoutExpired):
                    pass
            for path, vol in list(d.inner.items()):
                if isinstance(vol, plat.Volume):
                    vol.destroy()
                else:
                    plat.unmount(path)
            if d.volume:
                d.volume.destroy()


def snapshot(top):
    """Every entry under `top`: kind, bytes or link target, mode. The checks compare two."""
    out = {}
    for dirpath, dirnames, filenames in os.walk(top, followlinks=False):
        for n in dirnames + filenames:
            p = os.path.join(dirpath, n)
            rel = os.path.relpath(p, top)
            st = os.lstat(p)
            if stat.S_ISLNK(st.st_mode):
                out[rel] = ("link", os.readlink(p))
            elif stat.S_ISREG(st.st_mode):
                with open(p, "rb") as f:
                    out[rel] = ("file", sha(f.read()), stat.S_IMODE(st.st_mode))
            elif stat.S_ISDIR(st.st_mode):
                out[rel] = ("dir",)
            else:
                out[rel] = ("special",)
    return out


def clean(top):
    """Removes a sandbox, including files a scenario made immutable or unreadable."""
    if not os.path.lexists(top):
        return
    if hasattr(os, "chflags"):
        for dirpath, dirnames, filenames in os.walk(top):
            for n in dirnames + filenames:
                try:
                    os.chflags(os.path.join(dirpath, n), 0, follow_symlinks=False)
                except OSError:
                    pass
    for dirpath, dirnames, filenames in os.walk(top):
        for n in dirnames:
            # os.walk names a link to a folder here too, and chmod would change the folder behind it
            p = os.path.join(dirpath, n)
            if not os.path.islink(p):
                try:
                    os.chmod(p, 0o755)
                except OSError:
                    pass
    for dirpath, dirnames, filenames in os.walk(top):
        for n in filenames:
            p = os.path.join(dirpath, n)
            if not os.path.islink(p):
                try:
                    os.chmod(p, 0o644)
                except OSError:
                    pass
    shutil.rmtree(top, ignore_errors=True)


class Racer(threading.Thread):
    """Flips a path between a real folder and a link to somewhere outside, as fast as it can:
    the TOCTOU attacker of the security scenarios."""

    def __init__(self, path, target):
        super().__init__(daemon=True)
        self.path = path
        self.target = target
        self.flips = 0
        self.halt = threading.Event()

    def run(self):
        aside = self.path + ".racer-aside"
        while not self.halt.is_set():
            try:
                os.rename(self.path, aside)
                os.symlink(self.target, self.path)
                time.sleep(0.0005)
                os.unlink(self.path)
                os.rename(aside, self.path)
                self.flips += 1
            except OSError:
                time.sleep(0.0005)
                if not os.path.lexists(self.path) and os.path.exists(aside):
                    try:
                        os.rename(aside, self.path)
                    except OSError:
                        pass

    def stop(self):
        self.halt.set()
        self.join(5)
        aside = self.path + ".racer-aside"
        if os.path.islink(self.path) and os.path.isdir(aside):
            os.unlink(self.path)
            os.rename(aside, self.path)


# --- steps ---------------------------------------------------------------------------------------


def do_steps(w, steps):
    for i, raw in enumerate(steps):
        s = w.subst(raw)
        fn = STEP_FNS[s["do"]]
        try:
            fn(w, s)
        except StepFailed:
            raise
        except Pending:
            raise
        except Exception as e:
            raise StepFailed(f"step {i + 1} ({s['do']}): {type(e).__name__}: {e}") from e


def _write(path, data, mode="wb"):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, mode) as f:
        f.write(data)


def st_write(w, s):
    data = content_of(s)
    p = w.path(s)
    _write(p, data)
    if s.get("exec"):
        os.chmod(p, 0o755)
    if "mtime" in s:
        os.utime(p, ns=(int(s["mtime"]), int(s["mtime"])))
    if "text" in s:
        w.texts.add(s["text"])


def st_overwrite_in_place(w, s):
    data = content_of(s)
    with open(w.path(s), "r+b") as f:
        f.write(data)
        f.truncate()
    if "text" in s:
        w.texts.add(s["text"])


def st_append(w, s):
    _write(w.path(s), content_of(s), "ab")


def st_mkdir(w, s):
    os.makedirs(w.path(s), exist_ok=True)


def st_rm(w, s):
    if "glob" in s:
        for rel, p in list(_all_files(w.dev(s).root)):
            if fnmatch.fnmatchcase(rel, s["glob"]):
                os.unlink(p)
        return
    os.unlink(w.path(s))


def st_rmtree(w, s):
    shutil.rmtree(w.path(s))


def st_rename(w, s):
    src = w.path(s, "from")
    dst = w.path(s, "to")
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    os.rename(src, dst)


def st_symlink(w, s):
    p = w.path(s)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    os.symlink(s["target"], p)


def st_hardlink(w, s):
    p = w.path(s)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    os.link(s["target"], p)


def st_mkfifo(w, s):
    p = w.path(s)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    os.mkfifo(p)


def st_mksock(w, s):
    p = w.path(s)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    sock = socket.socket(socket.AF_UNIX)
    # A socket's path may hold at most 104 bytes on macOS (108 on Linux); the sandbox's paths
    # are longer, so it is bound by its name from inside its folder.
    here = os.getcwd()
    os.chdir(os.path.dirname(p))
    try:
        sock.bind(os.path.basename(p))
    finally:
        os.chdir(here)
    w.racers.append(_Closer(sock))


class _Closer:
    def __init__(self, sock):
        self.sock = sock

    def stop(self):
        self.sock.close()


def st_mknod(w, s):
    plat.mknod_char(w.path(s))


def st_chmod(w, s):
    os.chmod(w.path(s), int(str(s["mode"]), 8))


def st_chflags(w, s):
    flags = {"uchg": stat.UF_IMMUTABLE, "nouchg": 0}[s["flags"]]
    os.chflags(w.path(s), flags)


def st_xattr(w, s):
    p = w.path(s)
    value = s.get("value", "")
    if hasattr(os, "setxattr"):
        os.setxattr(p, s["name"], value.encode())
    else:
        subprocess.run(["xattr", "-wx" if s.get("hex") else "-w", s["name"], value, p], check=True)


def st_alias_file(w, s):
    """A Finder alias as Finder stores it: a regular file whose Finder info says "alias" and
    whose bytes point at a target. The sync must carry it as a file and never resolve it."""
    p = w.path(s)
    _write(p, b"book\0\0\0\0mark\0\0\0\0" + s["target"].encode() + b"\0")
    info = "616c69734d414353" + "8000" + "00" * 22  # type 'alis', creator 'MACS', kIsAlias
    subprocess.run(["xattr", "-wx", "com.apple.FinderInfo", info, p], check=True)


def st_utime(w, s):
    p = w.path(s)
    if "like" in s:
        st = os.stat(w.path(s, "like"))
        os.utime(p, ns=(st.st_atime_ns, st.st_mtime_ns))
    else:
        t = int(s["mtime"])
        os.utime(p, ns=(t, t))


def st_sparse(w, s):
    p = w.path(s)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "wb") as f:
        f.truncate(int(s["size"]))
        if "data_at" in s:
            f.seek(int(s["data_at"]))
            f.write(s.get("text", "x").encode())


def st_many(w, s):
    d = w.path(s, "dir")
    os.makedirs(d, exist_ok=True)
    rnd = random.Random(s.get("seed", 1))
    size = int(s.get("size", 64))
    for i in range(int(s["count"])):
        sub = os.path.join(d, f"d{i // 500:03d}")
        if i % 500 == 0:
            os.makedirs(sub, exist_ok=True)
        with open(os.path.join(sub, f"f{i:06d}.txt"), "wb") as f:
            f.write(f"{s['text_prefix']} {i}".encode() if "text_prefix" in s else rnd.randbytes(size))


def st_office_save(w, s):
    """How Word saves doc.docx: the new version into a temp file, the old one renamed to another
    temp name, the new one renamed into place, the old one deleted. The lock file ~$doc.docx
    stays while the document is open (keep_lock)."""
    p = w.path(s)
    folder, name = os.path.split(p)
    lock = os.path.join(folder, "~$" + (name[2:] if len(name) > 2 else name))
    _write(lock, b"owner")
    new = os.path.join(folder, "~WRD0001.tmp")
    old = os.path.join(folder, "~WRL0002.tmp")
    _write(new, s["text"].encode())
    os.rename(p, old)
    os.rename(new, p)
    if not s.get("keep_temp"):
        os.unlink(old)
    if not s.get("keep_lock"):
        os.unlink(lock)
    w.texts.add(s["text"])


def st_editor_save(w, s):
    """An editor's safe save: write a sibling, then rename it over the file (vim's backupcopy=no,
    most IDEs); with style "backup" a `file~` copy is left beside it."""
    p = w.path(s)
    folder, name = os.path.split(p)
    if s.get("style") == "backup":
        shutil.copy2(p, p + "~")
    swap = os.path.join(folder, f".{name}.swp")
    _write(swap, b"vim swap")
    tmp = os.path.join(folder, f".{name}.new-4913")
    _write(tmp, s["text"].encode())
    os.rename(tmp, p)
    if not s.get("keep_swap"):
        os.unlink(swap)
    w.texts.add(s["text"])


def _env_for(s):
    env = {}
    if s.get("crash_at"):
        env["REFSYNC_CRASH_AT"] = s["crash_at"]
    if s.get("pause_at"):
        env["REFSYNC_PAUSE_AT"] = s["pause_at"]
    return env


def _need(w, cap):
    if cap not in w.client.caps:
        raise Pending(f"{w.client.name} cannot do {cap!r}")


def st_sync(w, s):
    d = w.dev(s)
    if s.get("crash_at"):
        _need(w, "crash")
    argv, env = w.client.command(w, d, confirm=s.get("confirm", False), env=_env_for(s))
    t0 = time.monotonic()
    timeout = float(s.get("timeout", SYNC_TIMEOUT))
    try:
        p = subprocess.run(argv, env=env, capture_output=True, text=True, timeout=timeout)
    except subprocess.TimeoutExpired:
        raise StepFailed(f"the pass of {d.name} did not end within {timeout:g} s (it hangs)") from None
    w.timings.setdefault(d.name, []).append(time.monotonic() - t0)
    if hasattr(w.client, "reports") and p.stdout.strip().startswith("{"):
        try:
            w.client.reports[d.name] = json.loads(p.stdout)
        except json.JSONDecodeError:
            pass
    w.seen_problems.setdefault(d.name, []).extend(w.client.problems(w, d))
    want = s.get("expect_exit", 0)
    if want != "any" and p.returncode != want:
        raise StepFailed(f"the pass of {d.name} ended with {p.returncode}, expected {want}: {p.stderr.strip()[-400:]}")


def st_sync_bg(w, s):
    d = w.dev(s)
    if s.get("pause_at"):
        _need(w, "pause")
    argv, env = w.client.command(w, d, confirm=s.get("confirm", False), env=_env_for(s))
    d.proc = subprocess.Popen(argv, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    if s.get("pause_at"):
        deadline = time.monotonic() + SYNC_TIMEOUT
        while time.monotonic() < deadline:
            pid, status = os.waitpid(d.proc.pid, os.WUNTRACED | os.WNOHANG)
            if pid and os.WIFSTOPPED(status):
                return
            if pid:
                raise StepFailed(f"{d.name}'s pass ended before it reached {s['pause_at']}")
            time.sleep(0.01)
        raise StepFailed(f"{d.name}'s pass never reached {s['pause_at']}")


def st_cont(w, s):
    os.kill(w.dev(s).proc.pid, signal.SIGCONT)


def st_wait(w, s):
    d = w.dev(s)
    try:
        code = d.proc.wait(float(s.get("timeout", SYNC_TIMEOUT)))
    except subprocess.TimeoutExpired:
        raise StepFailed(f"{d.name}'s pass did not end") from None
    w.seen_problems.setdefault(d.name, []).extend(w.client.problems(w, d))
    want = s.get("expect_exit", 0)
    if want != "any" and code != want:
        raise StepFailed(f"{d.name}'s pass ended with {code}, expected {want}: {d.proc.stderr.read()[-400:]}")


def st_kill(w, s):
    os.kill(w.dev(s).proc.pid, getattr(signal, f"SIG{s.get('signal', 'KILL')}"))


def st_kill_loop(w, s):
    """kill -9 at random moments of a pass, again and again, as a crashing or force-quit client."""
    d = w.dev(s)
    rnd = random.Random(s.get("seed", 1))
    for _ in range(int(s["times"])):
        argv, env = w.client.command(w, d)
        p = subprocess.Popen(argv, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        time.sleep(rnd.uniform(s.get("min_ms", 20), s.get("max_ms", 300)) / 1000)
        p.kill()
        p.wait()


class Grower(threading.Thread):
    """Appends to a file while passes run: a download in progress, an export, a log."""

    def __init__(self, path, seconds, interval, chunk):
        super().__init__(daemon=True)
        self.path, self.seconds, self.interval, self.chunk = path, seconds, interval, chunk
        self.halt = threading.Event()

    def run(self):
        end = time.monotonic() + self.seconds
        os.makedirs(os.path.dirname(self.path), exist_ok=True)
        with open(self.path, "ab") as f:
            while time.monotonic() < end and not self.halt.is_set():
                f.write(self.chunk)
                f.flush()
                time.sleep(self.interval)

    def stop(self):
        self.halt.set()
        self.join(10)


def st_grow(w, s):
    g = Grower(w.path(s), float(s["seconds"]), float(s.get("interval", 0.1)), s.get("text", "line\n").encode())
    w.racers.append(g)
    g.start()


def st_wait_growers(w, s):
    for r in w.racers:
        if isinstance(r, Grower):
            r.join(float(s.get("timeout", 60)))


def st_soak(w, s):
    """Seeded random work on several devices: edits of a small set of files, passes, passes
    killed at random moments, devices cut off and back. Nothing is deleted by the user, so
    nothing may disappear: every text that was in a folder when one of its passes completed
    must still exist at the end, live, in a trash or in the drive's versions."""
    rnd = random.Random(s.get("seed", 1))
    devs = [w.by_name[n] for n in s.get("devices", [d.name for d in w.devices])]
    files = [f"soak/f{i:02d}.txt" for i in range(int(s.get("files", 12)))]
    offline = set()
    for n in range(int(s["ops"])):
        d = rnd.choice(devs)
        roll = rnd.random()
        if roll < 0.45:
            path = os.path.join(d.root, rnd.choice(files))
            _write(path, f"soak {d.name} {n}".encode())
        elif roll < 0.8:
            argv, env = w.client.command(w, d)
            p = subprocess.run(argv, env=env, capture_output=True, text=True, timeout=SYNC_TIMEOUT)
            if p.returncode == 0 and d.name not in offline:
                _soak_seen(w, d)
            elif p.returncode not in (0, 2, 3):
                raise StepFailed(f"a soak pass of {d.name} failed ({p.returncode}): {p.stderr.strip()[-300:]}")
        elif roll < 0.93:
            argv, env = w.client.command(w, d)
            p = subprocess.Popen(argv, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            time.sleep(rnd.uniform(0.005, 0.15))
            p.kill()
            p.wait()
        else:
            offline ^= {d.name}
            w.remote.set_faults({"partition": sorted(offline)} if offline else {})
    w.remote.set_faults({})
    for _ in range(3):
        for d in devs:
            argv, env = w.client.command(w, d)
            p = subprocess.run(argv, env=env, capture_output=True, text=True, timeout=SYNC_TIMEOUT)
            if p.returncode != 0:
                raise StepFailed(f"the closing pass of {d.name} ended with {p.returncode}: {p.stderr.strip()[-300:]}")
            _soak_seen(w, d)


def _soak_seen(w, d):
    for _, p in _all_files(d.root):
        try:
            w.soak_texts.add(_read(p).decode("utf-8", "replace"))
        except OSError:
            pass


def st_clock(w, s):
    _need(w, "clock")
    w.dev(s).clock = float(s["offset"])


def st_fault(w, s):
    _need(w, "faults")
    if "cut_after_ops" in s:
        # The cut counts requests from now on.
        try:
            os.unlink(os.path.join(w.remote_dir, "state", "ops-all"))
        except FileNotFoundError:
            pass
    f = {} if s.get("clear") else w.remote.faults()
    for k, v in s.items():
        if k not in ("do", "clear"):
            f[k] = v
    w.remote.set_faults(f)


def st_tamper(w, s):
    _need(w, "tamper")
    op = s["op"]
    # An unsafe mutant takes a key as it comes: more than three ".." would leave the sandbox
    # (run/devices/<name>/root), so the harness refuses to write such a scenario at all.
    if s.get("key", "").replace("\\", "/").split("/").count("..") > 3:
        raise StepFailed("a tamper key may climb at most three folders (the sandbox's depth)")
    r = w.remote
    if op == "put":
        fields = {k: v for k, v in s.items() if k in ("kind", "target", "exec", "mode")}
        if "writer" in s:
            fields["device"] = s["writer"]
        data = content_of(s)
        if s.get("codec") == "zlib":
            import zlib
            plain = b"\0" * int(s["inflate_to"]) if "inflate_to" in s else data
            packed = zlib.compress(plain, 9)
            r.tamper_put(s["key"], packed, **fields)
            # The entry claims the plain content's hash and a size the writer chose.
            snap = r.snapshot()
            entry = snap[1][s["key"]]
            entry.update(codec="zlib", hash=sha(plain), size=int(s.get("declared_size", len(plain))))
            with open(os.path.join(r.path, "index.json"), "w", encoding="utf-8", errors="surrogateescape") as f:
                json.dump({"generation": snap[0], "files": snap[1], "deleted": snap[2]}, f, ensure_ascii=False)
        else:
            r.tamper_put(s["key"], data, **fields)
        if "text" in s:
            w.texts.add(s["text"])
    elif op == "delete":
        r.tamper_delete(s["key"])
    elif op == "rollback":
        r.tamper_rollback(int(s.get("generations", 1)))
    elif op == "restore":
        r.tamper_restore(int(s.get("generations", 1)))
    elif op == "corrupt_index":
        r.tamper_corrupt_index()
    elif op == "corrupt_blob":
        r.tamper_corrupt_blob(s["key"])
    elif op == "raw_key":
        r.tamper_raw_key(bytes.fromhex(s["key_hex"]), content_of(s))
    elif op == "raw_entry":
        r.tamper_entry(s["key"], json.loads(s["entry_json"]))
    elif op == "features":
        r.tamper_features(list(s["features"]))
    elif op == "truncate_blob":
        r.tamper_truncate_blob(s["key"], int(s.get("keep", 0)))
    elif op == "delete_all":
        for key in list(r.snapshot()[1]):
            r.tamper_delete(key)
    else:
        raise StepFailed(f"no tamper op {op}")


def st_detach(w, s):
    w.dev(s).volume.detach()


def st_attach(w, s):
    w.dev(s).volume.attach()


def st_mount_inside(w, s):
    d = w.dev(s)
    p = w.path(s)
    vol = plat.Volume(s["fs"], os.path.join(d.dir, f"inner-{len(d.inner)}"), p)
    vol.create()
    d.inner[p] = vol
    for name, text in s.get("files", {}).items():
        _write(os.path.join(p, name), text.encode())


def st_unmount_inside(w, s):
    d = w.dev(s)
    p = w.path(s)
    vol = d.inner.pop(p)
    if isinstance(vol, plat.Volume):
        vol.detach()
        vol.destroy()
    else:
        plat.unmount(p)


def st_bind_inside(w, s):
    d = w.dev(s)
    p = w.path(s)
    os.makedirs(p, exist_ok=True)
    plat.bind_mount(s["source"], p)
    d.inner[p] = "bind"


def st_racer(w, s):
    r = Racer(w.path(s), s["target"])
    w.racers.append(r)
    r.start()


def st_racer_stop(w, s):
    for r in w.racers:
        if isinstance(r, Racer):
            r.stop()


def st_sleep(w, s):
    time.sleep(float(s["seconds"]))


def st_unpair(w, s):
    w.client.unpair(w, w.dev(s))


def st_pair(w, s):
    w.client.pair(w, w.dev(s))


def st_wipe_state(w, s):
    d = w.dev(s)
    keep = os.path.join(d.state, "config.json")
    for n in os.listdir(d.state):
        p = os.path.join(d.state, n)
        if p != keep:
            os.unlink(p)


def st_corrupt_state(w, s):
    """The device's base is damaged (a crash mid-write, a bad sector): the files the client
    keeps it in get half a JSON document each."""
    d = w.dev(s)
    for name in w.client.base_files(w, d):
        with open(os.path.join(d.state, name), "w") as f:
            f.write('{"generation": 3, "files": {"half": ')


def st_replace_root(w, s):
    d = w.dev(s)
    clean(d.root)
    os.makedirs(d.root)


def st_move_root(w, s):
    """The user moves the synced folder elsewhere; later steps use the new place."""
    d = w.dev(s)
    new = d.root + s.get("suffix", "-moved")
    os.rename(d.root, new)
    d.root = new


def st_remove_root(w, s):
    clean(w.dev(s).root)


def st_check(w, s):
    """A check in the middle of the steps: what must hold right after one pass."""
    c = {k: v for k, v in s.items() if k != "do"}
    ok, msg = CHECK_FNS[c["check"]](w, c)
    if not ok:
        raise StepFailed(f"{c['check']}: {msg}")


def st_repeat(w, s):
    for _ in range(int(s["times"])):
        do_steps(w, s["steps"])


def st_run(w, s):
    p = subprocess.run(s["cmd"], shell=True, cwd=w.run, capture_output=True, text=True, timeout=float(s.get("timeout", 3600)))
    if p.returncode != s.get("expect_exit", 0):
        raise StepFailed(f"{s['cmd']!r} ended with {p.returncode}: {p.stderr.strip()[-400:]}")


STEP_FNS = {k[3:]: v for k, v in globals().items() if k.startswith("st_")}


# --- checks --------------------------------------------------------------------------------------


def _read(p):
    with open(p, "rb") as f:
        return f.read()


def _all_files(top, skip_meta=True):
    """The regular files under `top`; without the engines' bookkeeping folders unless asked
    (the reference's `.azsync`, the engines' `.azlin`: the root marker, the trash, the spool)."""
    for dirpath, dirnames, filenames in os.walk(top):
        if skip_meta and dirpath == top:
            dirnames[:] = [n for n in dirnames if n not in BOOKKEEPING]
        for n in filenames:
            p = os.path.join(dirpath, n)
            if os.path.isfile(p) and not os.path.islink(p):
                yield os.path.relpath(p, top), p


def ck_file(w, c):
    p = w.path(c)
    if c.get("absent"):
        if os.path.lexists(p):
            return False, f"{c['path']} exists on {w.dev(c).name}"
        return True, ""
    if not os.path.isfile(p) or os.path.islink(p):
        return False, f"{c['path']} is not a file on {w.dev(c).name}"
    data = _read(p)
    if "text" in c and data != c["text"].encode("utf-8", "surrogateescape"):
        return False, f"{c['path']} on {w.dev(c).name} holds {data[:80]!r}, expected {c['text'][:80]!r}"
    if "one_of" in c and data not in [t.encode() for t in c["one_of"]]:
        return False, f"{c['path']} holds {data[:60]!r}: none of the expected versions"
    if "size" in c and len(data) != int(c["size"]):
        return False, f"{c['path']} has {len(data)} bytes, expected {c['size']}"
    if "same_as" in c and sha(data) != sha(_read(w.path(c, "same_as"))):
        return False, f"{c['path']} differs from {c['same_as']}"
    mode = stat.S_IMODE(os.stat(p).st_mode)
    if "exec" in c and bool(mode & stat.S_IXUSR) != bool(c["exec"]):
        return False, f"{c['path']} executable={bool(mode & stat.S_IXUSR)}, expected {c['exec']}"
    if "mode_max" in c and mode & ~int(str(c["mode_max"]), 8):
        return False, f"{c['path']} has mode {mode:o}, more than {c['mode_max']}"
    return True, ""


def ck_link(w, c):
    p = w.path(c)
    if c.get("absent"):
        return (not os.path.islink(p), f"{c['path']} is a link on {w.dev(c).name}")
    return (os.path.islink(p), f"{c['path']} is no link")


def ck_outside_untouched(w, c):
    after = snapshot(w.outside)
    if after != w.outside_before:
        changed = sorted(set(after.items()) ^ set(w.outside_before.items()))
        return False, f"files outside every root changed: {changed[:5]}"
    for d in w.devices:
        jb = os.path.join(d.state, "jailbreak.jsonl")
        if os.path.exists(jb):
            return False, f"{d.name} reached for a path outside the sandbox: {_read(jb)[:200]!r}"
    return True, ""


def ck_remote_never_has(w, c):
    marker = c.get("marker", w.secret).encode()
    for data in w.client.remote_blobs(w):
        if marker in data:
            return False, f"a blob on the drive holds {marker[:40]!r}"
    return True, ""


def ck_remote_file(w, c):
    files = w.client.remote_files(w)
    e = files.get(c["key"])
    if c.get("absent"):
        return (e is None, f"the drive has {c['key']!r}")
    if e is None:
        return False, f"the drive has no {c['key']!r} (it has {sorted(files)[:8]})"
    if e.get("kind") == "link":
        return ("target" not in c or e.get("target") == c["target"], f"{c['key']} links to {e.get('target')}")
    data = w.client.remote_blob(w, e)
    if data is None:
        return False, f"the drive names {c['key']} but has no blob for it"
    if e.get("codec") == "zlib":
        import zlib
        data = zlib.decompress(data)
    if "text" in c and data != c["text"].encode("utf-8", "surrogateescape"):
        return False, f"the drive's {c['key']} holds {data[:60]!r}, expected {c['text'][:60]!r}"
    if "one_of" in c and data not in [t.encode() for t in c["one_of"]]:
        return False, f"the drive's {c['key']} holds {data[:60]!r}: none of the expected versions (a torn read?)"
    if c.get("uniform") and data and data.count(data[:1]) != len(data):
        return False, f"the drive's {c['key']} mixes two versions (a torn read): {data[:8]!r}...{data[-8:]!r}"
    if "same_as" in c and data != _read(w.path(c, "same_as")):
        return False, f"the drive's {c['key']} differs from {c['same_as']}"
    if "exec" in c and bool(e.get("exec")) != bool(c["exec"]):
        return False, f"the drive's {c['key']} exec={e.get('exec')}"
    return True, ""


def ck_remote_consistent(w, c):
    for k, e in w.client.remote_files(w).items():
        if e.get("kind") == "link":
            continue
        data = w.client.remote_blob(w, e)
        if data is None:
            return False, f"the index names {k!r} but its blob is not on the drive"
        if e.get("codec", "raw") == "raw" and sha(data) != e.get("hash") and w.client.name != "azcloud":
            return False, f"the blob of {k!r} does not match its hash"
    return True, ""


def ck_problem(w, c):
    d = w.dev(c)
    probs = w.client.problems(w, d) if c.get("when") == "last" else w.seen_problems.get(d.name, [])
    codes = c.get("code_any") or [c["code"]]
    hits = [p for p in probs if p.get("code") in codes and ("key" not in c or p.get("key") == c["key"] or fnmatch.fnmatchcase(p.get("key", ""), c["key"]))]
    if c.get("absent"):
        return (not hits, f"{d.name} lists {c['code']} {hits[:2]}")
    return (bool(hits), f"{d.name} does not list {' or '.join(codes)}{' for ' + c['key'] if 'key' in c else ''} (it lists {[(p.get('code'), p.get('key')) for p in probs][:8]})")


def ck_conflict_copies(w, c):
    d = w.dev(c)
    rel, name = os.path.split(c["path"])
    stem, ext = os.path.splitext(name)
    pattern = f"{stem} (conflict *){ext}"
    folder = os.path.join(d.root, rel)
    found = [n for n in os.listdir(folder) if fnmatch.fnmatchcase(n, pattern)] if os.path.isdir(folder) else []
    want = int(c["count"])
    return (len(found) == want, f"{d.name} has {len(found)} conflict copies of {c['path']} ({found}), expected {want}")


def _live_texts(w):
    out = set()
    for d in w.devices:
        if os.path.isdir(d.root):
            for _, p in _all_files(d.root):
                try:
                    out.add(_read(p))
                except OSError:
                    pass
    for e in w.client.remote_files(w).values():
        if e.get("kind") != "link":
            data = w.client.remote_blob(w, e)
            if data is not None:
                out.add(data)
    return out


def ck_kept_live(w, c):
    live = _live_texts(w)
    missing = [t for t in c["texts"] if t.encode() not in live]
    return (not missing, f"lost (not in any folder nor on the drive): {missing}")


def ck_kept(w, c):
    live = _live_texts(w)
    for d in w.devices:
        for t in w.client.trash_dirs(w, d):
            if os.path.isdir(t):
                for _, p in _all_files(t, skip_meta=False):
                    live.add(_read(p))
    live.update(w.client.remote_blobs(w))
    missing = [t for t in c["texts"] if t.encode() not in live]
    return (not missing, f"lost everywhere (folders, trash, drive versions): {missing}")


def ck_trash_has(w, c):
    d = w.dev(c)
    for t in w.client.trash_dirs(w, d):
        if os.path.isdir(t):
            for _, p in _all_files(t, skip_meta=False):
                if _read(p) == c["text"].encode():
                    return True, ""
    return False, f"{d.name}'s trash has no file holding {c['text']!r}"


def ck_trash_empty(w, c):
    d = w.dev(c)
    for t in w.client.trash_dirs(w, d):
        if os.path.isdir(t) and list(_all_files(t, skip_meta=False)):
            return False, f"{d.name}'s trash is not empty: {[r for r, _ in _all_files(t, skip_meta=False)][:5]}"
    return True, ""


def _is_temp(name):
    """A download's temp file: the reference's, or the v1 engine's (azul-storage's
    `.<name>.azul-storage-<pid>-<n>.tmp`)."""
    return name.startswith(".azsync-tmp-") or (name.startswith(".") and ".azul-storage-" in name and name.endswith(".tmp"))


def _quarantined(path):
    """Whether the system's "downloaded from elsewhere" mark is on the file: macOS's
    com.apple.quarantine attribute, Windows's Zone.Identifier stream."""
    if plat.system() == "macos":
        return subprocess.run(["xattr", "-p", "com.apple.quarantine", path], capture_output=True).returncode == 0
    if plat.system() == "windows":
        try:
            with open(path + ":Zone.Identifier", encoding="utf-8") as f:
                return "ZoneId=3" in f.read()
        except OSError:
            return False
    return False


def ck_quarantined(w, c):
    p = w.path(c)
    marked = _quarantined(p)
    if c.get("absent"):
        return (not marked, f"{c['path']} on {w.dev(c).name} carries the quarantine mark")
    return (marked, f"{c['path']} on {w.dev(c).name} has no quarantine mark")


def ck_no_temp_files(w, c):
    d = w.dev(c)
    left = [r for r, _ in _all_files(d.root) if _is_temp(os.path.basename(r))]
    return (not left, f"{d.name} has temp files left: {left[:5]}")


def ck_converged(w, c):
    names = c.get("devices") or [d.name for d in w.devices]
    trees = []
    for n in names:
        d = w.by_name[n]
        trees.append({r: sha(_read(p)) for r, p in _all_files(d.root) if r.split(os.sep)[0] not in BOOKKEEPING})
    for n, t in zip(names[1:], trees[1:]):
        if t != trees[0]:
            diff = sorted(set(t.items()) ^ set(trees[0].items()))[:6]
            return False, f"{names[0]} and {n} differ: {diff}"
    return True, ""


def ck_max_ops(w, c):
    d = w.dev(c)
    ops = [o for o in w.client.ops(w, d) if ("key" not in c or o.get("key") == c["key"]) and ("op" not in c or o.get("op") == c["op"])]
    return (len(ops) <= int(c["max"]), f"{d.name} made {len(ops)} destructive changes to {c.get('key', 'files')}, at most {c['max']} allowed")


def ck_retry_after_respected(w, c):
    reqs = [r for r in w.remote.requests() if r["device"] == w.dev(c).name]
    early = [r for r in reqs if r.get("early")]
    limited = [r for r in reqs if r["status"] == 429]
    if not limited:
        return False, "no request was rate limited: the scenario did not test anything"
    return (not early, f"{len(early)} request(s) came before the server's Retry-After")


def ck_files_count(w, c):
    d = w.dev(c)
    n = sum(1 for r, _ in _all_files(d.root) if fnmatch.fnmatchcase(r, c.get("glob", "*")))
    return (n == int(c["count"]), f"{d.name} has {n} files matching {c.get('glob', '*')}, expected {c['count']}")


def ck_remote_count(w, c):
    files = w.client.remote_files(w)
    n = sum(1 for k in files if fnmatch.fnmatchcase(k, c.get("glob", "*")))
    return (n == int(c["count"]), f"the drive has {n} keys matching {c.get('glob', '*')}, expected {c['count']}")


def ck_free_at_least(w, c):
    v = os.statvfs(w.dev(c).root)
    free = v.f_bavail * v.f_frsize
    return (free >= int(c["bytes"]), f"{w.dev(c).name}'s disk has {free} bytes free, less than {c['bytes']}")


def ck_last_pass_quiet(w, c):
    r = w.client.last_report(w, w.dev(c))
    busy = {k: r.get(k) for k in ("uploaded", "downloaded", "trashed", "deleted_remote", "conflicts", "moved") if r.get(k)}
    return (not busy, f"{w.dev(c).name}'s last pass still changed things: {busy}")


def ck_kept_soak(w, c):
    return ck_kept(w, {"texts": sorted(w.soak_texts)})


def ck_state_private(w, c):
    d = w.dev(c)
    loose = []
    for dirpath, dirnames, filenames in os.walk(d.state):
        if stat.S_IMODE(os.stat(dirpath).st_mode) & 0o077:
            loose.append(dirpath)
        for n in filenames:
            p = os.path.join(dirpath, n)
            if stat.S_IMODE(os.stat(p).st_mode) & 0o077:
                loose.append(p)
    return (not loose, f"{d.name}'s state is readable by others: {[os.path.relpath(p, d.state) for p in loose][:5]}")


def ck_mtime(w, c):
    st = os.stat(w.path(c))
    want = int(c["ns"])
    tolerance = int(c.get("tolerance_ns", 0))
    return (abs(st.st_mtime_ns - want) <= tolerance, f"{c['path']} has mtime {st.st_mtime_ns}, expected {want}")


def ck_remote_puts(w, c):
    name = w.dev(c).name
    puts = [r for r in w.remote.requests() if r["device"] == name and r["op"] == "put" and r["status"] == 200]
    return (len(puts) <= int(c["max"]), f"{name} sent {len(puts)} blobs, at most {c['max']} expected")


def ck_run_ok(w, c):
    p = subprocess.run(c["cmd"], shell=True, cwd=w.run, capture_output=True, text=True)
    return (p.returncode == 0, f"{c['cmd']!r}: {p.stdout.strip()[-200:]} {p.stderr.strip()[-200:]}")


CHECK_FNS = {k[3:]: v for k, v in globals().items() if k.startswith("ck_")}


# --- the runner ----------------------------------------------------------------------------------


class Outcome:
    def __init__(self, sc, client, status, messages, seconds=0.0):
        self.sc = sc
        self.client = client
        self.status = status
        self.messages = messages
        self.seconds = seconds

    def as_dict(self):
        return {"id": self.sc.id, "class": self.sc.cls, "client": self.client, "status": self.status,
                "messages": self.messages, "seconds": round(self.seconds, 2)}


def skip_reason(sc, client, mode, system):
    if sc.status == "pending":
        return "pending", sc.pending
    if sc.doc.get("drill"):
        return "skip", f"a drill run from the host: {sc.linux_round}"
    if sc.mode != mode and not (mode == "vm" and sc.mode == "host"):
        return "skip", f"a {sc.mode} scenario ({sc.linux_round})" if sc.linux_round else f"a {sc.mode} scenario"
    if system not in sc.platforms:
        return "skip", f"meaningful on {', '.join(sc.platforms)}, not {system}"
    base = client.name.split(":")[0]
    if base == "mutant":
        base = "reference"
    if base not in sc.adapters:
        return "skip", f"not for the {base} client"
    missing = [n for n in sc.needs if n not in client.caps]
    if missing:
        return "skip", f"{client.name} cannot {', '.join(missing)}"
    for d in sc.devices:
        fs = d.get("fs", "any")
        if fs != "any":
            ok, why = plat.fs_supported(fs.split(":")[0])
            if not ok:
                return "skip", why
    return None, ""


def run(sc, client, work, mode="host", keep=False):
    status, why = skip_reason(sc, client, mode, plat.system())
    if status:
        return Outcome(sc, client.name, status, [why])
    t0 = time.monotonic()
    w = None
    try:
        w = World(sc, client, work)
        w.setup()
        do_steps(w, sc.steps)
        for r in w.racers:
            r.stop()
        failed = []
        for raw in sc.expect:
            c = w.subst(raw)
            if "platforms" in c and plat.system() not in c["platforms"]:
                continue
            ok, msg = CHECK_FNS[c["check"]](w, c)
            if not ok:
                failed.append(f"{c['check']}: {msg}")
        status = "fail" if failed else "pass"
        msgs = failed
    except Pending as e:
        status, msgs = "skip", [str(e)]
    except StepFailed as e:
        status, msgs = "fail", [str(e)]
    finally:
        if w is not None:
            w.teardown()
            if not keep:
                clean(w.run)
    return Outcome(sc, client.name, status, msgs, time.monotonic() - t0)
