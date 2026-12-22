"""The reference engine of the sync chaos harness: the smallest folder sync that keeps every rule
the scenarios check, so a scenario is proven against something before the real engine exists.
It is a test oracle, not a product: one pass at a time, no watcher, no encryption.

    python3 -m synchaos.refsync pair   --root R --state S --remote D --device N [--links in-root]
    python3 -m synchaos.refsync sync   --state S [--confirm-deletes]
    python3 -m synchaos.refsync unpair --state S

A pass: finish what the journal says a crash left half done; check the root is the folder that
was paired; scan it without following a link; read the index and refuse one older than the last
seen; check every remote name; plan the three-way merge; hold a mass delete; upload the blobs and
commit the index by compare-and-swap; apply the plan here (temp file, fsync, re-check, rename;
deletes into the trash; a key that keeps flipping is frozen); save the base.
Exit codes: 0 done (problems may be listed), 2 refused, 3 held for the user.

REFSYNC_UNSAFE=<mutant>,... turns single protections off (MUTANTS). The harness runs a scenario
against the mutants it names and expects it to FAIL there: a scenario that passes against its
mutant does not test its rule. REFSYNC_CRASH_AT=<step>[:n] kills the process with SIGKILL at a
named step, REFSYNC_PAUSE_AT=<step> stops it with SIGSTOP there, REFSYNC_CLOCK_OFFSET moves its
clock by that many seconds.
"""

import argparse
import errno
import fnmatch
import hashlib
import json
import os
import random
import shutil
import signal
import stat
import sys
import time
import unicodedata
import uuid
import zlib
from collections import defaultdict

from . import names
from . import remote as rem
from .fsops import CrossesMount, FdOps, JailBreak, PathOps, ThroughLink

MUTANTS = {
    "follow-symlinks": "uses plain paths: follows links when it scans and writes, opens whatever a name points at",
    "no-root-check": "takes a missing or replaced root for an empty folder",
    "lww": "settles a conflict by the newer modification time, overwriting the other side",
    "delete-wins": "lets a delete here win over an edit on the drive",
    "hard-delete": "deletes files here instead of moving them to the trash",
    "no-mass-delete": "has no mass-delete breaker",
    "no-loop-detector": "repeats a flip-flopping change for ever",
    "unpair-wipes": "removes the local files when the folder is unpaired (a logout)",
    "relogin-deletes": "deletes a local file at a fresh pairing because the drive deleted it once",
    "skip-unreadable": "takes a file it cannot read for a deleted one",
    "corrupt-index-empty": "takes an unreadable index for an empty drive",
    "fold-blind": "compares names byte for byte on a disk that ignores case and accents",
    "silent-skip": "lists no problems",
    "no-name-check": "uses remote names as they come",
    "trust-mtime": "trusts size and modification time alone to know a file did not change",
    "no-recheck": "does not look at a file again right before it replaces or deletes it",
    "no-move-detect": "sees a renamed folder as deletes and new files",
    "no-ignore-rules": "syncs temporary and system files",
    "write-in-place": "writes a download into the existing file instead of renaming a new one in",
    "cross-mounts": "walks into other file systems mounted inside the root",
    "special-open": "opens FIFOs and sockets like files",
    "mode-apply": "applies the permission bits a remote entry names",
    "no-bomb-cap": "decompresses without a limit",
    "no-reserve": "fills the disk to the last byte",
    "no-rollback-check": "accepts an index older than the one it saw last",
    "no-verify": "writes downloaded bytes without checking their hash",
    "global-stall": "gives up the whole pass at the first failed request",
    "no-retry-after": "retries a rate-limited request at once",
    "commit-first": "commits the index before its blobs are uploaded",
    "no-cas": "writes the index without checking that nobody committed meanwhile",
    "no-change-check": "uploads a file without checking it did not change while it was read",
    "no-journal": "keeps no journal, so a crash leaves temp files and repeats a conflict",
    "drop-bad-entries": "drops remote entries it cannot read, as if the drive had deleted them",
    "no-save-detect": "takes a file an app is saving (renamed to a temp name for a moment) for a delete",
    "no-settle": "uploads a file while it is still being written",
}
UNSAFE = {m for m in os.environ.get("REFSYNC_UNSAFE", "").split(",") if m}

CHUNK = 64 * 1024
RACY_NS = 2_000_000_000
MASS_MIN = 10
LOOP_REPEATS = 3
LOOP_WINDOW = 3600
RETRIES = 3
MAX_ATTEMPTS = 8
TMP_PREFIX = ".azsync-tmp-"
META = ".azsync"
# The folder's own ignore file: the engine's name (azcloud-kit rules.rs), so the reference and
# AzDrive read the same file.
IGNORE_FILE = ".azcloudignore"

NAME_RULES = [
    ".DS_Store", "Thumbs.db", "thumbs.db", "ehthumbs.db", "desktop.ini", ".directory",
    "._*", "~$*", ".~lock.*#", "*.tmp", "*.temp", "*.swp", "*.swo", "*.swx", "*~", ".#*",
    "*.part", "*.partial", "*.crdownload", "*.download",
]
DIR_RULES = [
    ".Trashes", ".Spotlight-V100", ".fseventsd", ".TemporaryItems", ".DocumentRevisions-V100",
    "$RECYCLE.BIN", "System Volume Information", ".git", "lost+found", ".Trash-*",
]
# The format features this engine reads (none yet): an index that names another is left alone.
KNOWN_FEATURES = set()


def unsafe(name):
    return name in UNSAFE


def now():
    return time.time() + float(os.environ.get("REFSYNC_CLOCK_OFFSET") or 0)


_hits = defaultdict(int)
_paused = set()


def step(name):
    """A named point of the pass where the harness may kill or stop the process."""
    crash = os.environ.get("REFSYNC_CRASH_AT", "")
    if crash:
        point, _, nth = crash.partition(":")
        if point == name:
            _hits[name] += 1
            if _hits[name] >= int(nth or 1):
                os.kill(os.getpid(), signal.SIGKILL)
    if os.environ.get("REFSYNC_PAUSE_AT") == name and name not in _paused:
        _paused.add(name)
        os.kill(os.getpid(), signal.SIGSTOP)


class Changed(Exception):
    """The file is not as the scan found it: the next pass takes it."""


class Unreadable(Exception):
    pass


class Bomb(Exception):
    pass


class HashMismatch(Exception):
    pass


def private_open(path, flags):
    """State files (the base, the journal, the logs) are readable by their owner only: they
    name every file of the folder."""
    return os.open(path, flags, 0o600)


def read_json(path, default=None):
    try:
        with open(path, encoding="utf-8", errors="surrogateescape") as f:
            return json.load(f)
    except FileNotFoundError:
        return default


def write_json(path, doc):
    tmp = f"{path}.tmp-{os.getpid()}"
    fd = private_open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC)
    with open(fd, "w", encoding="utf-8", errors="surrogateescape") as f:
        json.dump(doc, f, indent=1, sort_keys=True, ensure_ascii=False)
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)


def ident(e):
    """What a file is for the merge: its content and its executable bit, or a link's target."""
    if e is None:
        return None
    if e.get("kind") == "link":
        return "link:" + e.get("target", "")
    return e["hash"] + (":x" if e.get("exec") else "")


def split(key):
    i = key.rfind("/")
    return ("", key) if i < 0 else (key[: i + 1], key[i + 1 :])


def link_target_safe(key, target):
    """A link may be synced only when its target is relative and stays inside the root."""
    if not target or target.startswith("/") or "\\" in target or "\0" in target:
        return False
    if len(target) >= 2 and target[1] == ":":
        return False
    parts = [p for p in split(key)[0].split("/") if p]
    for seg in target.split("/"):
        if seg in ("", "."):
            continue
        if seg == "..":
            if not parts:
                return False
            parts.pop()
        else:
            parts.append(seg)
    return not parts or parts[0] not in names.BOOKKEEPING


def conflict_name(key, device, date, taken):
    rel, name = split(key)
    dot = name.rfind(".")
    stem, ext = (name[:dot], name[dot:]) if dot > 0 else (name, "")
    n = 1
    while True:
        suffix = "" if n == 1 else f" {n}"
        candidate = f"{rel}{stem} (conflict {device} {date}{suffix}){ext}"
        if not taken(candidate):
            return candidate
        n += 1


def zlib_chunks(f, cap):
    d = zlib.decompressobj()
    produced = 0
    while True:
        chunk = f.read(CHUNK)
        buf = chunk
        while buf:
            out = d.decompress(buf, CHUNK)
            produced += len(out)
            if cap is not None and produced > cap:
                raise Bomb(f"more than the {cap} bytes it declares")
            yield out
            buf = d.unconsumed_tail
        if not chunk:
            tail = d.flush()
            produced += len(tail)
            if cap is not None and produced > cap:
                raise Bomb(f"more than the {cap} bytes it declares")
            yield tail
            return


def nfc(s):
    return unicodedata.normalize("NFC", s)


class Rules:
    """Names compare in NFC, so a rule typed on one system matches a name written decomposed
    on another.

    The ignore file's lines come after the built-in rules, and the last line that matches an
    entry decides, as in .gitignore and the engine's rules: a line starting with `!` takes back
    what came before it (`node_modules/` then `!keep/node_modules/`), `\\!` is a literal `!`.
    A line ending in `/` takes folders only; a line with a `/` at its start or inside matches the
    path from the root, else the last name. A folder excluded keeps everything in it excluded."""

    def __init__(self, extra):
        self.lines = []
        for p in extra:
            p = nfc(p)
            negated = p.startswith("!")
            if negated:
                p = p[1:]
            elif p.startswith("\\!"):
                p = p[1:]
            if p.strip("/"):
                self.lines.append((negated, p))

    def _builtin(self, name, is_dir):
        if is_dir:
            return any(fnmatch.fnmatchcase(name, p) for p in DIR_RULES)
        return name.startswith(TMP_PREFIX) or any(fnmatch.fnmatchcase(name, p) for p in NAME_RULES)

    def _decides(self, path, name, is_dir):
        """The entry itself (its folders left out): the built-in rules, then the lines."""
        verdict = self._builtin(name, is_dir)
        for negated, p in self.lines:
            if p.endswith("/") and not is_dir:
                continue
            core = p.strip("/")
            by_path = p.startswith("/") or "/" in core
            if fnmatch.fnmatchcase(path if by_path else name, core):
                verdict = not negated
        return verdict

    def excluded(self, key, is_dir):
        if unsafe("no-ignore-rules"):
            return False
        segs = nfc(key).split("/")
        for i, name in enumerate(segs):
            if self._decides("/".join(segs[: i + 1]), name, is_dir or i + 1 < len(segs)):
                return True
        return False


class Scan:
    def __init__(self):
        self.files = {}
        self.unreadable = set()
        self.links = {}
        self.blocked = set()
        # Folders seen, and the temp files an app is saving through (Word's ~WRL0002.tmp holds
        # the old document for a moment): a delete whose bytes sit in one of them is a save.
        self.dirs = set()
        self.temps = []
        self.excluded = 0
        self.started_ns = time.time_ns()


class Engine:
    def __init__(self, state_dir, confirm=False):
        self.state_dir = os.path.abspath(state_dir)
        self.cfg = read_json(self._s("config.json"))
        if self.cfg is None:
            raise SystemExit(f"{state_dir} is not paired")
        self.root = self.cfg["root"]
        self.device = self.cfg["device"]
        self.here = self.cfg["here"]
        self.remote = rem.Remote(self.cfg["remote"], self.device, now=now)
        self.confirm = confirm
        self.problems = []
        self.report = {k: [] for k in ("uploaded", "downloaded", "trashed", "deleted_remote", "conflicts", "moved")}
        self.report["held"] = False
        self.loops = read_json(self._s("loop.json"), {})

    def _s(self, name):
        return os.path.join(self.state_dir, name)

    # --- bookkeeping ------------------------------------------------------------------------

    def problem(self, code, key="", detail="", severity="error"):
        if unsafe("silent-skip"):
            return
        self.problems.append({"code": code, "key": names.escaped(key), "detail": detail, "severity": severity})

    def journal(self, rec):
        if unsafe("no-journal"):
            return
        fd = private_open(self._s("journal.jsonl"), os.O_WRONLY | os.O_CREAT | os.O_APPEND)
        with open(fd, "a", encoding="utf-8", errors="surrogateescape") as f:
            f.write(json.dumps(rec, ensure_ascii=False) + "\n")
            f.flush()
            os.fsync(f.fileno())

    def oplog(self, op, key, **more):
        fd = private_open(self._s("ops.jsonl"), os.O_WRONLY | os.O_CREAT | os.O_APPEND)
        with open(fd, "a", encoding="utf-8", errors="surrogateescape") as f:
            f.write(json.dumps(dict(t=now(), op=op, key=key, **more), ensure_ascii=False) + "\n")

    def finish(self, code):
        write_json(self._s("problems.json"), self.problems)
        self.report["exit"] = code
        write_json(self._s("report.json"), self.report)
        write_json(self._s("loop.json"), self.loops)
        return code

    def call(self, fn):
        """One request with per-request retries: backoff on a server error, the server's own wait
        on a rate limit. A partition is no failure of this file: the caller stops the pass."""
        delay = 0.05
        for attempt in range(RETRIES + 1):
            try:
                return fn()
            except rem.Unauthorized:
                raise
            except rem.RateLimited as e:
                if attempt == RETRIES:
                    raise
                time.sleep(0.01 if unsafe("no-retry-after") else max(0.0, e.retry_after or 1.0))
            except rem.Transient:
                if attempt == RETRIES or unsafe("global-stall"):
                    raise
                time.sleep(delay * (1 + random.random()))
                delay *= 2

    # --- the pass ---------------------------------------------------------------------------

    def run(self):
        step("start")
        try:
            base = read_json(self._s("base.json"))
        except ValueError:
            base = None
        if base is None or not isinstance(base, dict) or "files" not in base:
            if os.path.exists(self._s("base.json")):
                self.problem("state-reset", "", "the base could not be read: this pass pairs afresh, deleting nothing", "warning")
            base = {"generation": 0, "scanned_at_ns": 0, "files": {}}
        refused = self.check_root()
        if refused:
            return self.finish(2)
        self.ops = self.make_ops()
        try:
            self.recover()
            rules = Rules(self.ignore_lines())
            scan = self.scan(base, rules)
            return self.passes(base, scan, rules)
        finally:
            self.ops.close()

    def make_ops(self):
        if unsafe("follow-symlinks"):
            return PathOps(self.root, checked=False, jail=os.environ.get("REFSYNC_JAIL"), record=self._s("jailbreak.jsonl"))
        if os.open in os.supports_dir_fd and os.scandir in os.supports_fd:
            return FdOps(self.root, cross_mounts=unsafe("cross-mounts"))
        return PathOps(self.root, checked=True)

    def check_root(self):
        """The root must be the folder that was paired: a disk that is not mounted leaves an empty
        folder (or none), and syncing that would delete everything on the drive."""
        if unsafe("no-root-check"):
            os.makedirs(self.root, exist_ok=True)
            return False
        try:
            st = os.stat(self.root)
        except FileNotFoundError:
            self.problem("root-missing", "", f"{self.root} is gone (a disk not mounted?): nothing synced, nothing deleted")
            return True
        if not stat.S_ISDIR(st.st_mode):
            self.problem("root-replaced", "", f"{self.root} is no folder")
            return True
        marker = read_json(os.path.join(self.root, META, "root-id"))
        if not marker or marker.get("id") != self.cfg["root_id"]:
            self.problem("root-replaced", "", f"{self.root} is not the folder that was paired (its marker is gone or different): nothing synced, nothing deleted")
            return True
        return False

    def ignore_lines(self):
        try:
            d = self.ops.open_dir("")
            try:
                fd = self.ops.open_read(d, IGNORE_FILE)
            finally:
                self.ops.close_dir(d)
        except (OSError, ThroughLink):
            return []
        with os.fdopen(fd, "r", encoding="utf-8", errors="replace") as f:
            return [line.strip() for line in f if line.strip() and not line.startswith("#")]

    def recover(self):
        """Finishes or rolls back what a crash left half done."""
        path = self._s("journal.jsonl")
        if unsafe("no-journal") or not os.path.exists(path):
            return
        with open(path, encoding="utf-8", errors="surrogateescape") as f:
            recs = [json.loads(line) for line in f if line.strip()]
        done = {r["id"] for r in recs if r.get("done")}
        for r in recs:
            if r.get("done") or r["id"] in done:
                continue
            try:
                if r["op"] == "download":
                    d = self.ops.open_dir(split(r["local"])[0])
                    try:
                        self.ops.unlink(d, r["tmp"])
                    except FileNotFoundError:
                        pass
                    finally:
                        self.ops.close_dir(d)
                elif r["op"] == "conflict":
                    rel, name = split(r["local"])
                    _, cname = split(r["copy"])
                    d = self.ops.open_dir(rel)
                    try:
                        try:
                            self.ops.lstat(d, cname)
                            has_copy = True
                        except FileNotFoundError:
                            has_copy = False
                        if not has_copy and self.hash_of(d, name) == r["hash"]:
                            self.ops.rename(d, name, d, cname)
                            self.ops.fsync_dir(d)
                    finally:
                        self.ops.close_dir(d)
            except (OSError, ThroughLink, CrossesMount):
                pass
        os.unlink(path)

    def hash_of(self, d, name):
        try:
            fd = self.ops.open_read(d, name)
        except (OSError, ThroughLink):
            return None
        h = hashlib.sha256()
        try:
            while True:
                c = os.read(fd, CHUNK)
                if not c:
                    break
                h.update(c)
        finally:
            os.close(fd)
        return h.hexdigest()

    # --- scan -------------------------------------------------------------------------------

    def scan(self, base, rules):
        out = Scan()
        by_local = {}
        for k, b in base["files"].items():
            by_local[b.get("local", k)] = b
        self.walk("", out, by_local, base.get("scanned_at_ns", 0), rules)
        return out

    def walk(self, rel, out, by_local, scanned_at, rules):
        try:
            d = self.ops.open_dir(rel)
        except (ThroughLink, CrossesMount):
            return
        except OSError as e:
            self.problem("unreadable", rel.rstrip("/"), f"the folder cannot be opened ({e.strerror}); nothing in it is taken for deleted")
            if not unsafe("skip-unreadable"):
                out.unreadable.add(rel.rstrip("/"))
            return
        if rel:
            out.dirs.add(rel.rstrip("/"))
        try:
            try:
                entries = self.ops.scandir(d)
            except OSError as e:
                if rel == "":
                    raise
                self.problem("unreadable", rel.rstrip("/"), f"the folder cannot be read ({e.strerror}); nothing in it is taken for deleted")
                if not unsafe("skip-unreadable"):
                    out.unreadable.add(rel.rstrip("/"))
                return
            for e in sorted(entries, key=lambda e: e.name):
                self.scan_entry(d, rel, e.name, out, by_local, scanned_at, rules)
        finally:
            self.ops.close_dir(d)

    def scan_entry(self, d, rel, name, out, by_local, scanned_at, rules):
        key = rel + name
        if rel == "" and name == META:
            return
        if name.startswith(TMP_PREFIX):
            return
        if any(0xD800 <= ord(c) <= 0xDFFF for c in name):
            self.problem("not-utf8", key, "its name is not UTF-8, so no other device could name it")
            return
        try:
            st = self.ops.lstat(d, name)
        except FileNotFoundError:
            return
        except PermissionError:
            out.unreadable.add(key)
            self.problem("unreadable", key, "it cannot be read; it is not taken for deleted")
            return
        is_link = stat.S_ISLNK(st.st_mode) or bool(getattr(st, "st_file_attributes", 0) & 0x400)
        if is_link:
            target = self.ops.readlink(d, name)
            out.links[key] = target
            if self.cfg.get("links") == "in-root" and link_target_safe(key, target):
                out.files[key] = {"kind": "link", "target": target, "size": 0, "mtime_ns": st.st_mtime_ns, "ctime_ns": st.st_ctime_ns, "ino": st.st_ino, "dev": st.st_dev}
            else:
                self.problem("symlink-skipped", key, f"a link to {target!r} is never followed", "info")
            return
        if stat.S_ISDIR(st.st_mode):
            if rules.excluded(key, True):
                out.excluded += 1
                return
            if self.ops.is_mount(key, st) and not unsafe("cross-mounts"):
                out.blocked.add(key)
                self.problem("mount-point", key, "another disk is mounted here; it is not synced, and unmounting it deletes nothing", "warning")
                return
            self.walk(key + "/", out, by_local, scanned_at, rules)
            return
        if not stat.S_ISREG(st.st_mode):
            if unsafe("special-open"):
                # A naive client hashes whatever it finds: a FIFO blocks the open, a device like
                # /dev/zero never ends.
                with open(os.path.join(self.root, key), "rb") as f:
                    while f.read(CHUNK):
                        pass
            kind = "a FIFO" if stat.S_ISFIFO(st.st_mode) else "a socket" if stat.S_ISSOCK(st.st_mode) else "a device file"
            self.problem("special-file", key, f"{kind} is never opened or synced", "warning")
            return
        if rules.excluded(key, False):
            out.excluded += 1
            out.temps.append(key)
            return
        settle = 0 if unsafe("no-settle") else self.cfg.get("settle_ms", 0)
        if settle and st.st_mtime_ns > time.time_ns() - settle * 1_000_000:
            # Still being written (a download, an export, a copy): taken once it is quiet, and
            # never a delete meanwhile.
            out.unreadable.add(key)
            self.problem("settling", key, "it changed moments ago; it is taken once it is quiet", "info")
            return
        why = names.key_problem(key)
        if why:
            self.problem("bad-name", key, f"not synced: {why}")
            return
        for system, why in names.portability(key, self.here):
            self.problem("portability", key, f"{system} cannot hold it: {why}", "warning")
        if st.st_nlink > 1:
            self.problem("hardlink", key, "it has other names (hard links); it syncs as its own copy", "info")
        prev = by_local.get(key)
        same = prev is not None and prev.get("kind", "file") == "file" and prev.get("size") == st.st_size and prev.get("mtime_ns") == st.st_mtime_ns
        if same and not unsafe("trust-mtime"):
            same = prev.get("ctime_ns") == st.st_ctime_ns and prev.get("ino") == st.st_ino
        if same and st.st_mtime_ns + RACY_NS < scanned_at:
            out.files[key] = dict(prev, local=key)
            out.files[key].update(mtime_ns=st.st_mtime_ns, ctime_ns=st.st_ctime_ns, ino=st.st_ino, dev=st.st_dev)
            return
        try:
            h, f0 = self.read_file(d, name, st)
        except Unreadable:
            out.unreadable.add(key)
            self.problem("unreadable", key, "it cannot be read; it is not taken for deleted")
            if unsafe("skip-unreadable"):
                out.unreadable.discard(key)
            return
        except Changed:
            self.problem("changed-during-sync", key, "it changed while it was read; the next pass takes it", "info")
            out.unreadable.add(key)
            return
        out.files[key] = {
            "kind": "file", "hash": h, "size": f0.st_size, "exec": bool(f0.st_mode & stat.S_IXUSR),
            "mtime_ns": f0.st_mtime_ns, "ctime_ns": f0.st_ctime_ns, "ino": f0.st_ino, "dev": f0.st_dev,
        }

    def read_file(self, d, name, st):
        try:
            fd = self.ops.open_read(d, name)
        except PermissionError as e:
            raise Unreadable() from e
        except (ThroughLink, OSError) as e:
            raise Changed() from e
        try:
            f0 = os.fstat(fd)
            if (f0.st_ino, f0.st_dev) != (st.st_ino, st.st_dev) and not unsafe("follow-symlinks"):
                raise Changed()
            h = hashlib.sha256()
            while True:
                c = os.read(fd, CHUNK)
                if not c:
                    break
                h.update(c)
            f1 = os.fstat(fd)
            if (f1.st_size, f1.st_mtime_ns, f1.st_ctime_ns) != (f0.st_size, f0.st_mtime_ns, f0.st_ctime_ns):
                raise Changed()
            return h.hexdigest(), f0
        finally:
            os.close(fd)

    # --- passes, plan -----------------------------------------------------------------------

    def passes(self, base, scan, rules):
        for _ in range(MAX_ATTEMPTS):
            try:
                gen, files, deleted = self.call(self.remote.read_index)
            except rem.Offline:
                self.problem("remote-offline", "", "the drive cannot be reached; nothing changed, the next pass tries again", "warning")
                return self.finish(0)
            except (rem.Transient, rem.RateLimited) as e:
                self.problem("transient", "", f"the drive answered {e.status}; the next pass tries again", "warning")
                return self.finish(1 if unsafe("global-stall") else 0)
            except rem.IndexCorrupt as e:
                if not unsafe("corrupt-index-empty"):
                    self.problem("remote-index-unreadable", "", f"{e}; nothing here is changed or deleted")
                    return self.finish(2)
                gen, files, deleted = base["generation"], {}, {}
            except rem.Unauthorized:
                self.problem("sign-in-needed", "", "the drive refused this device's credentials; nothing changed here, edits wait until you sign in again")
                return self.finish(0)
            unknown = set(self.remote.features) - KNOWN_FEATURES
            if unknown:
                self.problem("update-needed", "", f"the drive uses format features this version does not know ({', '.join(sorted(unknown))}); it is left as it is until the app is updated")
                return self.finish(2)
            if gen < base["generation"] and self.remote.restore_epoch > base.get("restore_epoch", 0) and not unsafe("no-rollback-check"):
                # The server was restored from its off-site copy, which lags: files committed
                # after the copy are missing there. They are no deletes: this device still has
                # them and sends them again.
                lost = [k for k in base["files"] if k not in files and k not in deleted]
                self.problem("server-restored", "", f"the drive was restored from its backup; {len(lost)} file(s) newer than the backup are sent again from here", "warning")
                base = dict(base, generation=gen, restore_epoch=self.remote.restore_epoch,
                            files={k: v for k, v in base["files"].items() if k not in lost})
            if gen < base["generation"] and not unsafe("no-rollback-check"):
                self.problem("remote-rollback", "", f"the drive answered generation {gen}, older than {base['generation']} seen before: a rolled-back or replayed index; nothing changed")
                return self.finish(2)
            plan = self.plan(base, scan, files, deleted, rules)
            if self.held(plan, base):
                self.report["held"] = True
                return self.finish(3)
            try:
                committed, uploaded = self.upload_and_commit(plan, gen, scan, files)
            except rem.CasConflict:
                continue
            except rem.Unauthorized:
                self.problem("sign-in-needed", "", "the drive refused this device's credentials during the pass; nothing names what went up yet")
                return self.finish(0)
            except rem.Offline:
                self.problem("remote-offline", "", "the connection dropped during the pass; what is up stays up, nothing names it yet", "warning")
                return self.finish(0)
            except rem.Transient as e:
                self.problem("transient", "", f"the drive answered {e.status}; the pass stopped", "warning")
                return self.finish(1)
            new_files = self.apply(plan, files, scan, base, uploaded)
            step("before-base-save")
            base = {"generation": committed, "scanned_at_ns": scan.started_ns, "files": new_files,
                    "restore_epoch": max(base.get("restore_epoch", 0), self.remote.restore_epoch)}
            write_json(self._s("base.json"), base)
            return self.finish(0)
        self.problem("busy", "", "other devices kept committing; the next pass tries again", "warning")
        return self.finish(0)

    def fold(self, key):
        if unsafe("fold-blind"):
            return key
        return names.fold(key, self.cfg["case_insensitive"], self.cfg["norm_insensitive"])

    def entry_readable(self, entry):
        """Whether a remote entry says what it is; one that does not (it failed to decrypt, it
        names no content) is unknown, never a delete."""
        if not isinstance(entry, dict):
            return False
        if entry.get("kind", "file") == "link":
            return isinstance(entry.get("target"), str)
        h, b, size = entry.get("hash"), entry.get("blob"), entry.get("size")
        return (isinstance(h, str) and len(h) == 64 and isinstance(b, str) and len(b) == 64
                and isinstance(size, int) and size >= 0)

    def remote_ok(self, key, entry, scan, rules, frozen):
        if not self.entry_readable(entry):
            if not unsafe("drop-bad-entries"):
                self.problem("remote-entry-unreadable", key, "the drive's entry for it cannot be read; it is left as it is here")
                frozen.add(self.fold(key))
            return False
        if not unsafe("no-name-check"):
            why = names.key_problem(key)
            if why:
                self.problem("bad-remote-name", key, f"never written here: {why}")
                return False
            why = names.os_problem(key, self.here)
            if not why and self.cfg.get("windows_names"):
                why = names.windows_problem(key)
            if why:
                self.problem("invalid-here", key, f"this system cannot hold it ({why}); it stays on the drive, not renamed")
                frozen.add(self.fold(key))
                self.invalid_hashes.add(entry.get("hash"))
                return False
            for risk in names.display_risks(key):
                self.problem("display-risk", key, f"its name has {risk}", "warning")
            for system, why in names.portability(key, self.here):
                self.problem("portability", key, f"{system} cannot hold it: {why}", "warning")
        if rules.excluded(key, False):
            return False
        if entry.get("kind") == "link" and not unsafe("follow-symlinks"):
            if self.cfg.get("links") != "in-root" or not link_target_safe(key, entry.get("target", "")):
                self.problem("link-refused", key, f"a link to {entry.get('target')!r} from another device is not created")
                frozen.add(self.fold(key))
                return False
        if entry.get("size", 0) > self.cfg.get("max_file_bytes", 1 << 40):
            self.problem("too-large", key, f"{entry.get('size')} bytes is more than this device takes")
            frozen.add(self.fold(key))
            return False
        if not unsafe("follow-symlinks"):
            segs = key.split("/")
            for i in range(1, len(segs)):
                prefix = "/".join(segs[:i])
                if prefix in scan.links or prefix in scan.blocked:
                    self.problem("through-link", key, f"{prefix} here is a link or another disk; nothing is written through it")
                    frozen.add(self.fold(key))
                    return False
                if prefix in scan.files:
                    self.problem("type-conflict", key, f"{prefix} is a file here and a folder on the drive; both are kept as they are")
                    frozen.add(self.fold(key))
                    return False
        if key in scan.dirs:
            self.problem("type-conflict", key, "it is a folder here and a file on the drive; both are kept as they are")
            frozen.add(self.fold(key))
            return False
        return True

    def plan(self, base, scan, files, deleted, rules):
        frozen = set()
        self.invalid_hashes = set()
        valid = {k: e for k, e in files.items() if self.remote_ok(k, e, scan, rules, frozen)}
        groups = defaultdict(lambda: {"local": [], "remote": [], "base": []})
        for k in scan.files:
            groups[self.fold(k)]["local"].append(k)
        for k in valid:
            groups[self.fold(k)]["remote"].append(k)
        for k in base["files"]:
            groups[self.fold(k)]["base"].append(k)
        tombs = {self.fold(k): t for k, t in deleted.items()}
        # What could not be seen is unknown, and nothing is deleted below it: unreadable files
        # and folders, files still settling, links and mounted disks where a synced folder was.
        unreadable = {self.fold(k) for k in scan.unreadable}
        if not unsafe("follow-symlinks"):
            unreadable |= {self.fold(k) for k in scan.links} | {self.fold(k) for k in scan.blocked}
        # A synced key that the rules leave out now was let out by a change of the ignore file
        # (which syncs, so anyone the folder is shared with can change it): it is neither sent
        # nor deleted, and the user is told instead of the folder quietly stopping to sync.
        newly_ignored = sorted(k for k in base["files"] if rules.excluded(k, False))
        if newly_ignored:
            self.problem("ignore-change", "", f"{len(newly_ignored)} synced file(s) are no longer synced because {IGNORE_FILE} changed: {', '.join(sorted(newly_ignored)[:5])}", "warning")
        for k in newly_ignored:
            frozen.add(self.fold(k))
        date = time.strftime("%Y-%m-%d", time.gmtime(now()))
        taken_set = {self.fold(k) for k in list(scan.files) + list(valid)}
        taken = lambda name: self.fold(name) in taken_set
        actions = []
        for g in sorted(groups):
            if g in unreadable or g in frozen or any(g.startswith(u + "/") for u in unreadable):
                continue
            grp = groups[g]
            L = sorted(grp["local"])[0] if grp["local"] else None
            B = sorted(grp["base"])[0] if grp["base"] else None
            rkeys = grp["remote"]
            if len(rkeys) > 1:
                winner = B if B in rkeys else L if L in rkeys else min(rkeys, key=lambda k: (valid[k].get("gen", 0), k))
                for k in sorted(rkeys):
                    if k != winner:
                        self.problem("name-collision", k, f"this disk takes it for {names.escaped(winner)!r}, which stays; it is not downloaded here")
                R = winner
            else:
                R = rkeys[0] if rkeys else None
            loc = scan.files.get(L) if L else None
            ent = valid.get(R) if R else None
            bas = base["files"].get(B) if B else None
            h, r, b = ident(loc), ident(ent), ident(bas)
            if loc and ent and h == r:
                if bas and bas.get("local", B) == B and L != B and R == B:
                    actions.append({"op": "remote_rename", "key": L, "from": B, "local": L})
                elif bas and B != R and bas.get("local", B) == L and L != R and self.fold(B) == self.fold(R):
                    actions.append({"op": "local_rename", "key": R, "local": L})
                else:
                    actions.append({"op": "agree", "key": R, "local": L})
                continue
            if loc and not ent:
                if bas is None:
                    t = tombs.get(g)
                    if t and t.get("hash") and t["hash"] == loc.get("hash"):
                        if unsafe("relogin-deletes"):
                            actions.append({"op": "delete_local", "key": L, "local": L})
                        else:
                            self.problem("deleted-elsewhere-kept", L, "the drive deleted this file before this device was paired; it is kept here and not sent again until you choose", "warning")
                        continue
                    actions.append({"op": "upload", "key": L, "local": L})
                elif b == h:
                    t = tombs.get(g) or {}
                    actions.append({"op": "delete_local", "key": B, "local": L, "confirmed": bool(t.get("confirmed"))})
                else:
                    actions.append({"op": "upload", "key": L, "local": L})
                continue
            if ent and not loc:
                if bas is not None and b == r:
                    actions.append({"op": "delete_remote", "key": R})
                elif bas is not None and unsafe("delete-wins"):
                    actions.append({"op": "delete_remote", "key": R})
                else:
                    actions.append({"op": "download", "key": R, "local": R})
                continue
            if not loc and not ent:
                if bas is not None:
                    actions.append({"op": "forget", "key": B})
                continue
            if b is not None and b == h:
                actions.append({"op": "download", "key": R, "local": L})
            elif b is not None and b == r:
                actions.append({"op": "upload", "key": R, "local": L})
            elif unsafe("lww"):
                if ent.get("mtime", 0) >= loc.get("mtime_ns", 0):
                    actions.append({"op": "download", "key": R, "local": L})
                else:
                    actions.append({"op": "upload", "key": R, "local": L})
            else:
                copy = conflict_name(L, self.device, date, taken)
                taken_set.add(self.fold(copy))
                actions.append({"op": "conflict", "key": R, "local": L, "copy": copy})
        if not unsafe("no-move-detect"):
            self.find_moves(actions, scan, valid, base)
        if not unsafe("no-save-detect"):
            self.find_saves(actions, scan, base)
        for a in actions:
            if a["op"] == "delete_local" and scan.files.get(a["local"], {}).get("hash") in self.invalid_hashes:
                a["op"] = "keep"
                self.problem("renamed-to-invalid", a["local"], "another device renamed it to a name this system cannot hold; this copy is kept under its old name")
        return actions

    def find_saves(self, actions, scan, base):
        """A file gone from its folder while an ignored temp file there holds its bytes is being
        saved by an app (write the new version aside, rename the old one away, rename the new
        one in): not a delete."""
        hashes = {}
        for a in actions:
            if a["op"] != "delete_remote":
                continue
            old = base["files"].get(a["key"], {}).get("hash")
            folder = split(a["key"])[0]
            for t in scan.temps:
                if split(t)[0] != folder:
                    continue
                if t not in hashes:
                    try:
                        d = self.ops.open_dir(folder)
                        try:
                            hashes[t] = self.hash_of(d, split(t)[1])
                        finally:
                            self.ops.close_dir(d)
                    except (OSError, ThroughLink, CrossesMount):
                        hashes[t] = None
                if hashes[t] == old:
                    a["op"] = "keep"
                    self.problem("save-in-progress", a["key"], f"an app is saving it (its old version is in {split(t)[1]}); the next pass takes the result", "info")
                    break

    def find_moves(self, actions, scan, valid, base):
        """A download whose content a delete here frees is a move: renamed, not trashed and
        fetched again. A delete on the drive whose content goes up under another name is a move
        there, and no delete for the breaker."""
        leaving = defaultdict(list)
        for a in actions:
            if a["op"] == "delete_local":
                leaving[ident(scan.files[a["local"]])].append(a)
        for a in actions:
            if a["op"] == "download" and a["local"] == a["key"] and a["key"] not in scan.files:
                gone = leaving.get(ident(valid[a["key"]]))
                if gone:
                    d = gone.pop()
                    d["op"] = "move_source"
                    a["op"] = "local_move"
                    a["from"] = d["local"]
        arriving = defaultdict(int)
        for a in actions:
            if a["op"] == "upload":
                arriving[ident(scan.files[a["local"]])] += 1
        for a in actions:
            if a["op"] == "delete_remote":
                i = ident(base["files"].get(a["key"]))
                if arriving.get(i, 0) > 0:
                    arriving[i] -= 1
                    a["moved"] = True

    def held(self, plan, base):
        if self.confirm or unsafe("no-mass-delete"):
            return False
        # Deletes the user confirmed on the device that made them are not asked about again here;
        # they still go into this device's trash.
        here = [a for a in plan if a["op"] == "delete_local" and not a.get("confirmed")]
        there = [a for a in plan if a["op"] == "delete_remote" and not a.get("moved")]
        n = len(here) + len(there)
        total = len(base["files"])
        if n and ((n > MASS_MIN and n * 2 > total) or (n >= 2 and n >= total)):
            where = "here" if len(here) >= len(there) else "on the drive"
            self.problem("mass-delete-held", "", f"{n} of {total} files would be deleted {where}; nothing changed until you confirm")
            return True
        return False

    # --- upload and commit ------------------------------------------------------------------

    def upload_and_commit(self, plan, gen, scan, files):
        changes = {}
        uploaded = set()
        # Content the drive already holds (a moved or re-paired file) is named again, not sent.
        known = {e.get("hash"): e.get("blob") for e in files.values()
                 if isinstance(e, dict) and e.get("kind", "file") == "file" and e.get("codec", "raw") == "raw"}
        sends = [a for a in plan if a["op"] in ("upload", "conflict")]
        if unsafe("commit-first"):
            for a in sends:
                loc = scan.files[a["local"]]
                changes[a["key"] if a["op"] == "upload" else a["copy"]] = self.entry_of(loc, loc.get("hash"))
            gen = self.remote.commit(gen, changes)
            changes = {}
        for a in sends:
            loc = scan.files[a["local"]]
            target = a["key"] if a["op"] == "upload" else a["copy"]
            try:
                if loc["kind"] == "link":
                    blob = None
                elif loc.get("hash") in known and self.remote.has_blob(known[loc["hash"]]):
                    blob = known[loc["hash"]]
                else:
                    blob = self.call(lambda: self.put_file(a["local"], loc, target))
            except Changed:
                self.problem("changed-during-sync", a["local"], "it changed while it was sent; the next pass takes it", "info")
                a["failed"] = True
                continue
            except rem.QuotaExceeded:
                self.problem("quota-exceeded", a["local"], "the drive is full; the file stays here as it is and goes up when there is room")
                a["failed"] = True
                continue
            except rem.Transient as e:
                if unsafe("global-stall"):
                    raise
                self.problem("transient", a["local"], f"the drive answered {e.status}; the next pass tries again", "warning")
                a["failed"] = True
                continue
            except rem.RateLimited:
                self.problem("rate-limited", a["local"], "the drive asked to slow down; the next pass tries again", "warning")
                a["failed"] = True
                continue
            except rem.Unauthorized:
                raise
            changes[target] = self.entry_of(loc, blob)
            uploaded.add(target)
            step("after-blob")
        for a in plan:
            if a["op"] == "delete_remote":
                changes[a["key"]] = None
            elif a["op"] == "remote_rename":
                changes[a["from"]] = None
                changes[a["key"]] = self.entry_of(scan.files[a["local"]], scan.files[a["local"]].get("hash"))
        if not changes:
            return gen, uploaded
        committed = self.call(lambda: self.remote.commit(gen, changes, blind=unsafe("no-cas"), confirmed=self.confirm))
        step("after-commit")
        for a in sends:
            if not a.get("failed"):
                self.report["uploaded"].append(a["key"] if a["op"] == "upload" else a["copy"])
        self.report["deleted_remote"] += [a["key"] for a in plan if a["op"] == "delete_remote"]
        return committed, uploaded

    def entry_of(self, loc, blob):
        if loc["kind"] == "link":
            return {"kind": "link", "target": loc["target"], "size": 0, "mtime": loc.get("mtime_ns", 0)}
        return {"kind": "file", "hash": loc["hash"], "size": loc["size"], "blob": blob or loc["hash"],
                "exec": loc.get("exec", False), "mtime": int(now() * 1e9) if unsafe("lww") else loc.get("mtime_ns", 0), "codec": "raw"}

    def put_file(self, key, loc, target):
        rel, name = split(key)
        d = self.ops.open_dir(rel)
        try:
            step("before-upload")
            try:
                fd = self.ops.open_read(d, name)
            except (OSError, ThroughLink) as e:
                raise Changed() from e
        finally:
            self.ops.close_dir(d)
        try:
            f0 = os.fstat(fd)
            check = not unsafe("no-change-check")
            if check and (f0.st_ino, f0.st_size, f0.st_mtime_ns, f0.st_ctime_ns) != (loc["ino"], loc["size"], loc["mtime_ns"], loc["ctime_ns"]):
                raise Changed()
            h = hashlib.sha256()

            def chunks():
                first = True
                while True:
                    c = os.read(fd, CHUNK)
                    if not c:
                        return
                    h.update(c)
                    yield c
                    if first:
                        first = False
                        step("mid-read")

            blob = self.remote.put_blob(chunks(), f0.st_size, target)
            if check:
                f1 = os.fstat(fd)
                if h.hexdigest() != loc["hash"] or (f1.st_size, f1.st_mtime_ns, f1.st_ctime_ns) != (f0.st_size, f0.st_mtime_ns, f0.st_ctime_ns):
                    raise Changed()
                if f1.st_nlink == 0:
                    # Deleted while it was read: the open descriptor still reads it, but the user
                    # no longer has it.
                    raise Changed()
            return blob
        finally:
            os.close(fd)

    # --- apply here -------------------------------------------------------------------------

    def apply(self, plan, files, scan, base, uploaded):
        out = dict(base["files"])
        for a in plan:
            op = a["op"]
            if a.get("failed"):
                continue
            try:
                if op in ("agree", "upload"):
                    loc = scan.files[a["local"]]
                    out.pop(a["key"], None)
                    out[a["key"]] = self.base_entry(loc, a["local"])
                elif op == "remote_rename":
                    out.pop(a["from"], None)
                    out[a["key"]] = self.base_entry(scan.files[a["local"]], a["local"])
                elif op == "download":
                    st = self.download(a["local"], files[a["key"]], scan.files.get(a["local"]), a["key"])
                    if st is not None:
                        out[a["key"]] = self.base_entry(dict(files[a["key"]], exec=files[a["key"]].get("exec", False)), a["local"], st)
                        self.report["downloaded"].append(a["key"])
                elif op == "delete_local":
                    if self.trash(a["local"], scan.files.get(a["local"])):
                        out.pop(a["key"], None)
                        self.report["trashed"].append(a["local"])
                elif op in ("delete_remote", "forget"):
                    out.pop(a["key"], None)
                elif op == "conflict":
                    st = self.conflict(a, files[a["key"]], scan)
                    if st is not None:
                        out[a["copy"]] = self.base_entry(scan.files[a["local"]], a["copy"])
                        out[a["key"]] = self.base_entry(files[a["key"]], a["local"], st)
                        self.report["conflicts"].append(a["copy"])
                elif op in ("local_move", "local_rename"):
                    src = a.get("from") or a["local"]
                    st = self.rename_here(src, a["key"], scan.files.get(src))
                    if st is not None:
                        old = [k for k, v in out.items() if v.get("local", k) == src]
                        for k in old:
                            out.pop(k)
                        out[a["key"]] = self.base_entry(files[a["key"]], a["key"], st)
                        self.report["moved"].append(f"{src} -> {a['key']}")
            except ThroughLink as e:
                self.problem("through-link", a.get("local", a["key"]), f"{e} here is a link or no folder; nothing is written through it")
            except CrossesMount as e:
                self.problem("mount-point", a.get("local", a["key"]), f"{e} is another disk; nothing is written into it")
            except Changed:
                self.problem("changed-during-sync", a.get("local", a["key"]), "it changed during the pass; the next pass takes it", "info")
            except Bomb as e:
                self.problem("decompression-bomb", a["key"], f"its content unpacks to {e}; nothing was written")
            except HashMismatch:
                self.problem("hash-mismatch", a["key"], "the drive sent bytes that do not match the file's hash; nothing was written")
            except JailBreak as e:
                self.problem("jailbreak", a.get("local", a["key"]), str(e))
            except rem.Offline:
                self.problem("remote-offline", a["key"], "the connection dropped; the next pass fetches it", "warning")
            except (rem.Transient, rem.RateLimited) as e:
                self.problem("transient", a["key"], f"the drive answered {e.status}; the next pass tries again", "warning")
            except OSError as e:
                if e.errno == errno.ENOSPC:
                    self.problem("disk-full", a.get("local", a["key"]), "the disk is full; the old version stays as it was")
                elif e.errno in (errno.EPERM, errno.EACCES, errno.EBUSY):
                    self.problem("locked", a.get("local", a["key"]), f"it cannot be replaced ({e.strerror}); the next pass tries again")
                else:
                    self.problem("io-error", a.get("local", a["key"]), str(e))
        return out

    def base_entry(self, e, local, st=None):
        out = {"kind": e.get("kind", "file"), "local": local}
        if out["kind"] == "link":
            out["target"] = e.get("target", "")
        else:
            out.update(hash=e["hash"], size=e.get("size", 0), exec=e.get("exec", False))
        src = st if st is not None else None
        if src is not None:
            out.update(mtime_ns=src.st_mtime_ns, ctime_ns=src.st_ctime_ns, ino=src.st_ino, dev=src.st_dev)
        else:
            out.update({k: e.get(k) for k in ("mtime_ns", "ctime_ns", "ino", "dev")})
        return out

    def still(self, d, name, expect):
        """Whether the file is still what the scan found (None: still absent)."""
        if unsafe("no-recheck"):
            return True
        try:
            st = self.ops.lstat(d, name)
        except FileNotFoundError:
            return expect is None
        if expect is None:
            return False
        if expect.get("kind") == "link":
            return stat.S_ISLNK(st.st_mode)
        return stat.S_ISREG(st.st_mode) and (st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns) == (
            expect.get("ino"), expect.get("size"), expect.get("mtime_ns"), expect.get("ctime_ns"))

    def frozen_loop(self, key, state):
        """A key whose state returns to one it had within the hour, again and again, is a loop:
        it is frozen and the user asked, instead of repeating the flip for ever."""
        hist = [(t, s) for t, s in self.loops.get(key, []) if now() - t < LOOP_WINDOW]
        states = [s for _, s in hist] + [state]
        if not unsafe("no-loop-detector") and len(states) - len(set(states)) >= LOOP_REPEATS:
            self.problem("loop-frozen", key, "it keeps changing back and forth between the same versions; it is left as it is until you choose")
            return True
        hist.append((now(), state))
        self.loops[key] = hist
        return False

    def reserve_ok(self, key, size):
        if unsafe("no-reserve"):
            return True
        try:
            v = os.statvfs(self.root)
            free = v.f_bavail * v.f_frsize
        except (AttributeError, OSError):
            return True
        if free - size < self.cfg.get("reserve_bytes", 0):
            self.problem("disk-reserve", key, f"{size} bytes would leave less than the {self.cfg.get('reserve_bytes')} bytes this disk keeps free")
            return False
        return True

    def download(self, local, entry, expect, key):
        step("download-start")
        if not self.reserve_ok(key, entry.get("size", 0)):
            return None
        if self.frozen_loop(local, ident(entry)):
            return None
        rel, name = split(local)
        tmp = f"{TMP_PREFIX}{uuid.uuid4().hex[:12]}"
        rec = {"id": uuid.uuid4().hex, "op": "download", "local": local, "tmp": tmp}
        self.journal(rec)
        d = self.ops.open_dir(rel, create=True)
        try:
            if entry.get("kind") == "link":
                self.ops.symlink(entry["target"], d, tmp)
            elif unsafe("write-in-place"):
                fd = (self.ops.open_in_place(d, name) if isinstance(self.ops, PathOps)
                      else os.open(name, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o644, dir_fd=d))
                try:
                    self.write_blob(fd, entry, key)
                finally:
                    os.close(fd)
                self.journal({"id": rec["id"], "done": True})
                if expect is not None:
                    self.oplog("overwrite", local)
                return self.ops.lstat(d, name)
            else:
                fd = self.ops.create(d, tmp, 0o600)
                try:
                    self.write_blob(fd, entry, key)
                    mode = 0o755 if entry.get("exec") else 0o644
                    if unsafe("mode-apply") and "mode" in entry:
                        mode = int(entry["mode"]) & 0o7777
                    if hasattr(os, "fchmod"):
                        os.fchmod(fd, mode)
                    mtime = entry.get("mtime")
                    if isinstance(mtime, int) and mtime > 0 and os.utime in os.supports_fd:
                        # The writer's modification time comes along; the merge never decides by
                        # it, people and other tools do.
                        os.utime(fd, ns=(mtime, mtime))
                    os.fsync(fd)
                finally:
                    os.close(fd)
            step("before-rename")
            if not self.still(d, name, expect):
                raise Changed()
            self.ops.rename(d, tmp, d, name)
            self.ops.fsync_dir(d)
            self.journal({"id": rec["id"], "done": True})
            if expect is not None:
                self.oplog("overwrite", local)
            step("after-rename")
            return self.ops.lstat(d, name)
        except BaseException:
            try:
                self.ops.unlink(d, tmp)
            except (OSError, JailBreak):
                pass
            raise
        finally:
            self.ops.close_dir(d)

    def write_blob(self, fd, entry, key):
        f = self.call(lambda: self.remote.get_blob(entry["blob"], key))
        h = hashlib.sha256()
        cap = None if unsafe("no-bomb-cap") else entry.get("size", 0)
        try:
            if entry.get("codec") == "zlib":
                chunks = zlib_chunks(f, cap)
            else:
                def raw():
                    n = 0
                    while True:
                        c = f.read(CHUNK)
                        if not c:
                            return
                        n += len(c)
                        if cap is not None and n > cap:
                            raise Bomb(f"more than the {cap} bytes it declares")
                        yield c
                chunks = raw()
            for c in chunks:
                h.update(c)
                view = memoryview(c)
                while view:
                    n = os.write(fd, view)
                    view = view[n:]
        finally:
            f.close()
        if h.hexdigest() != entry.get("hash") and not unsafe("no-verify"):
            raise HashMismatch()

    def trash(self, local, expect):
        if self.frozen_loop(local, None):
            return False
        rel, name = split(local)
        d = self.ops.open_dir(rel)
        try:
            if not self.still(d, name, expect):
                raise Changed()
            if unsafe("hard-delete"):
                self.ops.unlink(d, name)
            else:
                stamp = time.strftime("%Y%m%d-%H%M%S", time.gmtime(now())) + f"-{uuid.uuid4().hex[:6]}"
                td = self.ops.open_dir(f"{META}/trash/{stamp}/{rel}", create=True)
                try:
                    self.journal({"id": uuid.uuid4().hex, "op": "trash", "local": local, "done": True})
                    self.ops.rename(d, name, td, name)
                    self.ops.fsync_dir(td)
                finally:
                    self.ops.close_dir(td)
            self.ops.fsync_dir(d)
        finally:
            self.ops.close_dir(d)
        self.oplog("trash" if not unsafe("hard-delete") else "unlink", local)
        self.prune(rel)
        return True

    def prune(self, rel):
        """Folders a delete left empty go too, up to the root."""
        while rel:
            parent, name = split(rel.rstrip("/"))
            try:
                d = self.ops.open_dir(parent)
            except (OSError, ThroughLink, CrossesMount):
                return
            try:
                self.ops.rmdir(d, name)
            except (OSError, JailBreak):
                return
            finally:
                self.ops.close_dir(d)
            rel = parent

    def conflict(self, a, entry, scan):
        local, copy = a["local"], a["copy"]
        rel, name = split(local)
        _, cname = split(copy)
        if self.frozen_loop(local, ident(entry)):
            return None
        rec = {"id": uuid.uuid4().hex, "op": "conflict", "local": local, "copy": copy, "hash": scan.files[local].get("hash")}
        self.journal(rec)
        step("conflict-start")
        d = self.ops.open_dir(rel)
        try:
            if not self.still(d, name, scan.files[local]):
                raise Changed()
            self.ops.rename(d, name, d, cname)
            self.ops.fsync_dir(d)
        finally:
            self.ops.close_dir(d)
        step("conflict-renamed")
        st = self.download(local, entry, None, a["key"])
        self.journal({"id": rec["id"], "done": True})
        self.oplog("conflict", local, copy=copy)
        return st

    def rename_here(self, src, dst, expect):
        srel, sname = split(src)
        drel, dname = split(dst)
        sd = self.ops.open_dir(srel)
        try:
            if not self.still(sd, sname, expect):
                raise Changed()
            dd = self.ops.open_dir(drel, create=True)
            try:
                if self.fold(src) == self.fold(dst) and src != dst:
                    # A case-only rename on a disk that ignores case goes through a third name.
                    tmp = f"{TMP_PREFIX}{uuid.uuid4().hex[:12]}"
                    self.ops.rename(sd, sname, dd, tmp)
                    self.ops.rename(dd, tmp, dd, dname)
                else:
                    try:
                        self.ops.lstat(dd, dname)
                        raise Changed()
                    except FileNotFoundError:
                        pass
                    self.ops.rename(sd, sname, dd, dname)
                self.ops.fsync_dir(dd)
                st = self.ops.lstat(dd, dname)
            finally:
                self.ops.close_dir(dd)
        finally:
            self.ops.close_dir(sd)
        self.oplog("move", src, to=dst)
        self.prune(srel)
        return st


def probe_fs(root):
    """Whether the disk under `root` ignores case, and whether it ignores Unicode normalization."""
    meta = os.path.join(root, META)
    a = os.path.join(meta, "probe-Aa")
    with open(a, "w"):
        pass
    ci = os.path.exists(os.path.join(meta, "probe-aA"))
    os.unlink(a)
    nfd = os.path.join(meta, "probe-é")
    try:
        with open(nfd, "w"):
            pass
        ni = os.path.exists(os.path.join(meta, "probe-é"))
        os.unlink(nfd)
    except OSError:
        ni = True
    return ci, ni


def probe_windows_names(root):
    """Whether the disk refuses names Windows refuses (FAT and exFAT do, also on macOS and
    Linux): then those names are invalid here, whatever the system."""
    meta = os.path.join(root, META)
    for name in ("probe-a:b", "probe-q?", "probe-dot."):
        p = os.path.join(meta, name)
        try:
            with open(p, "w"):
                pass
        except OSError:
            return True
        listed = os.listdir(meta)
        os.unlink(p)
        if name not in listed:
            return True
    return False


def here():
    if sys.platform == "darwin":
        return "macos"
    if sys.platform.startswith("win"):
        return "windows"
    return "linux"


def cmd_pair(args):
    os.makedirs(args.state, mode=0o700, exist_ok=True)
    os.chmod(args.state, 0o700)
    os.makedirs(os.path.join(args.root, META), exist_ok=True)
    marker_path = os.path.join(args.root, META, "root-id")
    marker = read_json(marker_path)
    if not marker:
        marker = {"id": uuid.uuid4().hex, "created": now()}
        write_json(marker_path, marker)
    ci, ni = probe_fs(args.root)
    cfg = {
        "root": os.path.abspath(args.root), "remote": os.path.abspath(args.remote), "device": args.device,
        "root_id": marker["id"], "case_insensitive": ci, "norm_insensitive": ni, "here": args.here or here(),
        "links": args.links, "reserve_bytes": args.reserve, "max_file_bytes": args.max_file,
        "windows_names": probe_windows_names(args.root),
        "settle_ms": args.settle_ms,
    }
    write_json(os.path.join(args.state, "config.json"), cfg)
    return 0


def cmd_unpair(args):
    cfg = read_json(os.path.join(args.state, "config.json")) or {}
    if unsafe("unpair-wipes") and cfg.get("root"):
        for name in os.listdir(cfg["root"]):
            if name != META:
                p = os.path.join(cfg["root"], name)
                if os.path.isdir(p) and not os.path.islink(p):
                    shutil.rmtree(p)
                else:
                    os.unlink(p)
    shutil.rmtree(args.state, ignore_errors=True)
    return 0


def main(argv=None):
    ap = argparse.ArgumentParser(prog="refsync")
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("pair")
    p.add_argument("--root", required=True)
    p.add_argument("--state", required=True)
    p.add_argument("--remote", required=True)
    p.add_argument("--device", required=True)
    p.add_argument("--links", default="skip", choices=["skip", "in-root"])
    p.add_argument("--reserve", type=int, default=0)
    p.add_argument("--max-file", type=int, default=1 << 40)
    p.add_argument("--here", choices=["macos", "linux", "windows"])
    p.add_argument("--settle-ms", type=int, default=0)
    s = sub.add_parser("sync")
    s.add_argument("--state", required=True)
    s.add_argument("--confirm-deletes", action="store_true")
    u = sub.add_parser("unpair")
    u.add_argument("--state", required=True)
    args = ap.parse_args(argv)
    if args.cmd == "pair":
        return cmd_pair(args)
    if args.cmd == "unpair":
        return cmd_unpair(args)
    return Engine(args.state, confirm=args.confirm_deletes).run()


if __name__ == "__main__":
    sys.exit(main())
