#!/usr/bin/env python3
"""A fake azctl for AzCtl's E2E (apps/azctl/e2e/azctl_gui_e2e.py): answers `azctl --json ...`
with the contract's documents from apps/azctl/fixtures/ (the same files AzCtl's unit tests read)
and appends every argument list it got, one JSON line each, to $AZCTL_FAKE_LOG.

    --json --env <env> <command...> [--dry-run | --yes] [flags]

- a read command answers its fixture (`status b1` the live one, `secrets list` an error document
  with exit 1, `net` a findings document with exit 1); a `logs` read after the first one (a
  refresh) also brings the newer event the follow fixture streams first (id 18), as the fleet
  logged on meanwhile;
- `logs --follow` prints the follow fixture's JSON lines, one every 0.2 s, then waits until it is
  killed (AzCtl's Stop);
- `speed` prints progress lines on stderr for $AZCTL_FAKE_SLOW seconds (default 30) before its
  document - the run AzCtl's Cancel kills;
- an action answers `<action>-plan.json` with `--dry-run`, `<action>-done.json` (or the plan
  turned into a done document) with `--yes`, and a `needs_confirmation` error document with
  neither: the E2E checks that `--yes` only ever follows the operator's Confirm;
- `reports add` and `authority add` (no confirmation) answer their done documents at once;
- `payments list --all` and `authority list --all` answer their lists with `all` set;
- $AZCTL_FAKE_FAIL=`<command>=<kind>` makes that command answer an error document of that kind.

No network, no real azctl, no secrets: it only reads the fixtures.
"""

import json
import os
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
FIXTURES = os.environ.get("AZCTL_FAKE_FIXTURES") or os.path.join(HERE, "..", "fixtures")

# The actions AzCtl drives: the command's words and the fixtures' stem.
ACTIONS = [
    # the longer prefix first: `secrets rotate node-admin` before `secrets rotate`
    (("secrets", "rotate", "node-admin"), "secrets-rotate-node-admin"),
    (("secrets", "anchor"), "secrets-anchor"),
    (("payments", "accept"), "payments-accept"),
    (("payments", "stop-mandate"), "payments-stop-mandate"),
    (("authority", "respond"), "authority-respond"),
    (("block", "order"), "block-order"),
    (("node", "provision"), "node-provision"),
    (("overflow", "up"), "overflow-up"),
    (("secrets", "rotate"), "secrets-rotate"),
    (("secrets", "issuer-keys"), "issuer-keys"),
    (("reports", "decide"), "reports-decide"),
    (("revoke",), "revoke"),
    (("link", "unblock"), "link-unblock"),
    (("rollout", "start"), "rollout-start"),
    (("rollout", "halt"), "rollout-halt"),
    (("rollout", "resume"), "rollout-resume"),
    (("rollback",), "rollback"),
    (("disk", "evacuate"), "disk-evacuate"),
    (("disk", "rebalance"), "disk-rebalance"),
    (("finance", "filed"), "finance-filed"),
    (("finance", "post"), "finance-post"),
]

# A read command's words (as many as given) and its fixture.
READS = [
    (("config", "show"), "config-show.json"),
    (("connections",), "connections.json"),
    (("capacity",), "capacity.json"),
    (("hetzner", "status"), "hetzner-status.json"),
    (("trace",), "trace.json"),
    (("disk", "status"), "disk-status.json"),
    (("disks",), "disks.json"),
    (("selftest",), "selftest.json"),
    (("secrets", "status"), "secrets-status.json"),
    (("secrets", "list"), "secrets-list-error.json"),
    (("reports", "show"), "reports-show.json"),
    (("incident", "list"), "incident-list.json"),
    (("incident", "drive"), "incident-drive.json"),
    (("link", "list"), "link-list.json"),
    (("payments", "show"), "payments-show.json"),
    (("authority", "show"), "authority-show.json"),
    (("rollout", "status"), "rollout-status.json"),
    (("dev", "status"), "dev-status.json"),
    (("finance", "summary"), "finance-summary.json"),
    (("finance", "deadlines"), "finance-deadlines.json"),
    (("finance", "ustva"), "finance-ustva.json"),
    (("finance", "oss"), "finance-oss.json"),
    (("finance", "datev"), "finance-datev.json"),
    (("finance", "evidence"), "finance-evidence.json"),
    (("finance", "journal"), "finance-journal.json"),
    (("finance", "costs"), "finance-costs.json"),
    (("finance", "project"), "finance-project.json"),
]


def log(argv):
    path = os.environ.get("AZCTL_FAKE_LOG")
    if path:
        with open(path, "a", encoding="utf-8") as f:
            f.write(json.dumps(argv) + "\n")


# The event a refresh of the logs brings: the follow fixture's first one, as `logs` reports it.
NEWER_EVENT = {"id": 18, "at": 1759900001, "node": "n1", "level": "info",
               "kind": "repair_finished", "message": "slot 1 complete (3 pieces)", "count": 1,
               "source": "events"}


def logs_reads():
    """How many `logs` reads (not `--follow`) the log holds, this one included."""
    path = os.environ.get("AZCTL_FAKE_LOG")
    if not path:
        return 1
    n = 0
    try:
        with open(path, encoding="utf-8") as f:
            for line in f:
                try:
                    argv = json.loads(line)
                except ValueError:
                    continue
                if "logs" in argv and "--follow" not in argv:
                    n += 1
    except OSError:
        return 1
    return n


def load(name):
    with open(os.path.join(FIXTURES, name), encoding="utf-8") as f:
        return json.load(f)


def emit(doc, code=0):
    sys.stdout.write(json.dumps(doc, separators=(",", ":")) + "\n")
    sys.stdout.flush()
    sys.exit(code)


def error(command, env, kind, message, code=1):
    emit({"contract": 1, "command": command, "env": env, "at": int(time.time()),
          "error": {"kind": kind, "message": message}}, code)


def progress(line):
    sys.stderr.write(line + "\n")
    sys.stderr.flush()


# The switches that never take a value.
BOOLEAN = {"--json", "--dry-run", "--yes", "--follow", "--nodes", "--no-ping", "--uplink-10g",
           "--raw", "--no-dns", "--no-wait", "--all", "--gag-order"}


def split(argv):
    """The environment, the command's words (its positionals) and its switches (`{switch:
    value}`, `True` for a flag). A switch takes the next argument as its value unless that is a
    switch too (`reports decide 1 x --block --dry-run`: `--block` is a flag there)."""
    env, words, flags = None, [], {}
    i = 0
    while i < len(argv):
        a = argv[i]
        if a.startswith("--"):
            if a not in BOOLEAN and i + 1 < len(argv) and not argv[i + 1].startswith("--"):
                flags[a] = argv[i + 1]
                i += 1
            else:
                flags[a] = True
        else:
            words.append(a)
        i += 1
    if isinstance(flags.get("--env"), str):
        env = flags.pop("--env")
    return env, words, flags


def follow(env):
    with open(os.path.join(FIXTURES, "logs-follow.jsonl"), encoding="utf-8") as f:
        lines = [l.strip() for l in f if l.strip()]
    for line in lines:
        doc = json.loads(line)
        doc["env"] = env
        sys.stdout.write(json.dumps(doc, separators=(",", ":")) + "\n")
        sys.stdout.flush()
        time.sleep(0.2)
    while True:  # until AzCtl's Stop kills it
        time.sleep(1)


def main(argv):
    log(argv)
    if "--json" not in argv:
        sys.stderr.write("fake azctl: only --json is faked\n")
        sys.exit(2)
    env, words, flags = split(argv)
    env = env or "dev"
    command = " ".join(words[:2])
    failing = os.environ.get("AZCTL_FAKE_FAIL", "")
    if "=" in failing:
        which, kind = failing.split("=", 1)
        if " ".join(words).startswith(which):
            error(which, env, kind, "the fake was told to fail %s with %s" % (which, kind))

    for prefix, stem in ACTIONS:
        if tuple(words[:len(prefix)]) == prefix:
            if "--dry-run" in flags:
                doc = load(stem + "-plan.json")
            elif "--yes" in flags:
                if stem in ("node-provision", "rollout-start"):
                    for step in ("node add", "rescue system", "the image", "waiting for /health"):
                        progress("%s: %s ..." % (stem, step))
                        time.sleep(0.3)
                try:
                    doc = load(stem + "-done.json")
                except OSError:
                    doc = load(stem + "-plan.json")
                    doc["dry_run"] = False
                    doc["done"] = True
                    doc["warnings"] = []
                    doc["result"] = {"ok": True}
            else:
                error(" ".join(prefix), env, "needs_confirmation",
                      "%s asks first: plan it with --dry-run, then run it with --yes"
                      % " ".join(prefix))
            doc["env"] = env
            emit(doc)

    if words[:1] == ["status"]:
        doc = load("status-b1.json" if len(words) > 1 else "status.json")
    elif words[:1] == ["logs"]:
        if "--follow" in flags:
            follow(env)
        doc = load("logs.json")
        if logs_reads() > 1:
            doc["events"].append(dict(NEWER_EVENT))
        if isinstance(flags.get("--node"), str):
            node = flags["--node"]
            doc["node"] = node
            doc["ring"] = {"node": node, "error": None,
                           "lines": ["2026-10-08T05:30:00Z INFO %s: serving" % node,
                                     "2026-10-08T05:30:01Z WARN %s: slow fsync 812 ms" % node]}
    elif words[:1] == ["reports"] and words[1:2] in ([], ["all"]):
        doc = load("reports.json")
        doc["all"] = words[1:2] == ["all"]
        if doc["all"]:
            doc["command"] = "reports all"
    elif words[:2] == ["reports", "add"]:
        doc = load("reports-add-done.json")
    elif words[:2] == ["authority", "add"]:
        doc = load("authority-add-done.json")
    elif words[:2] == ["payments", "list"]:
        doc = load("payments-list.json")
        doc["all"] = "--all" in flags
    elif words[:2] == ["authority", "list"]:
        doc = load("authority-list.json")
        doc["all"] = "--all" in flags
    elif words[:1] == ["net"]:
        doc = load("net.json")
        doc["env"] = env
        emit(doc, 1)  # a finding: n3 does not answer
    elif words[:1] == ["speed"]:
        slow = float(os.environ.get("AZCTL_FAKE_SLOW", "30"))
        end = time.time() + slow
        n = 0
        while time.time() < end:
            n += 1
            progress("speed: upload %d of 3 through b1 ..." % (n % 3 + 1))
            time.sleep(0.5)
        doc = load("speed.json")
    else:
        for prefix, name in READS:
            if tuple(words[:len(prefix)]) == prefix:
                doc = load(name)
                break
        else:
            error(command or None, env, "usage", "fake azctl: no fixture for %r" % (argv,), 2)
    if doc.get("error"):
        doc["env"] = env
        emit(doc, 1)
    doc["env"] = env
    emit(doc)


if __name__ == "__main__":
    main(sys.argv[1:])
