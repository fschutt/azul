"""Scenario files: one TOML file per scenario under scenarios/, checked before anything runs, so
a typo fails the load instead of passing a check that never ran."""

import os
import tomllib

from .refsync import MUTANTS

CLASSES = ("merge", "delete", "portability", "security", "resilience", "server")
MODES = ("host", "vm", "dc")
STATUSES = ("runnable", "pending")
PLATFORMS = ("macos", "linux", "windows")
CAPS = ("tamper", "faults", "pause", "crash", "clock", "links-policy", "reserve", "stack")
STEPS = {
    "write", "overwrite_in_place", "append", "mkdir", "rm", "rmtree", "rename", "symlink",
    "hardlink", "mkfifo", "mksock", "mknod", "chmod", "chflags", "xattr", "utime", "sparse",
    "many", "office_save", "editor_save", "sync", "sync_bg", "cont", "wait", "kill",
    "kill_loop", "clock", "fault", "tamper", "detach", "attach", "mount_inside",
    "unmount_inside", "bind_inside", "racer", "racer_stop", "sleep", "unpair", "pair",
    "wipe_state", "corrupt_state", "replace_root", "remove_root", "repeat", "run",
    "alias_file", "check", "grow", "wait_growers", "soak", "move_root",
}
CHECKS = {
    "file", "link", "outside_untouched", "remote_never_has", "remote_file", "remote_consistent",
    "problem", "conflict_copies", "kept_live", "kept", "trash_has", "trash_empty",
    "no_temp_files", "quarantined", "converged", "max_ops", "retry_after_respected", "files_count",
    "remote_count", "run_ok", "free_at_least", "last_pass_quiet", "kept_soak", "state_private",
    "mtime", "remote_puts",
}
REQUIRED = ("id", "class", "title", "rules", "platforms", "mode", "status")


class ScenarioError(Exception):
    pass


class Scenario:
    def __init__(self, path, doc):
        self.path = path
        self.doc = doc
        for k in REQUIRED:
            if k not in doc:
                raise ScenarioError(f"{path}: no {k}")
        self.id = doc["id"]
        self.cls = doc["class"]
        self.title = doc["title"]
        self.rules = list(doc["rules"])
        # Catalogue ids of the competitors' reported bugs this scenario stands for.
        self.sources = list(doc.get("sources", []))
        self.platforms = list(doc["platforms"])
        self.mode = doc["mode"]
        self.status = doc["status"]
        self.pending = doc.get("pending", "")
        self.needs = list(doc.get("needs", []))
        self.catches = list(doc.get("catches", []))
        self.adapters = list(doc.get("adapters", ["reference", "azcloud", "engine"]))
        self.slow = bool(doc.get("slow", False))
        self.devices = list(doc.get("devices", [{"name": "a"}]))
        self.steps = list(doc.get("steps", []))
        self.expect = list(doc.get("expect", []))
        self.linux_round = doc.get("linux_round", "")
        self.validate()

    def validate(self):
        p = self.path
        if os.path.basename(p) != f"{self.id}.toml":
            raise ScenarioError(f"{p}: the file must be named after its id")
        if self.cls not in CLASSES:
            raise ScenarioError(f"{p}: class {self.cls!r} is none of {CLASSES}")
        if self.mode not in MODES:
            raise ScenarioError(f"{p}: mode {self.mode!r}")
        if self.status not in STATUSES:
            raise ScenarioError(f"{p}: status {self.status!r}")
        if self.status == "pending" and not self.pending:
            raise ScenarioError(f"{p}: a pending scenario says why (pending = ...)")
        if "refs" in self.doc:
            raise ScenarioError(f"{p}: the catalogue ids go into sources = [...]")
        if self.mode != "host" and not self.linux_round:
            raise ScenarioError(f"{p}: a {self.mode} scenario names its exact command (linux_round = ...)")
        if not self.rules:
            raise ScenarioError(f"{p}: it names the rules it proves")
        for x in self.platforms:
            if x not in PLATFORMS:
                raise ScenarioError(f"{p}: platform {x!r}")
        for x in self.needs:
            if x not in CAPS:
                raise ScenarioError(f"{p}: capability {x!r} is none of {CAPS}")
        for combo in self.catches:
            for m in combo.split("+"):
                if m not in MUTANTS:
                    raise ScenarioError(f"{p}: mutant {m!r} does not exist")
        names = set()
        for d in self.devices:
            if "name" not in d:
                raise ScenarioError(f"{p}: a device without a name")
            names.add(d["name"])
        self._check_steps(self.steps, names)
        for c in self.expect:
            if c.get("check") not in CHECKS:
                raise ScenarioError(f"{p}: check {c.get('check')!r} is unknown")
            if "device" in c and c["device"] not in names:
                raise ScenarioError(f"{p}: check on unknown device {c['device']!r}")
        if self.status == "runnable" and self.mode == "host" and not self.expect:
            raise ScenarioError(f"{p}: a runnable scenario checks something")

    def _check_steps(self, steps, names):
        for s in steps:
            if s.get("do") not in STEPS:
                raise ScenarioError(f"{self.path}: step {s.get('do')!r} is unknown")
            if "device" in s and s["device"] not in names:
                raise ScenarioError(f"{self.path}: step on unknown device {s['device']!r}")
            if s["do"] == "repeat":
                self._check_steps(s.get("steps", []), names)
            if s["do"] == "check" and s.get("check") not in CHECKS:
                raise ScenarioError(f"{self.path}: inline check {s.get('check')!r} is unknown")


def load_all(folder):
    out = []
    ids = set()
    for name in sorted(os.listdir(folder)):
        if not name.endswith(".toml"):
            continue
        path = os.path.join(folder, name)
        with open(path, "rb") as f:
            try:
                doc = tomllib.load(f)
            except tomllib.TOMLDecodeError as e:
                raise ScenarioError(f"{path}: {e}") from e
        sc = Scenario(path, doc)
        if sc.id in ids:
            raise ScenarioError(f"{path}: id {sc.id} twice")
        ids.add(sc.id)
        out.append(sc)
    return out
