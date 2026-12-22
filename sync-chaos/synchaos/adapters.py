"""The sync clients the scenarios drive (SyncClient), so the same scenario file runs against the
reference engine, the existing azcloud-kit sync through the azcloud command line, and the v1
engine through its command line `azsync`.

Problem codes are the harness's vocabulary (refsync uses them as they are); an adapter for
another engine maps its own messages onto them, and a scenario whose code an engine cannot
report fails there: a silent skip is a bug of the engine, not of the scenario.
"""

import json
import os
import re
import shutil
import subprocess
import sys

from .remote import Remote

HERE = os.path.dirname(os.path.abspath(__file__))


class Pending(Exception):
    """The client cannot run this yet; the reason is the scenario's result."""


class Result:
    def __init__(self, code, out="", err=""):
        self.code = code
        self.out = out
        self.err = err


class SyncClient:
    name = "base"
    caps = frozenset()
    # The folder at the root the client keeps its own files in (root marker, trash): `{own}`.
    own_dir = ".azsync"

    def pair(self, world, dev):
        raise NotImplementedError

    def command(self, world, dev, confirm=False):
        """The argv and environment of one pass (run by the harness, in the foreground or not)."""
        raise NotImplementedError

    def unpair(self, world, dev):
        raise NotImplementedError

    def problems(self, world, dev):
        return []

    def remote_files(self, world):
        """{key: entry} of the drive as the client's peers see it."""
        raise NotImplementedError

    def remote_blob(self, world, entry):
        raise NotImplementedError

    def remote_blobs(self, world):
        raise NotImplementedError

    def ops(self, world, dev):
        return []

    def last_report(self, world, dev):
        return {}

    def trash_dirs(self, world, dev):
        return []

    def base_files(self, world, dev):
        """The files of the device's state that hold its base (what `corrupt_state` damages)."""
        return ["base.json"]


class ReferenceClient(SyncClient):
    """The harness's own engine (refsync), optionally with one protection switched off."""

    caps = frozenset({"tamper", "faults", "pause", "crash", "clock", "links-policy", "reserve"})

    def __init__(self, mutant=None):
        self.mutant = mutant
        self.name = "reference" if mutant is None else f"mutant:{mutant}"

    def _env(self, world, dev, extra=None):
        env = dict(os.environ)
        env["PYTHONPATH"] = os.path.dirname(HERE) + os.pathsep + env.get("PYTHONPATH", "")
        env["REFSYNC_JAIL"] = world.run
        env.pop("REFSYNC_UNSAFE", None)
        if self.mutant:
            env["REFSYNC_UNSAFE"] = self.mutant.replace("+", ",")
        if dev.clock:
            env["REFSYNC_CLOCK_OFFSET"] = str(dev.clock)
        env.update(extra or {})
        return env

    def pair(self, world, dev):
        argv = [sys.executable, "-m", "synchaos.refsync", "pair", "--root", dev.root, "--state", dev.state,
                "--remote", world.remote_dir, "--device", dev.name, "--links", dev.links,
                "--reserve", str(dev.reserve), "--max-file", str(dev.max_file)]
        if dev.here:
            argv += ["--here", dev.here]
        if dev.settle_ms:
            argv += ["--settle-ms", str(dev.settle_ms)]
        subprocess.run(argv, env=self._env(world, dev), check=True, capture_output=True)

    def command(self, world, dev, confirm=False, env=None):
        argv = [sys.executable, "-m", "synchaos.refsync", "sync", "--state", dev.state]
        if confirm:
            argv.append("--confirm-deletes")
        return argv, self._env(world, dev, env)

    def unpair(self, world, dev):
        subprocess.run([sys.executable, "-m", "synchaos.refsync", "unpair", "--state", dev.state],
                       env=self._env(world, dev), check=True, capture_output=True)

    def problems(self, world, dev):
        try:
            with open(os.path.join(dev.state, "problems.json"), encoding="utf-8") as f:
                return json.load(f)
        except (FileNotFoundError, json.JSONDecodeError):
            return []

    def remote_files(self, world):
        return Remote(world.remote_dir).snapshot()[1]

    def remote_blob(self, world, entry):
        return Remote(world.remote_dir).blob_bytes(entry.get("blob") or entry.get("hash") or "")

    def remote_blobs(self, world):
        return [data for _, data in Remote(world.remote_dir).all_blobs()]

    def last_report(self, world, dev):
        try:
            with open(os.path.join(dev.state, "report.json"), encoding="utf-8") as f:
                return json.load(f)
        except (FileNotFoundError, json.JSONDecodeError):
            return {}

    def ops(self, world, dev):
        try:
            with open(os.path.join(dev.state, "ops.jsonl"), encoding="utf-8") as f:
                return [json.loads(line) for line in f if line.strip()]
        except FileNotFoundError:
            return []

    def trash_dirs(self, world, dev):
        return [os.path.join(dev.root, ".azsync", "trash")]


class AzcloudClient(SyncClient):
    """The sync AzDrive ships today (azcloud-kit's sync, through `azcloud sync`), on a plain
    drive of a running local stack. It takes no harness faults or tampering: those scenarios
    are skipped for it with that reason. Problems come from the pass's --json report: each
    report's structured `problems` (the harness's codes), and the sentences of older builds."""

    name = "azcloud"
    caps = frozenset({"stack"})
    own_dir = ".azlin/sync"
    MAP = [
        (r"symbolic link", "symlink-skipped"),
        (r"not a regular file", "special-file"),
        (r"cannot be a key|name is not UTF-8", "bad-name"),
        (r"same name to this disk", "name-collision"),
        (r"cannot be read", "unreadable"),
        (r"changed", "changed-during-sync"),
        (r"would delete|mass", "mass-delete-held"),
    ]

    def __init__(self):
        self.bin = os.environ.get("AZCLOUD_BIN") or shutil.which("azcloud")
        if not self.bin or not os.environ.get("AZLIN_TOKEN_URL"):
            raise Pending("azcloud needs AZCLOUD_BIN and a running stack (. local/state/env: AZLIN_TOKEN_URL)")
        self.reports = {}

    def _run(self, dev, *args, check=True):
        argv = [self.bin, "--state-dir", dev.state, "--device-name", dev.name, "--json", *args]
        return subprocess.run(argv, capture_output=True, text=True, check=check)

    def pair(self, world, dev):
        os.makedirs(dev.root, exist_ok=True)
        # The account is made once; a device paired again (after an unpair wiped its state)
        # joins it through a device that is still signed in.
        signed_in = [d for d in world.devices if d is not dev and os.path.isdir(d.state) and os.listdir(d.state)]
        if not signed_in and not getattr(world, "azcloud_signed_up", False):
            self._run(dev, "signup", "--plaintext")
            world.azcloud_signed_up = True
        else:
            inviter = signed_in[0] if signed_in else world.devices[0]
            code = os.path.join(world.run, f"join-{dev.name}")
            self._run(inviter, "invite", "--out", code)
            self._run(dev, "join", "--code-file", code)

    def prefix(self, world):
        return f"sync-chaos/{os.path.basename(os.path.dirname(world.run))}-{os.getpid()}/"

    def command(self, world, dev, confirm=False, env=None):
        argv = [self.bin, "--state-dir", dev.state, "--device-name", dev.name, "--json", "sync", dev.root,
                "--prefix", self.prefix(world), "--disk-reserve", str(dev.reserve)]
        if dev.settle_ms:
            argv += ["--file-settle-ms", str(dev.settle_ms)]
        if dev.max_file < 1 << 40:
            # The largest file this device takes, in whole MiB (FAT32's 4 GiB - 1 is 4095).
            argv += ["--max-file-mb", str(dev.max_file // (1024 * 1024))]
        if confirm:
            argv.append("--allow-mass-delete")
        return argv, dict(os.environ, **(env or {}))

    def unpair(self, world, dev):
        shutil.rmtree(dev.state, ignore_errors=True)

    def _reports(self, dev):
        doc = self.reports.get(dev.name) or {}
        return doc.get("reports") or ([doc] if doc else [])

    def problems(self, world, dev):
        out = []
        for report in self._reports(dev):
            listed = report.get("problems") or []
            for p in listed:
                out.append({"code": p.get("code"), "key": p.get("key", ""), "detail": p.get("detail", ""),
                            "severity": p.get("severity", "error")})
            if listed:
                continue
            # A build without structured problems: its sentences.
            for key, why in report.get("skipped", []):
                out.append({"code": self.code_of(why), "key": key, "detail": why})
            for line in report.get("changed_during_sync", []):
                out.append({"code": "changed-during-sync", "key": line.split(":")[0], "detail": line})
            if report.get("mass_delete"):
                out.append({"code": "mass-delete-held", "key": "", "detail": json.dumps(report["mass_delete"])})
        return out

    def last_report(self, world, dev):
        out = {}
        for report in self._reports(dev):
            if report.get("files_up"):
                out["uploaded"] = report["files_up"]
            if report.get("files_down"):
                out["downloaded"] = report["files_down"]
            if report.get("trashed"):
                out["trashed"] = report["trashed"]
            if report.get("deleted_there"):
                out["deleted_remote"] = report["deleted_there"]
            if report.get("conflicts"):
                out["conflicts"] = report["conflicts"]
        return out

    def trash_dirs(self, world, dev):
        return [os.path.join(dev.root, ".azlin", "sync", "trash")]

    def code_of(self, why):
        for pattern, code in self.MAP:
            if re.search(pattern, why):
                return code
        return "other"

    def remote_files(self, world):
        dev = world.devices[0]
        out = self._run(dev, "down", f"{self.prefix(world)}.azlin/index.json", os.path.join(world.run, "index.json"), check=False)
        if out.returncode:
            return {}
        with open(os.path.join(world.run, "index.json")) as f:
            doc = json.load(f)
        return {k: dict(v, blob=v.get("hash")) for k, v in doc.get("files", {}).items()}

    def remote_blob(self, world, entry):
        dev = world.devices[0]
        h = entry.get("hash", "")
        dest = os.path.join(world.run, "blob")
        out = self._run(dev, "down", f"{self.prefix(world)}.azlin/blobs/{h[:2]}/{h}", dest, check=False)
        if out.returncode:
            return None
        with open(dest, "rb") as f:
            return f.read()

    def remote_blobs(self, world):
        return [b for b in (self.remote_blob(world, e) for e in self.remote_files(world).values()) if b is not None]


class EngineV1Client(SyncClient):
    """The v1 engine: azcloud-kit's sync with its engine around it (journal, loop detector,
    operations log, problem list, bounded retries, quarantine marks, the base database),
    through its command line `azsync`, against the harness's own drive folder. It speaks the
    folder's format and answers its faults, so it takes every fault and tampering the
    reference takes. Build: `cargo build -p azcloud-kit --features state-db --bin azsync`
    in azul; `AZSYNC_BIN` names the binary."""

    name = "engine"
    # No "links-policy": the v1 engine takes no link objects from the drive yet (every link
    # entry is refused, `link-refused`), so `links = "in-root"` has nothing to switch on.
    caps = frozenset({"tamper", "faults", "pause", "crash", "clock", "reserve"})
    own_dir = ".azlin/sync"

    def __init__(self):
        self.bin = os.environ.get("AZSYNC_BIN") or shutil.which("azsync")
        if not self.bin:
            raise Pending("the engine needs AZSYNC_BIN (azul: cargo build -p azcloud-kit --features state-db --bin azsync)")

    def _env(self, world, dev, extra=None):
        env = dict(os.environ)
        for k in ("AZSYNC_CRASH_AT", "AZSYNC_PAUSE_AT", "AZSYNC_CLOCK_OFFSET"):
            env.pop(k, None)
        if dev.clock:
            env["AZSYNC_CLOCK_OFFSET"] = str(dev.clock)
        # The harness names its faults after the reference; the engine reads its own names.
        for k, v in (extra or {}).items():
            env[k.replace("REFSYNC_", "AZSYNC_", 1)] = v
        return env

    def pair(self, world, dev):
        argv = [self.bin, "pair", "--root", dev.root, "--state", dev.state, "--remote", world.remote_dir,
                "--device", dev.name, "--links", dev.links, "--reserve", str(dev.reserve),
                "--max-file", str(dev.max_file),
                # Every device of a scenario is the user's own; a tamper writer is someone else.
                "--own-devices", ",".join(d.name for d in world.devices)]
        if dev.here:
            argv += ["--here", dev.here]
        if dev.settle_ms:
            argv += ["--settle-ms", str(dev.settle_ms)]
        subprocess.run(argv, env=self._env(world, dev), check=True, capture_output=True)

    def command(self, world, dev, confirm=False, env=None):
        argv = [self.bin, "sync", "--state", dev.state]
        if confirm:
            argv.append("--confirm-deletes")
        return argv, self._env(world, dev, env)

    def unpair(self, world, dev):
        subprocess.run([self.bin, "unpair", "--state", dev.state], env=self._env(world, dev),
                       check=True, capture_output=True)

    def _json(self, dev, name, default):
        try:
            with open(os.path.join(dev.state, name), encoding="utf-8") as f:
                return json.load(f)
        except (FileNotFoundError, json.JSONDecodeError):
            return default

    def problems(self, world, dev):
        return self._json(dev, "problems-harness.json", [])

    def remote_files(self, world):
        return Remote(world.remote_dir).snapshot()[1]

    def remote_blob(self, world, entry):
        return Remote(world.remote_dir).blob_bytes(entry.get("blob") or entry.get("hash") or "")

    def remote_blobs(self, world):
        return [data for _, data in Remote(world.remote_dir).all_blobs()]

    def last_report(self, world, dev):
        return self._json(dev, "report.json", {})

    def ops(self, world, dev):
        try:
            with open(os.path.join(dev.state, "ops.jsonl"), encoding="utf-8") as f:
                return [json.loads(line) for line in f if line.strip()]
        except FileNotFoundError:
            return []

    def trash_dirs(self, world, dev):
        return [os.path.join(dev.root, ".azlin", "sync", "trash")]

    def base_files(self, world, dev):
        # the base database (state-db) and its write-ahead log
        return [n for n in ("index.db", "index.db-wal") if os.path.exists(os.path.join(dev.state, n))]


def make(name):
    if name == "reference":
        return ReferenceClient()
    if name.startswith("mutant:"):
        return ReferenceClient(name.split(":", 1)[1])
    if name == "azcloud":
        return AzcloudClient()
    if name == "engine":
        return EngineV1Client()
    raise SystemExit(f"no adapter {name!r} (reference, mutant:<name>, azcloud, engine)")
