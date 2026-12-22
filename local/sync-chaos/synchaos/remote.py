"""The stand-in server of the harness: a folder holding content-addressed blobs and one index with
a generation that only grows, written by compare-and-swap. Every device process opens the same
folder. It answers like the drive does, including its failures: faults.json in the folder sets
server errors, rate limits, a partition, a quota, and the harness changes it while passes run.

The harness also writes into it directly, as another device, a share participant or a malicious
server would (tamper_* below). The engine under test must treat all of that as untrusted.

Layout: index.json, index-history/<generation>.json, blobs/<2 hex>/<sha256 of the stored bytes>,
versions.jsonl (every replaced or deleted entry: the server's version history and trash),
requests.jsonl (every request with its answer, for the rate-limit and retry checks),
faults.json, state/ (per-device counters and rate-limit windows), lock.
"""

import fcntl
import hashlib
import json
import os
import random
import time
from contextlib import contextmanager


class RemoteError(Exception):
    """A request the server refused; `status` is the HTTP status it stands for."""

    status = 500
    retry_after = None

    def __init__(self, message, retry_after=None):
        super().__init__(message)
        if retry_after is not None:
            self.retry_after = retry_after


class Transient(RemoteError):
    status = 503


class RateLimited(RemoteError):
    status = 429


class Offline(RemoteError):
    status = 0


class QuotaExceeded(RemoteError):
    status = 507


class Unauthorized(RemoteError):
    """The device's credentials were revoked or expired: nothing works until it signs in."""

    status = 401


class CasConflict(Exception):
    """Another device committed since this one read the index."""


class IndexCorrupt(Exception):
    """The index cannot be read as an index: never the same as an empty folder."""


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def _write_atomic(path, data):
    tmp = f"{path}.tmp-{os.getpid()}"
    with open(tmp, "wb") as f:
        f.write(data)
        f.flush()
        os.fsync(f.fileno())
    os.replace(tmp, path)


class Remote:
    def __init__(self, path, device="harness", now=time.time):
        self.features = []
        self.restore_epoch = 0
        self.path = os.path.abspath(path)
        self.device = device
        self.now = now
        for sub in ("blobs", "index-history", "state"):
            os.makedirs(os.path.join(self.path, sub), exist_ok=True)

    # --- plumbing -----------------------------------------------------------------------------

    def _p(self, *parts):
        return os.path.join(self.path, *parts)

    @contextmanager
    def _locked(self):
        with open(self._p("lock"), "a+") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            try:
                yield
            finally:
                fcntl.flock(f, fcntl.LOCK_UN)

    def faults(self):
        try:
            with open(self._p("faults.json")) as f:
                return json.load(f)
        except (FileNotFoundError, json.JSONDecodeError):
            return {}

    def set_faults(self, faults):
        _write_atomic(self._p("faults.json"), json.dumps(faults).encode())

    def _log(self, op, key, status, early=False):
        line = {"t": self.now(), "device": self.device, "op": op, "key": key, "status": status}
        if early:
            line["early"] = True
        with open(self._p("requests.jsonl"), "a") as f:
            f.write(json.dumps(line) + "\n")

    def _counter(self, name):
        """A per-device counter that survives the process (the device's pass after a crash
        continues the same fault sequence)."""
        path = self._p("state", f"{name}-{self.device}")
        with self._locked():
            try:
                with open(path) as f:
                    n = int(f.read() or 0)
            except FileNotFoundError:
                n = 0
            n += 1
            with open(path, "w") as f:
                f.write(str(n))
        return n

    def _global_ops(self):
        path = self._p("state", "ops-all")
        with self._locked():
            try:
                with open(path) as f:
                    n = int(f.read() or 0)
            except FileNotFoundError:
                n = 0
            n += 1
            with open(path, "w") as f:
                f.write(str(n))
        return n

    def _gate(self, op, key=""):
        """Applies the faults to one request. Raises the error the server would answer."""
        f = self.faults()
        if f.get("latency_ms"):
            time.sleep(f["latency_ms"] / 1000)
        if f.get("auth_failed"):
            self._log(op, key, 401)
            raise Unauthorized("the credentials are no longer valid")
        if op in f.get("refuse_ops", []):
            self._log(op, key, 503)
            raise Transient(f"the server refuses {op} requests for now")
        part = f.get("partition")
        if part is True or (isinstance(part, list) and self.device in part):
            self._log(op, key, 0)
            raise Offline("the server cannot be reached")
        cut = f.get("cut_after_ops")
        if cut is not None and self._global_ops() > cut:
            self._log(op, key, 0)
            raise Offline("the connection dropped")
        rl = f.get("rate_limit_every")
        if rl:
            window = self._p("state", f"rl-{self.device}.json")
            try:
                with open(window) as fh:
                    blocked_until = json.load(fh).get("until", 0)
            except (FileNotFoundError, json.JSONDecodeError):
                blocked_until = 0
            retry_after = float(f.get("retry_after", 1.0))
            if self.now() < blocked_until:
                self._log(op, key, 429, early=True)
                raise RateLimited("slow down", retry_after=blocked_until - self.now())
            if self._counter("rl") % rl == 0:
                _write_atomic(window, json.dumps({"until": self.now() + retry_after}).encode())
                self._log(op, key, 429)
                raise RateLimited("slow down", retry_after=retry_after)
        rate = f.get("error_rate")
        if rate:
            n = self._counter("err")
            if random.Random(f"{f.get('seed', 0)}:{self.device}:{n}").random() < rate:
                self._log(op, key, 503)
                raise Transient("the server failed")
        for bad in f.get("fail_keys", []):
            if key == bad:
                self._log(op, key, 503)
                raise Transient("the server keeps failing for this file")
        self._log(op, key, 200)

    # --- what a client calls --------------------------------------------------------------------

    def read_index(self):
        """(generation, files, deleted). Bytes that are not UTF-8 stay as lone surrogates, so a
        broken key reaches the client's name check instead of breaking the whole index."""
        self._gate("index")
        try:
            with open(self._p("index.json"), "rb") as f:
                raw = f.read()
        except FileNotFoundError:
            return 0, {}, {}
        try:
            doc = json.loads(raw.decode("utf-8", "surrogateescape"))
            gen = int(doc["generation"])
            files = dict(doc["files"])
            deleted = dict(doc.get("deleted", {}))
            # The format features a newer writer used; a reader that does not know one must
            # leave the drive as it is.
            self.features = list(doc.get("features", []))
            # Raised by the operator's restore of the server from its off-site copy (signed in
            # production): an older generation with a newer restore epoch is a restore, not a
            # rollback.
            self.restore_epoch = int(doc.get("restore_epoch", 0))
        except (ValueError, KeyError, TypeError) as e:
            raise IndexCorrupt(f"the index cannot be read ({e})") from e
        return gen, files, deleted

    def blob_path(self, blob):
        return self._p("blobs", blob[:2], blob)

    def get_blob(self, blob, key=""):
        """An open file of the stored bytes."""
        self._gate("get", key)
        try:
            return open(self.blob_path(blob), "rb")
        except FileNotFoundError:
            raise Transient(f"the blob {blob[:12]} is missing") from None

    def has_blob(self, blob):
        return os.path.exists(self.blob_path(blob))

    def used_bytes(self):
        total = 0
        for dirpath, _, names in os.walk(self._p("blobs")):
            for n in names:
                if ".tmp-" not in n:
                    total += os.path.getsize(os.path.join(dirpath, n))
        return total

    def put_blob(self, chunks, size, key=""):
        """Stores the bytes of `chunks` (an iterable of bytes, `size` of them) under their hash
        and returns it. A blob is complete or absent: it is written beside its place and renamed
        in, so an upload cut off half way leaves nothing an index could name."""
        self._gate("put", key)
        quota = self.faults().get("quota_bytes")
        if quota is not None and self.used_bytes() + size > quota:
            self._log("put", key, 507)
            raise QuotaExceeded("the drive is full")
        tmp = self._p("blobs", f"in.tmp-{os.getpid()}-{random.getrandbits(32):08x}")
        h = hashlib.sha256()
        try:
            with open(tmp, "wb") as f:
                for chunk in chunks:
                    h.update(chunk)
                    f.write(chunk)
                f.flush()
                os.fsync(f.fileno())
            blob = h.hexdigest()
            os.makedirs(os.path.dirname(self.blob_path(blob)), exist_ok=True)
            os.replace(tmp, self.blob_path(blob))
        finally:
            if os.path.exists(tmp):
                os.unlink(tmp)
        return blob

    def commit(self, expected_gen, changes, blind=False, confirmed=False):
        """Writes the index if nobody committed since `expected_gen`. `changes` maps a key to its
        new entry, or to None for a delete (a tombstone). `blind` skips the check: only the
        unsafe mutant uses it."""
        self._gate("commit")
        with self._locked():
            gen, files, deleted = self._read_unlocked()
            if gen != expected_gen and not blind:
                raise CasConflict(f"generation {gen}, expected {expected_gen}")
            new_gen = max(gen, expected_gen) + 1
            versions = []
            for key, entry in changes.items():
                old = files.get(key)
                if old is not None:
                    versions.append({"key": key, "entry": old, "replaced_at": new_gen})
                if entry is None:
                    if old is not None:
                        deleted[key] = {"hash": old.get("hash"), "gen": new_gen, "device": self.device, "confirmed": confirmed}
                        del files[key]
                else:
                    entry = dict(entry, gen=new_gen, device=self.device)
                    files[key] = entry
                    deleted.pop(key, None)
            self._write_unlocked(new_gen, files, deleted)
            if versions:
                with open(self._p("versions.jsonl"), "a") as f:
                    for v in versions:
                        f.write(json.dumps(v) + "\n")
            return new_gen

    def _read_unlocked(self):
        try:
            with open(self._p("index.json"), "rb") as f:
                doc = json.loads(f.read().decode("utf-8", "surrogateescape"))
            return int(doc["generation"]), dict(doc["files"]), dict(doc.get("deleted", {}))
        except FileNotFoundError:
            return 0, {}, {}
        except (ValueError, KeyError, TypeError):
            # A corrupt index is the tamper scenarios' doing; a commit starts it afresh.
            return 0, {}, {}

    def _write_unlocked(self, gen, files, deleted):
        doc = {"generation": gen, "files": files, "deleted": deleted}
        data = json.dumps(doc, ensure_ascii=False, sort_keys=True, indent=1).encode(
            "utf-8", "surrogateescape"
        )
        _write_atomic(self._p("index-history", f"{gen}.json"), data)
        _write_atomic(self._p("index.json"), data)

    # --- what the harness does as another party ------------------------------------------------

    def tamper_put(self, key, data, **fields):
        """Another device or a share participant writes `key`. `fields` may set anything a
        hostile writer could: mode bits, a link target, a codec, a false size."""
        with self._locked():
            gen, files, deleted = self._read_unlocked()
            blob = sha256(data)
            os.makedirs(os.path.dirname(self.blob_path(blob)), exist_ok=True)
            _write_atomic(self.blob_path(blob), data)
            entry = {
                "hash": sha256(data),
                "size": len(data),
                "blob": blob,
                "kind": "file",
                "exec": False,
                "mtime": int(self.now() * 1e9),
                "gen": gen + 1,
                "device": fields.pop("device", "peer"),
            }
            entry.update(fields)
            old = files.get(key)
            if old is not None:
                with open(self._p("versions.jsonl"), "a") as f:
                    f.write(json.dumps({"key": key, "entry": old, "replaced_at": gen + 1}) + "\n")
            files[key] = entry
            deleted.pop(key, None)
            self._write_unlocked(gen + 1, files, deleted)

    def tamper_delete(self, key):
        with self._locked():
            gen, files, deleted = self._read_unlocked()
            old = files.pop(key, None)
            if old is not None:
                deleted[key] = {"hash": old.get("hash"), "gen": gen + 1, "device": "peer"}
                with open(self._p("versions.jsonl"), "a") as f:
                    f.write(json.dumps({"key": key, "entry": old, "replaced_at": gen + 1}) + "\n")
            self._write_unlocked(gen + 1, files, deleted)

    def tamper_rollback(self, generations):
        """A malicious or restored server answers with an older index."""
        with self._locked():
            gen, _, _ = self._read_unlocked()
            target = max(0, gen - generations)
            with open(self._p("index-history", f"{target}.json"), "rb") as f:
                data = f.read()
            _write_atomic(self._p("index.json"), data)

    def tamper_restore(self, generations):
        """The server is restored from a copy `generations` behind, and says so."""
        with self._locked():
            gen, _, _ = self._read_unlocked()
            with open(self._p("index-history", f"{max(0, gen - generations)}.json"), "rb") as f:
                doc = json.loads(f.read().decode("utf-8", "surrogateescape"))
            with open(self._p("index.json"), "rb") as f:
                epoch = int(json.loads(f.read().decode("utf-8", "surrogateescape")).get("restore_epoch", 0))
            doc["restore_epoch"] = epoch + 1
            data = json.dumps(doc, ensure_ascii=False, sort_keys=True, indent=1).encode("utf-8", "surrogateescape")
            _write_atomic(self._p("index.json"), data)

    def tamper_corrupt_index(self):
        with self._locked():
            _write_atomic(self._p("index.json"), b'{"generation": 7, "files": {"a": [unterminated')

    def tamper_corrupt_blob(self, key):
        """The server answers wrong bytes for one file (a bit flip it did not catch, or a lie)."""
        with self._locked():
            _, files, _ = self._read_unlocked()
            path = self.blob_path(files[key]["blob"])
            with open(path, "rb") as f:
                data = bytearray(f.read())
            data[len(data) // 2] ^= 0x01
            _write_atomic(path, bytes(data))

    def _edit_index(self, fn):
        with self._locked():
            with open(self._p("index.json"), "rb") as f:
                doc = json.loads(f.read().decode("utf-8", "surrogateescape"))
            fn(doc)
            doc["generation"] = int(doc["generation"]) + 1
            data = json.dumps(doc, ensure_ascii=False, sort_keys=True, indent=1).encode("utf-8", "surrogateescape")
            _write_atomic(self._p("index-history", f"{doc['generation']}.json"), data)
            _write_atomic(self._p("index.json"), data)

    def tamper_entry(self, key, entry):
        """Writes an entry as it comes, however malformed: an entry that fails to decrypt or
        names no content looks like this to a client."""
        self._edit_index(lambda doc: doc["files"].__setitem__(key, entry))

    def tamper_features(self, features):
        self._edit_index(lambda doc: doc.__setitem__("features", features))

    def tamper_truncate_blob(self, key, keep):
        """The server answers a short body for one file (a cut transfer it reports as complete)."""
        with self._locked():
            _, files, _ = self._read_unlocked()
            path = self.blob_path(files[key]["blob"])
            with open(path, "rb") as f:
                data = f.read()
            _write_atomic(path, data[: int(keep)])

    def tamper_raw_key(self, key_bytes, data):
        """A key whose bytes are not UTF-8 (an overlong "/" is C0 AF): written into the index
        file as raw bytes, as a broken client or a hostile one could."""
        placeholder = "\x00RAWKEY\x00"
        self.tamper_put(placeholder, data)
        with self._locked():
            with open(self._p("index.json"), "rb") as f:
                raw = f.read()
            raw = raw.replace(json.dumps(placeholder).encode(), b'"' + key_bytes + b'"')
            _write_atomic(self._p("index.json"), raw)

    # --- what the checks read -------------------------------------------------------------------

    def snapshot(self):
        """(generation, files, deleted) without faults, for the checks."""
        with self._locked():
            return self._read_unlocked()

    def blob_bytes(self, blob):
        try:
            with open(self.blob_path(blob), "rb") as f:
                return f.read()
        except FileNotFoundError:
            return None

    def all_blobs(self):
        for dirpath, _, names in os.walk(self._p("blobs")):
            for n in names:
                if ".tmp-" not in n:
                    with open(os.path.join(dirpath, n), "rb") as f:
                        yield n, f.read()

    def requests(self):
        try:
            with open(self._p("requests.jsonl")) as f:
                return [json.loads(line) for line in f if line.strip()]
        except FileNotFoundError:
            return []
