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
- `reports add` and `authority add` (no confirmation) answer their done documents at once, and
  so do `alerts test`, `alerts mute` and `alerts unmute` (none deletes anything);
- `payments list --all` and `authority list --all` answer their lists with `all` set;
- the Health page: `check` and `repair status` answer their fixtures; `repair now|pause|resume`,
  `scrub start` and `disk compact --abort` answer their done documents at once (none deletes
  anything, they only start or stop background work); `disk compact` without `--abort` is an
  action (plan, then confirm);
- the Finance page's books: `finance costs --model` answers the cost model's fixture, `finance
  jurisdictions --code CC` the one with a checklist (its code set); `--year` sets the year of the
  books' documents, and `--xml`, `--csv` and `--out` the paths the documents say they wrote;
  `finance yearend` is a read, and an action only with `--post`;
- the cluster-map editor's typed calls run here as their command lines: `map editor` answers the
  editor's view, `map edit <step as JSON>` the view after a rule change, `map preview` a preview
  that lowers protection (the word to type is the cluster's name), `map moves` the moves after
  an Apply, `map key status|init` the key's state; `map apply --yes` is the action's run;
- $AZCTL_FAKE_FAIL=`<command>=<kind>` makes that command answer an error document of that kind;
- the local environment (`dev ...`) keeps its state in the log: it runs ($AZCTL_FAKE_DEV=running,
  the default), is kept with nothing of it running (`down`, as after a restart of the computer:
  `dev status` says down, every dev read of the fleet is `unreachable` at the control database)
  or not there (`stopped`) until a `dev up` or a `dev down` (a wiping one only with
  `--yes`) changes it; `dev status --quick` answers running or stopped, a full `dev status`,
  `dev keys` and `dev logs` of a stopped one the `no_environment` error; `dev up` prints its
  progress on stderr for a second and a half; `dev keys` lists the fixture's test drive and every
  one `dev drive create` made (d_9c41, d_9c42, ...) and not deleted, their secrets masked unless
  `--show-secrets`; what the apps use follows `dev use-local --yes` / `dev use-default --yes`
  ($AZCTL_FAKE_APPS=local or production, the default, before either); `dev stack status`
  answers the stack's running or stopped status, `dev stack up` its progress and done document
  (it then runs), `dev stack down` and `dev stack wipe --yes` stop it, `dev stack restart`,
  `check` and `open-azdrive` their done documents while it runs; `dev rebalance` answers
  the moves' fixture (n1 rebalancing onto its new disk), `dev disk add` and `dev node add` their
  done documents after a few progress lines, and `dev disk evacuate` is an action (plan, then
  confirm).

$AZCTL_FAKE_FRESH=1 moves every time of a fixture (the keys in TIME_KEYS) so that the fixture's own "now" (its `at`)
is the real now: an alert is minutes old, not a year. The pictures of the website use it (site_pictures.py). Without
it the fake answers the fixtures as they are, which is what the E2E's own checks rely on.

No network, no real azctl, no secrets: it only reads the fixtures.
"""

import json
import os
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
FIXTURES = os.environ.get("AZCTL_FAKE_FIXTURES") or os.path.join(HERE, "..", "fixtures")

# The "now" of the fixtures: their `at` is 1759900000 (2025-10-08). With AZCTL_FAKE_FRESH the times are moved so
# that this moment is an hour ago.
FIXTURE_NOW = 1759900000
FRESH = bool(os.environ.get("AZCTL_FAKE_FRESH"))
# The keys that hold a time of the fixtures (epoch seconds): `at` and every `*_at`, and the few other names.
TIME_KEYS = {"at", "deadline", "until", "active_from", "not_before", "not_after", "as_of", "stale_since",
             "ban_until", "in_use_until", "period_until", "next_until", "old_generation_until", "bucket_ban_until",
             "lockdown_until", "valid_until", "oldest_at", "since"}


def is_time_key(key):
    return key in TIME_KEYS or (isinstance(key, str) and key.endswith("_at"))


def shift_times(doc, by):
    """`doc` with every time key's epoch value (between 2025 and 2027) moved by `by` seconds."""
    if isinstance(doc, dict):
        return {k: (v + by if is_time_key(k) and isinstance(v, int) and not isinstance(v, bool)
                    and 1_735_000_000 <= v <= 1_800_000_000 else shift_times(v, by))
                for k, v in doc.items()}
    if isinstance(doc, list):
        return [shift_times(v, by) for v in doc]
    return doc


def fresh_shift(own_now=FIXTURE_NOW):
    """How far a fixture moves: 0 unless AZCTL_FAKE_FRESH is set. `own_now` is the document's own "now"."""
    return int(time.time()) - 3600 - own_now if FRESH else 0


def own_now(doc):
    """The "now" of one document: its own `at`. The finance and price fixtures were made a year after the
    others, and a single shift would have put their dates in the future."""
    at = doc.get("at") if isinstance(doc, dict) else None
    if isinstance(at, int) and not isinstance(at, bool) and 1_735_000_000 <= at <= 1_800_000_000:
        return at
    return FIXTURE_NOW


# The actions AzCtl drives: the command's words and the fixtures' stem.
ACTIONS = [
    # the longer prefix first: `secrets rotate node-admin` before `secrets rotate`
    (("secrets", "rotate", "node-admin"), "secrets-rotate-node-admin"),
    (("secrets", "anchor"), "secrets-anchor"),
    (("drives", "ban"), "drives-ban"),
    (("drives", "unban"), "drives-unban"),
    (("drives", "delete-objects"), "drives-delete-objects"),
    (("payments", "cash", "activate"), "payments-cash-activate"),
    (("payments", "cash", "reject"), "payments-cash-reject"),
    (("payments", "accept"), "payments-accept"),
    (("payments", "stop-mandate"), "payments-stop-mandate"),
    (("authority", "respond"), "authority-respond"),
    (("block", "order"), "block-order"),
    (("node", "provision"), "node-provision"),
    (("overflow", "up"), "overflow-up"),
    (("secrets", "rotate"), "secrets-rotate"),
    (("secrets", "init"), "secrets-init"),
    (("image", "activate"), "image-activate"),
    (("image", "retire"), "image-retire"),
    (("image", "gc"), "image-gc"),
    (("secrets", "issuer-keys"), "secrets-issuer-keys"),
    (("reports", "decide"), "reports-decide"),
    (("revoke",), "revoke"),
    (("link", "unblock"), "link-unblock"),
    (("rollout", "start"), "rollout-start"),
    (("rollout", "halt"), "rollout-halt"),
    (("rollout", "resume"), "rollout-resume"),
    (("rollback",), "rollback"),
    (("disk", "evacuate"), "disk-evacuate"),
    (("disk", "rebalance"), "disk-rebalance"),
    (("dev", "drive", "delete"), "dev-drive-delete"),
    (("dev", "use-local"), "dev-use-local"),
    (("dev", "use-default"), "dev-use-default"),
    (("prices", "draft", "seed"), "prices-draft-seed"),
    (("prices", "draft", "compute"), "prices-draft-compute"),
    (("prices", "competitors", "apply"), "prices-competitors-apply"),
    (("prices", "competitors", "seed"), "prices-competitors-apply"),
    (("prices", "apply"), "prices-apply"),
    (("prices", "schedule"), "prices-schedule"),
    (("finance", "filed"), "finance-filed"),
    (("finance", "post"), "finance-post"),
    # only with --post (main skips it otherwise): a read without
    (("finance", "yearend"), "finance-yearend"),
    (("dns", "failover", "enable"), "dns-failover-enable"),
    (("dns", "failover", "disable"), "dns-failover-disable"),
    (("cert", "schedule"), "cert-schedule"),
    (("dns", "forget"), "dns-forget"),
    (("vswitch", "set"), "vswitch-set"),
    # the cluster map (Servers & disks)
    (("server", "add"), "server-add"),
    (("server", "drain"), "server-drain"),
    (("server", "remove"), "server-remove"),
    (("disk", "replace"), "disk-replace"),
    (("map", "apply"), "map-apply"),
    # the disks' life: a burn-in runs only with the disk's serial (or tag) typed
    (("disk", "burnin"), "disk-burnin"),
    (("disk", "burnin-abort"), "disk-burnin-abort"),
    # the Health page's compaction (`--abort` answers at once, below)
    (("disk", "compact"), "disk-compact"),
]

# A read command's words (as many as given) and its fixture.
READS = [
    (("config", "show"), "config-show.json"),
    (("connections",), "connections.json"),
    (("capacity",), "capacity.json"),
    (("providers", "status"), "providers-status.json"),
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
    (("payments", "cash", "show"), "payments-cash-show.json"),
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
    (("finance", "assets"), "finance-assets.json"),
    (("finance", "ledger"), "finance-ledger.json"),
    (("finance", "yearend"), "finance-yearend.json"),
    (("finance", "annual"), "finance-annual.json"),
    (("finance", "export"), "finance-export.json"),
    (("finance", "ebilanz"), "finance-ebilanz.json"),
    (("finance", "deposit"), "finance-deposit.json"),
    (("finance", "zm"), "finance-zm.json"),
    (("finance", "jurisdictions"), "finance-jurisdictions.json"),
    # the coverage views (iso/docs/REVIEW-AZCTL-2026-10.md "Coverage")
    (("audit",), "audit.json"),
    (("drives", "bans"), "drives-bans.json"),
    (("payments", "cash", "list"), "payments-cash-list.json"),
    (("voucher", "list"), "voucher-list.json"),
    (("cert", "status"), "cert-status.json"),
    (("dns", "failover", "status"), "dns-failover-status.json"),
    (("node-config",), "node-config.json"),
    (("bucket", "list"), "bucket-list.json"),
    (("block", "placement"), "block-placement.json"),
    # the network operations: the DNS API check, the firewalls, the vSwitch, the stale names
    (("dns", "check"), "dns-check.json"),
    (("firewall", "status"), "firewall-status.json"),
    (("vswitch", "status"), "vswitch-status.json"),
    (("dns", "stale"), "dns-stale.json"),
    # release images: the lists, and the steps that run without a confirm
    (("image", "list"), "image-list.json"),
    (("image", "verify"), "image-verify-done.json"),
    (("image", "sign"), "image-sign-done.json"),
    (("image", "upload"), "image-upload-done.json"),
    (("image", "import-ci"), "image-import-ci-done.json"),
    (("image", "reproduce"), "image-reproduce-done.json"),
    (("profile", "list"), "profile-list.json"),
    (("release", "key"), "release-key-status.json"),
    (("approvers", "list"), "approvers-list.json"),
    # where data lies
    (("locate", "object"), "locate-object.json"),
    (("locate", "chunk"), "locate-chunk.json"),
    (("locate", "disk"), "locate-disk.json"),
    (("config", "set"), "config-set-done.json"),
    (("providers", "set"), "providers-set-done.json"),
    # the watcher's alerts
    (("alerts", "silence", "list"), "alerts-silence-list.json"),
    (("alerts", "silence", "expire"), "alerts-silence-expire-done.json"),
    (("alerts", "list"), "alerts-list.json"),
    # the price ladders
    (("prices", "show"), "prices-show.json"),
    (("prices", "compute"), "prices-compute.json"),
    (("prices", "plan"), "prices-plan.json"),
    # the cluster-map editor (Servers & disks / Map): its view, a step's answer (the view after
    # it), the preview, the moves after an Apply, the map key
    (("map", "editor"), "map-editor.json"),
    (("map", "edit"), "map-editor-edited.json"),
    (("map", "preview"), "map-preview.json"),
    (("map", "moves"), "map-moves.json"),
    (("map", "key"), "map-key.json"),
    # the cluster map (Servers & disks); `server status` waits for the report first (below)
    (("map", "show"), "map-show.json"),
    (("map", "plan"), "map-plan.json"),
    (("map", "progress"), "map-progress.json"),
    (("disk", "life"), "disk-life.json"),
    # the Health page
    (("check",), "check.json"),
    (("repair", "status"), "repair-status.json"),
    (("build", "check-inputs"), "build-check-inputs.json"),
    # the Setup page's typed calls (AzCtl answers them in-process; the fake prints their
    # documents): a dev environment nothing is set up in yet
    (("setup", "status"), "setup-status.json"),
    (("setup", "encryption"), "setup-encryption.json"),
    (("setup", "release-keys"), "setup-release-keys.json"),
    (("setup", "approvers"), "setup-approvers.json"),
    (("setup", "profiles"), "setup-profiles.json"),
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
                # by the command's words: every call carries `--env dev` on dev, and `dev logs`
                # (the Local environment page) is no read of the Logs page
                _, words, flags = split(argv)
                if words[:1] == ["logs"] and "--follow" not in flags:
                    n += 1
    except OSError:
        return 1
    return n


def load(name):
    with open(os.path.join(FIXTURES, name), encoding="utf-8") as f:
        doc = json.load(f)
    return shift_times(doc, fresh_shift(own_now(doc))) if FRESH else doc


def emit(doc, code=0):
    sys.stdout.write(json.dumps(doc, separators=(",", ":")) + "\n")
    sys.stdout.flush()
    sys.exit(code)


def error(command, env, kind, message, code=1, **named):
    """An error document; `named`: who did not answer and where (`peer`, `address`)."""
    emit({"contract": 1, "command": command, "env": env, "at": int(time.time()),
          "error": dict({"kind": kind, "message": message}, **named)}, code)


def progress(line):
    sys.stderr.write(line + "\n")
    sys.stderr.flush()


# The switches that never take a value.
BOOLEAN = {"--json", "--dry-run", "--yes", "--follow", "--nodes", "--no-ping", "--uplink-10g",
           "--raw", "--no-dns", "--no-wait", "--all", "--gag-order", "--quick", "--show-secrets",
           "--wipe", "--processes", "--vms", "--accept-short", "--abort", "--deep", "--model",
           "--post", "--corrected", "--fx-ecb", "--test"}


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


# ---- the local environment ----------------------------------------------------------------------

MASK = "********"


def server_waiting():
    """A server registered by `server add --yes` answers `server status` as waiting once, then
    with its report (the node booted and reported meanwhile)."""
    added_at = None
    statuses = 0
    for i, argv in enumerate(calls_logged()):
        _, words, flags = split(argv)
        if words[:2] == ["server", "add"] and "--yes" in flags:
            added_at = i
            statuses = 0
        elif words[:2] == ["server", "status"] and added_at is not None:
            statuses += 1
    return added_at is not None and statuses <= 1


def dev_calls():
    """The `dev ...` calls the log holds, oldest first: (words, flags)."""
    out = []
    for argv in calls_logged():
        _, words, flags = split(argv)
        if words[:1] == ["dev"]:
            out.append((words, flags))
    return out


def calls_logged():
    path = os.environ.get("AZCTL_FAKE_LOG")
    if not path:
        return []
    try:
        with open(path, encoding="utf-8") as f:
            return [json.loads(l) for l in f if l.strip()]
    except (OSError, ValueError):
        return []


def dev_state():
    """The local environment: `running`, `down` (kept, nothing of it runs, as after a restart of
    the computer) or `stopped`: AZCTL_FAKE_DEV, then every start and stop since."""
    state = os.environ.get("AZCTL_FAKE_DEV", "running")
    state = state if state in ("stopped", "down") else "running"
    for words, flags in dev_calls():
        if "--dry-run" in flags:
            continue
        if words[:2] == ["dev", "up"] or words[:3] == ["dev", "stack", "up"]:
            state = "running"
        elif words[:2] == ["dev", "down"] and ("--wipe" not in flags or "--yes" in flags):
            state = "stopped"
        elif words[:3] == ["dev", "stack", "down"] or (
                words[:3] == ["dev", "stack", "wipe"] and "--yes" in flags):
            state = "stopped"
    return state


def dev_running():
    """Whether the local environment runs."""
    return dev_state() == "running"


def down_status():
    """`dev status` of a kept environment none of whose processes runs."""
    doc = load("dev-status-quick.json")
    doc["state"] = "down"
    doc["nodes_up"] = 0
    for n in doc["nodes"]:
        n["alive"], n["pid"] = False, None
    for x in doc["services"]:
        x["alive"], x["pid"] = False, None
    return doc


def apps_local():
    """Whether the apps on this computer use the local environment."""
    local = os.environ.get("AZCTL_FAKE_APPS", "production") == "local"
    for words, flags in dev_calls():
        if "--yes" not in flags:
            continue
        if words[:2] == ["dev", "use-local"]:
            local = True
        elif words[:2] == ["dev", "use-default"]:
            local = False
    return local


def apps_config():
    local = apps_local()
    return {"path": "/Users/me/.azlin/config.json", "exists": True,
            "profile": "local" if local else "production",
            "token": "http://127.0.0.1:8081" if local else "https://token.azlin.io",
            "uses_local": local,
            "names_local": local,
            "backup": "/Users/me/.azlin/config.json.before-local" if local else None,
            "problem": None}


def created_drives(show):
    """The test drives `dev drive create` made and `dev drive delete --yes` did not delete."""
    made, deleted, n = [], set(), 0
    for words, flags in dev_calls():
        if words[:3] == ["dev", "drive", "create"] and "--dry-run" not in flags:
            n += 1
            d = dict(load("dev-drive-create-done.json")["result"]["drive"])
            d["id"] = "d_9c%02d" % (40 + n)
            d["bucket"] = "d-9c%02d" % (40 + n)
            if isinstance(flags.get("--name"), str):
                d["name"] = flags["--name"]
            if show:
                d["secret_access_key"] = "s3secret-" + d["id"]
                d["drive_token"] = "dt-" + d["id"]
            made.append(d)
        elif words[:3] == ["dev", "drive", "delete"] and "--yes" in flags and len(words) > 3:
            deleted.add(words[3])
    return [d for d in made if d["id"] not in deleted], deleted


def dev(env, words, flags):
    """A `dev ...` command's document and exit code."""
    what = words[1] if len(words) > 1 else ""
    if what == "status":
        if dev_state() == "down":
            doc = down_status()
            doc["apps_config"] = apps_config()
            return doc, 0
        if "--quick" in flags:
            doc = load("dev-status-quick.json" if dev_running() else "dev-status-stopped.json")
            doc["apps_config"] = apps_config()
            return doc, 0
        if not dev_running():
            error("dev status", env, "no_environment",
                  "no running dev environment: run `azctl dev up` first")
        return load("dev-status.json"), 0
    if what in ("keys", "logs") and not dev_running():
        error("dev " + what, env, "no_environment",
              "no running dev environment: run `azctl dev up` first")
    if what == "keys":
        show = "--show-secrets" in flags
        doc = load("dev-keys-shown.json" if show else "dev-keys.json")
        made, deleted = created_drives(show)
        doc["drives"] = [d for d in doc["drives"] if d["id"] not in deleted] + made
        doc["apps_config"] = apps_config()
        return doc, 0
    if what == "logs":
        return load("dev-logs.json"), 0
    if what == "up":
        if "--dry-run" in flags:
            doc = load("dev-up-done.json")
            doc.update({"dry_run": True, "done": False, "result": None})
            return doc, 0
        for step in ("sqld: starting on 127.0.0.1:8080", "schema: 64 statements applied",
                     "n1: starting", "n2: starting", "n3: starting", "nodes: 3 started",
                     "load balancer: starting on 127.0.0.1:9000",
                     "token server: starting on http://127.0.0.1:8081",
                     "n1: healthy (s3 :9001, admin :9101)"):
            progress(step)
            time.sleep(0.2)
        return load("dev-up-done.json"), 0
    if what == "down":
        if "--wipe" in flags:
            if "--dry-run" in flags:
                return load("dev-down-wipe-plan.json"), 0
            if "--yes" not in flags:
                error("dev down", env, "needs_confirmation",
                      "stop the local environment and delete its state? (plan it with "
                      "--dry-run, then run it with --yes)")
            for name in ("n1", "n2", "n3", "lb", "token", "sqld"):
                progress("%s: stopping" % name)
                time.sleep(0.1)
            return load("dev-down-wipe-done.json"), 0
        for name in ("n1", "n2", "n3", "lb", "token", "sqld"):
            progress("%s: stopping" % name)
            time.sleep(0.1)
        return load("dev-down-done.json"), 0
    if words[:3] == ["dev", "drive", "create"]:
        doc = load("dev-drive-create-done.json")
        made, _ = created_drives("--show-secrets" in flags)
        if made:
            doc["result"]["drive"] = made[-1]
        return doc, 0
    if what == "open-azdrive":
        return load("dev-open-azdrive-done.json"), 0
    if what == "rebalance":
        if not dev_running():
            error("dev rebalance", env, "no_environment",
                  "no running dev environment: run `azctl dev up` first")
        return load("dev-rebalance.json"), 0
    if words[:3] == ["dev", "disk", "add"]:
        node = flags.get("--node") if isinstance(flags.get("--node"), str) else "n1"
        for step in ("%s: the directory disk azlin-data2" % node, "%s: azlin-data2 picked up" % node,
                     "%s: rebalancing over its disks" % node):
            progress(step)
            time.sleep(0.2)
        doc = load("dev-disk-add-done.json")
        doc["result"]["node"] = node
        return doc, 0
    if words[:3] == ["dev", "node", "add"]:
        progress("server-dev1-2: started, 12 disks burned in")
        return load("dev-node-add-done.json"), 0
    if what == "stack":
        return stack(env, words, flags)
    if words[:3] == ["dev", "disk", "evacuate"]:
        if "--dry-run" in flags:
            return load("dev-disk-evacuate-plan.json"), 0
        if "--yes" not in flags:
            error("dev disk evacuate", env, "needs_confirmation",
                  "dev disk evacuate asks first: plan it with --dry-run, then run it with --yes")
        return load("dev-disk-evacuate-done.json"), 0
    return None, 0


def stack(env, words, flags):
    """A `dev stack ...` command's document and exit code: the whole local stack."""
    sub = words[2] if len(words) > 2 else ""
    if sub == "status":
        return load("dev-stack-status.json" if dev_running() else "dev-stack-status-stopped.json"), 0
    if sub == "up":
        if "--dry-run" in flags:
            doc = load("dev-stack-up-done.json")
            doc.update({"dry_run": True, "done": False, "result": None})
            return doc, 0
        for step in ("the local stack: the control plane's database, the storage servers, the token server",
                     "step 1 of 5: the stack's keys", "step 2 of 5: the storage and its services",
                     "step 3 of 5: the apps' database", "step 4 of 5: the Workers (watcher)",
                     "step 5 of 5: the operator's first steps"):
            progress(step)
            time.sleep(0.2)
        return load("dev-stack-up-done.json"), 0
    if sub in ("down", "wipe"):
        if sub == "wipe" and "--yes" not in flags:
            error("dev stack wipe", env, "needs_confirmation",
                  "dev stack wipe deletes the stack's state: run it with --yes")
        return load("dev-down-wipe-done.json" if sub == "wipe" else "dev-down-done.json"), 0
    if not dev_running():
        error("dev stack " + sub, env, "no_environment", "the local stack does not run: start it first")
    if sub == "restart":
        return load("dev-stack-restart-done.json"), 0
    if sub == "check":
        return load("dev-stack-check-done.json"), 0
    if sub == "open-azdrive":
        return load("dev-open-azdrive-done.json"), 0
    return None, 0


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

    # a kept local environment that does not run: its control database does not answer
    if env == "dev" and words[:1] != ["dev"] and dev_state() == "down":
        error(" ".join(words[:2]), env, "unreachable",
              "transport: error sending request for url (http://127.0.0.1:8080/v2/pipeline)",
              peer="control_db", address="127.0.0.1:8080")

    if words[:1] == ["dev"] and not (words[1:2] == ["drive"] and words[2:3] == ["delete"]) \
            and words[1:2] not in (["use-local"], ["use-default"]):
        doc, code = dev(env, words, flags)
        if doc is not None:
            doc["env"] = env
            emit(doc, code)

    # the Health page's triggers start or stop background work only: no confirmation
    if words[:2] == ["disk", "compact"] and "--abort" in flags:
        doc = load("disk-compact-abort-done.json")
        doc["env"] = env
        emit(doc)
    if words[:2] in (["repair", "now"], ["repair", "pause"], ["repair", "resume"],
                     ["scrub", "start"]):
        doc = load("%s-%s-done.json" % (words[0], words[1]))
        doc["env"] = env
        emit(doc)

    for prefix, stem in ACTIONS:
        if stem == "finance-yearend" and "--post" not in flags:
            continue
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
            if stem == "disk-burnin" and "--yes" in flags:
                typed = flags.get("--confirm")
                d = doc["details"]
                if typed not in (d["serial"], d["tag"]):
                    error("disk burnin", env, "refused",
                          "%r is not the serial %s: nothing was started" % (typed, d["serial"]))
            doc["env"] = env
            emit(doc)

    # the Go-live screens' reads under Setup (typed calls in AzCtl): an envelope with nothing
    # found, so the screens show their empty state rather than a usage error
    if words[:1] == ["golive"] and "--yes" not in flags:
        emit({"contract": 1, "command": " ".join(words[:2]), "env": env, "at": 1759900000})

    if words[:1] == ["status"]:
        doc = load("status-b1.json" if len(words) > 1 else "status.json")
    elif words[:1] == ["logs"]:
        if "--follow" in flags:
            follow(env)
        doc = load("logs.json")
        if logs_reads() > 1:
            doc["events"].append(shift_times(dict(NEWER_EVENT), fresh_shift()) if FRESH else dict(NEWER_EVENT))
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
    elif words[:2] in (["alerts", "test"], ["alerts", "mute"], ["alerts", "unmute"]):
        doc = load("alerts-%s-done.json" % words[1])
    elif words[:2] == ["server", "status"]:
        doc = load("server-status-waiting.json" if server_waiting() else "server-status.json")
    elif words[:2] == ["server", "confirm"]:
        # it only edits the map draft (`map apply` publishes): no confirmation
        doc = load("server-confirm.json")
    elif words[:1] == ["map"] and words[1:2] == ["plan"]:
        doc = load("map-plan.json")
        doc["env"] = env
        emit(doc, 1)  # a finding: disk 23 has no burn-in record yet
    elif words[:2] == ["payments", "list"]:
        doc = load("payments-list.json")
        doc["all"] = "--all" in flags
    elif words[:2] == ["authority", "list"]:
        doc = load("authority-list.json")
        doc["all"] = "--all" in flags
    elif words[:2] == ["node", "logs"]:
        # RINIT17's `node logs <node> [--boot]`: the lines, or the boots
        doc = load("node-logs-boot.json" if "--boot" in flags else "node-logs.json")
        if len(words) > 2:
            doc["node"] = words[2]
    elif words[:1] == ["net"]:
        doc = load("net.json")
        doc["env"] = env
        emit(doc, 1)  # a finding: n3 does not answer
    elif words[:2] == ["finance", "costs"] and "--model" in flags:
        doc = load("finance-costs-model.json")
    elif words[:2] == ["finance", "jurisdictions"] and isinstance(flags.get("--code"), str):
        doc = load("finance-jurisdictions-code.json")
        doc["code"] = flags["--code"].upper()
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
    if words[:1] == ["finance"]:
        books(doc, words, flags)
    doc["env"] = env
    emit(doc)


def books(doc, words, flags):
    """A finance document as azctl would answer these flags: the year asked for, and the paths
    it wrote to."""
    year = flags.get("--year")
    if isinstance(year, str) and year.isdigit() and "year" in doc:
        doc["year"] = int(year)
    if isinstance(flags.get("--xml"), str) and "xml_path" in doc:
        doc["xml_path"] = flags["--xml"]
    if isinstance(flags.get("--csv"), str) and "csv_path" in doc:
        doc["csv_path"] = flags["--csv"]
    out = flags.get("--out")
    if isinstance(out, str) and doc.get("files"):
        if words[1:2] == ["export"]:
            for f in doc["files"]:
                f["path"] = os.path.join(out, f["name"])
        else:
            doc["files"][0]["path"] = out


if __name__ == "__main__":
    main(sys.argv[1:])
