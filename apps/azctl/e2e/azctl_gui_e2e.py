#!/usr/bin/env python3
"""AzCtl end to end, headless, over azul's debug server.

DEFAULT (anywhere, no infrastructure): AzCtl drives the FAKE azctl next to this script
(fake_azctl.py: the contract's documents from apps/azctl/fixtures/, every argument list it got
in a log), and the script checks that

    1. the window comes up with the fake as its azctl and azctl's default environment (dev);
    2. every page renders its documents (Overview with a block's live figures, Connections,
       Capacity & orders with Hetzner's servers, Logs, Disks, Network, Self-test, Keys & secrets,
       Customers - a report read -, Releases, Finance - the returns, `finance filed oss` after
       Confirm, the projection -, Settings), and Refresh fetches again; the Logs
       table sorts by a header click (Kind, Z to A), and a refresh that brings a new event shows
       it in its place in that order;
    3. an error document renders with its hint (`secrets list`: not_configured);
    4. a paid action (`block order` from the capacity suggestion) shows its plan - azul's
       MessageBox numbering the plan's steps, Confirm in the danger face - and Cancel runs
       nothing: the fake saw `--dry-run` and no `--yes`; Confirm runs it with `--yes`;
    5. `secrets rotate token-master` and `reports decide 1 ... --block` run only after Confirm;
       `node provision` is planned and Escape declines it; n1's admin token rotation (Keys) and
       `payments accept 7` (Customers, Payments) run after Confirm; `authority respond 1` is
       planned and Cancel runs nothing; `authority add` (no confirm) runs at once;
    6. a long command (`speed`) shows its progress and Cancel kills it; `logs --follow` streams
       its lines (each new event in its place in the Logs table's order) and Stop ends it;
    7. a screenshot after each step, the dark mode at the end.

--real: no fake. AzCtl drives the real azctl (--azctl, else AZCTL_BIN, else the repository's
iso/target/{release,debug}/azctl) against the LOCAL dev environment - refused unless
`azctl --json --env dev dev status` answers (start it with `azctl dev up --processes`); the read
pages must load without an error document (but `secrets list`, which has no repo in dev) - the
Customers page's Payments and Authority requests tabs included -, and the self-test, a small speed
test and the network check run. It never confirms a plan (the token master's and n1's admin
token's rotations are planned and declined).

AzCtl must be built in the azul-apps checkout (the workspace finds azul at ../azul):

    cd azul-apps && AZ_LINK_PATH=<azul>/target/azul-lib cargo build --release -p AzCtl
    python3 apps/azctl/e2e/azctl_gui_e2e.py [--bin target/release/AzCtl] [--debug-port 8805]
        [--timeout 240] [--out <dir>] [--keep] [--real [--azctl <path>]]

It imports azul's public E2E helper (scripts/azlin_e2e.py) from the azul checkout: $AZUL_DIR,
else the azul folder next to this repository. The shared Azlin config is a temporary file
(AZLIN_CONFIG), never the user's ~/.azlin/config.json.
"""

import json
import os
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
APP_DIR = os.path.dirname(HERE)
REPO = os.path.dirname(os.path.dirname(APP_DIR))
FAKE = os.path.join(HERE, "fake_azctl.py")
TAG = "azctl"
P = "#__azctl_"

# Never the user's shared config: one of the run's own, before the helper is imported.
if not os.environ.get("AZLIN_CONFIG"):
    os.environ["AZLIN_CONFIG"] = os.path.join(
        tempfile.mkdtemp(prefix="azctl-e2e-config-"), "config.json")


def azul_scripts():
    root = os.environ.get("AZUL_DIR") or os.path.join(os.path.dirname(REPO), "azul")
    scripts = os.path.join(root, "scripts")
    if not os.path.isfile(os.path.join(scripts, "azlin_e2e.py")):
        sys.exit("azctl_gui_e2e: no scripts/azlin_e2e.py under %s - set AZUL_DIR to the azul "
                 "checkout" % root)
    return scripts


sys.path.insert(0, azul_scripts())
import azlin_e2e as e2e  # noqa: E402
from azlin_e2e import Failure  # noqa: E402


def take_own_switches(argv):
    """`--real` and `--azctl <path>` are this script's; the rest is the helper's."""
    real, azctl, rest = False, None, []
    i = 0
    while i < len(argv):
        a = argv[i]
        if a == "--real":
            real = True
        elif a == "--azctl" and i + 1 < len(argv):
            azctl = argv[i + 1]
            i += 1
        elif a.startswith("--azctl="):
            azctl = a.split("=", 1)[1]
        else:
            rest.append(a)
        i += 1
    return real, azctl, rest


REAL, AZCTL_FLAG, REST = take_own_switches(sys.argv[1:])


def find_app(explicit):
    """AzCtl: --bin, else AZCTL_GUI_BIN, else this repository's target/{release,debug}/AzCtl."""
    candidates = [explicit, os.environ.get("AZCTL_GUI_BIN")]
    candidates += [os.path.join(REPO, "target", sub, "AzCtl") for sub in ("release", "debug")]
    for c in candidates:
        if c and os.path.isfile(c) and os.access(c, os.X_OK):
            return c
    raise Failure("no AzCtl binary; build it (cargo build --release -p AzCtl) or pass --bin "
                  "(tried %s)" % [c for c in candidates if c])


def find_real_azctl():
    candidates = [AZCTL_FLAG, os.environ.get("AZCTL_BIN")]
    candidates += [os.path.join(REPO, "iso", "target", sub, "azctl") for sub in ("release", "debug")]
    for c in candidates:
        if c and os.path.isfile(c) and os.access(c, os.X_OK):
            return c
    raise Failure("no azctl binary for --real (tried %s)" % [c for c in candidates if c])


def calls(log_path):
    """The argument lists the fake got, oldest first."""
    try:
        with open(log_path, encoding="utf-8") as f:
            return [json.loads(l) for l in f if l.strip()]
    except OSError:
        return []


def words_of(argv):
    """A call's command words and switches, without the global ones."""
    return [a for a in argv if a not in ("--json",)]


def called(log_path, *needles):
    """The calls holding every needle (an argument, in order of appearance not required)."""
    return [c for c in calls(log_path) if all(n in c for n in needles)]


def page(app, name, *markers):
    """Clicks page `name` in the sidebar and waits until its markers (`LOADED <slot>`,
    `FINDINGS <slot>`, `ERROR <kind>`) were printed (a page shown again within half a minute
    keeps its documents and fetches nothing new)."""
    shown = len(app.printed("AZCTL_PAGE", re_escape(name)))
    app.click(selector=P + "nav-" + name)
    app.until("AZCTL_PAGE %s" % name,
              lambda: len(app.printed("AZCTL_PAGE", re_escape(name))) > shown)
    for m in markers:
        app.until("%s on %s" % (m, name), lambda m=m: count(app, m, name) > 0)
    app.frame(2)


def re_escape(text):
    import re
    return re.escape(text)


def replace_text(app, stem, text):
    """Replaces a field's text: a click into it, Mod+A, Backspace, then the text."""
    app.click(selector=P + stem)
    app.key("a", primary=True)
    app.key("backspace")
    if text:
        app.must("text_input", text=text)
        app.frame(2)


def count(app, marker, page_name):
    """How many `AZCTL_<KIND> <page> <what>` lines were printed (`marker`: `LOADED status`)."""
    kind, what = marker.split(" ", 1)
    return len(app.printed("AZCTL_" + kind, r"%s %s" % (page_name, what)))


def must_show(app, *texts):
    for t in texts:
        if not app.until('the text "%s"' % t, lambda t=t: app.shows(t)):
            raise Failure("the window does not show %r" % t)


def plan_window(app, action):
    app.until("the plan of %s" % action, lambda: app.last("AZCTL_PLAN") == action)
    return app.until("the confirm's window", app.popup)


def next_plan_window(app, action, click):
    """Clicks (`click()`), then waits for a NEW plan of `action` - one that was planned before
    (the same label) does not count - and returns the confirm's window."""
    before = app.count("AZCTL_PLAN", re_escape(action))
    click()
    app.until("the plan of %s" % action,
              lambda: app.count("AZCTL_PLAN", re_escape(action)) > before)
    return app.until("the confirm's window", app.popup)


def done_after(app, label, action):
    """Runs `action()`, then waits for a new `AZCTL_ACTION <label> done`."""
    before = app.count("AZCTL_ACTION", re_escape("%s done" % label))
    action()
    app.until("%s done" % label,
              lambda: app.count("AZCTL_ACTION", re_escape("%s done" % label)) > before)


def wait_line(app, key, value, what):
    app.until(what, lambda: value in app.printed(key, r".*"))


def run_id(app, needle):
    """The job id of the newest AZCTL_RUN whose arguments hold `needle`."""
    for line in reversed(app.printed("AZCTL_RUN", r".*")):
        job, args = line.split(" ", 1)
        if needle in args:
            return int(job)
    return None


# The Logs table and the kinds of the events the fixtures hold.
LOGS_TABLE = P + "logs-table"
KINDS = ("disk_failed", "repair_started", "s3_error", "repair_finished", "heartbeat_late")
# A sorted column's header: its title and the arrow of the direction.
UP, DOWN = "\u25b2", "\u25bc"


def kinds_shown(app):
    """The Kind column of the Logs table, top to bottom."""
    return [t for t in app.texts_within(LOGS_TABLE) if t in KINDS]


def until_kinds(app, what, want):
    """Waits until the Logs table shows the kinds `want`, top to bottom."""
    try:
        app.until(what, lambda: kinds_shown(app) == want)
    except Failure as waited:
        try:
            shown = kinds_shown(app)
        except Exception:  # the app is gone: its own failure says why
            raise waited
        raise Failure("%s: the Logs table shows the kinds %s, not %s" % (what, shown, want))


def logs_sort_survives_a_refresh(app, out):
    """A header click sorts the Logs table by Kind (a second one Z to A); a refresh that brings
    a newer event shows it in its place in that order - not after the old rows, nor left out."""
    app.click_within(LOGS_TABLE, "Kind")
    app.until("Kind sorted A to Z", lambda: "Kind " + UP in app.texts_within(LOGS_TABLE))
    until_kinds(app, "the events A to Z", ["disk_failed", "repair_started", "s3_error"])
    app.click_within(LOGS_TABLE, "Kind " + UP)
    app.until("Kind sorted Z to A", lambda: "Kind " + DOWN in app.texts_within(LOGS_TABLE))
    until_kinds(app, "the events Z to A", ["s3_error", "repair_started", "disk_failed"])
    loaded = count(app, "LOADED logs", "logs")
    app.click(selector=P + "refresh")
    app.until("the logs fetched again", lambda: count(app, "LOADED logs", "logs") > loaded)
    app.frame(2)
    until_kinds(app, "the refresh's new event in its place",
                ["s3_error", "repair_started", "repair_finished", "disk_failed"])
    app.screenshot(os.path.join(out, "04b-logs-sorted.png"))
    app.log("logs: sorted by Kind Z to A; the refresh's new event shows in its place")


def plan_steps(name):
    """The steps of the plan fixture `name` (`block-order`)."""
    with open(os.path.join(APP_DIR, "fixtures", name + "-plan.json"), encoding="utf-8") as f:
        return json.load(f)["steps"]


def confirm_numbers_the_steps(app, window, steps):
    """The confirm (azul's MessageBox in the plan's window) numbers the plan's `steps` and shows
    its Confirm in the danger face: the plan costs money or cannot be undone."""
    def shown():
        nodes = app.hierarchy(window)
        said = [n.get("text") for n in nodes if n.get("text")]
        numbered = all("%d." % i in said and step in said for i, step in enumerate(steps, 1))
        red = any("__azul-btn-danger" in (n.get("classes") or []) for n in nodes)
        return numbered and red

    try:
        app.until("the confirm's numbered steps and its Confirm in the danger face", shown)
    except Failure as waited:
        try:
            said = [n.get("text") for n in app.hierarchy(window) if n.get("text")]
        except Exception:  # the app is gone: its own failure says why
            raise waited
        raise Failure("the confirm does not number the steps %s with its Confirm in the danger "
                      "face: %s" % (steps, said))


def fake_body(args, logs, out):
    binary = find_app(args.bin)
    data_dir = os.path.join(logs, "data")
    os.makedirs(data_dir, exist_ok=True)
    fake_log = os.path.join(logs, "fake-azctl.log")
    os.chmod(FAKE, 0o755)
    app = e2e.App(TAG, binary, ["--azctl", FAKE, "--data-dir", data_dir, "--size", "1320x900",
                                "--mode", "light"],
                  args.debug_port, logs, args.timeout,
                  extra_env={"AZCTL_FAKE_LOG": fake_log, "AZCTL_FAKE_SLOW": "60"})
    try:
        # ---- 1. up, the fake as azctl, its default environment ----
        ready = app.until("AZCTL_READY", lambda: app.last("AZCTL_READY"))
        if ready != FAKE:
            raise Failure("AzCtl drives %r, not the fake %r" % (ready, FAKE))
        app.until("dev when nothing names an environment", lambda: app.last("AZCTL_ENV") == "dev fallback")
        app.until("the overview", lambda: count(app, "LOADED status", "overview") > 0)
        app.frame(3)
        must_show(app, "Block b1", "leader", "DOWN", "node-down")
        app.screenshot(os.path.join(out, "01-overview.png"))
        app.click(selector=P + "live-b1")
        app.until("the live figures", lambda: count(app, "LOADED live:b1", "overview") > 0)
        app.frame(2)
        must_show(app, "Live figures", "4211")
        n = len(called(fake_log, "status"))
        app.click(selector=P + "refresh")
        app.until("the refetch", lambda: len(called(fake_log, "status")) > n)
        app.log("refresh fetched again (%d status calls)" % len(called(fake_log, "status")))

        # ---- 2. every page renders its documents ----
        page(app, "connections", "LOADED connections")
        must_show(app, "connection refused", "dev-lb", "3 of 4")
        app.screenshot(os.path.join(out, "02-connections.png"))
        page(app, "capacity", "LOADED capacity", "LOADED hetzner")
        must_show(app, "ORDER THE NEXT BLOCK (50 %)", "#2345003", "cx32")
        app.screenshot(os.path.join(out, "03-capacity.png"))
        page(app, "logs", "LOADED logs")
        must_show(app, "repair_started", "s3_error")
        app.screenshot(os.path.join(out, "04-logs.png"))
        logs_sort_survives_a_refresh(app, out)
        page(app, "disks", "LOADED disks")
        must_show(app, "azlin-data1", "failed")
        app.screenshot(os.path.join(out, "05-disks.png"))
        page(app, "network")
        app.click(selector=P + "net-run")
        app.until("the network check", lambda: count(app, "FINDINGS net", "network") > 0)
        app.frame(2)
        must_show(app, "azctl found problems", "connection refused")
        app.screenshot(os.path.join(out, "06-network.png"))
        page(app, "selftest")
        app.click(selector=P + "selftest-run")
        app.until("the self-test", lambda: count(app, "LOADED selftest", "selftest") > 0)
        app.frame(2)
        must_show(app, "blake3 matches", "404 after delete", "passed")
        app.screenshot(os.path.join(out, "07-selftest.png"))

        # ---- 3. an error document with its hint ----
        page(app, "keys", "LOADED secrets-status", "ERROR not_configured")
        must_show(app, "Not set up", "no secrets repo", "8, 9, 10", "in the keychain")
        app.screenshot(os.path.join(out, "08-keys.png"))

        # ---- 4. a paid action: plan, Cancel runs nothing, Confirm runs it ----
        page(app, "capacity", "LOADED capacity")
        app.click(selector=P + "suggestion-0")
        window = plan_window(app, "block order")
        confirm_numbers_the_steps(app, window, plan_steps("block-order"))
        app.screenshot(os.path.join(out, "09-plan-block-order.png"))
        app.click_exact("Cancel", window=window)
        app.until("the decline", lambda: app.last("AZCTL_DECLINED") == "block order")
        if not called(fake_log, "block", "order", "--dry-run"):
            raise Failure("the plan did not run `block order --dry-run`")
        if called(fake_log, "block", "order", "--yes"):
            raise Failure("Cancel still ran `block order --yes`")
        app.log("block order: planned, cancelled, nothing ordered")
        app.click(selector=P + "suggestion-0")
        window = plan_window(app, "block order")
        app.click_exact("Confirm", window=window)
        app.until("the order", lambda: app.last("AZCTL_ACTION") == "block order done")
        if not called(fake_log, "block", "order", "--yes"):
            raise Failure("Confirm did not run `block order --yes`")
        app.frame(2)
        must_show(app, "B20261005-1000-1")
        app.screenshot(os.path.join(out, "10-ordered.png"))

        # ---- 5. node provision: Escape declines; rotate and decide after Confirm ----
        app.text_input(P + "prov-server", "2345003")
        app.text_input(P + "prov-block", "b1")
        app.click(selector=P + "prov-plan")
        plan_window(app, "node provision")
        app.frame(2)
        app.screenshot(os.path.join(out, "11-plan-provision.png"))
        app.key("escape")
        app.until("the decline", lambda: app.last("AZCTL_DECLINED") == "node provision")
        prov = called(fake_log, "node", "provision")
        if not prov or any("--yes" in c for c in prov):
            raise Failure("node provision: expected only a plan, got %s" % prov)
        if not all("2345003" in c and "b1" in c for c in prov):
            raise Failure("node provision: the form's server and block are not in %s" % prov)

        page(app, "keys", "LOADED secrets-status")
        app.click(selector=P + "rotate-master")
        window = plan_window(app, "secrets rotate")
        app.click_exact("Confirm", window=window)
        app.until("the rotation", lambda: app.last("AZCTL_ACTION") == "secrets rotate done")
        if not called(fake_log, "secrets", "rotate", "token-master", "--yes"):
            raise Failure("Confirm did not run `secrets rotate token-master --yes`")

        page(app, "customers", "LOADED reports")
        must_show(app, "abc123", "Spam download page")
        app.click(text="#1")
        app.until("the report", lambda: count(app, "LOADED report-show", "customers") > 0)
        app.frame(2)
        must_show(app, "photos/book.pdf", "Ada Example")
        app.text_input(P + "decision", "copyright: confirmed")
        app.click(selector=P + "decide-plan")
        window = plan_window(app, "reports decide")
        app.screenshot(os.path.join(out, "12-plan-decide.png"))
        app.click_exact("Confirm", window=window)
        app.until("the decision", lambda: app.last("AZCTL_ACTION") == "reports decide done")
        decided = called(fake_log, "reports", "decide", "1", "--block", "--yes")
        if not decided or "copyright: confirmed" not in decided[-1]:
            raise Failure("Confirm did not run `reports decide 1 \"copyright: confirmed\" "
                          "--block --yes`: %s" % calls(fake_log)[-3:])
        app.screenshot(os.path.join(out, "13-decided.png"))

        # ---- 5b. an admin token (Keys); a payment event and an authority request (Customers) ----
        page(app, "keys", "LOADED secrets-status")
        must_show(app, "03ab77e1", "refused", "anchored", "pending")
        window = next_plan_window(app, "secrets rotate",
                                  lambda: app.click(selector=P + "admin-rotate-n1"))
        app.screenshot(os.path.join(out, "13b-plan-admin-rotate.png"))
        done_after(app, "secrets rotate", lambda: app.click_exact("Confirm", window=window))
        if not called(fake_log, "secrets", "rotate", "node-admin", "n1", "--yes"):
            raise Failure("Confirm did not run `secrets rotate node-admin n1 --yes`")
        app.log("n1's admin token: planned, confirmed")

        page(app, "customers", "LOADED reports")
        app.click_within(P + "customers-tab", "Payments")
        app.until("the payment events", lambda: count(app, "LOADED payments", "customers") > 0)
        app.frame(2)
        must_show(app, "chargeback", "ck_3f2a", "EUR 4.99")
        app.click_within(P + "payments-table", "#7")
        app.until("the payment event", lambda: count(app, "LOADED payment-show", "customers") > 0)
        app.frame(2)
        must_show(app, "MD0001", "unlinkable")
        app.screenshot(os.path.join(out, "13c-payment.png"))
        window = next_plan_window(app, "payments accept",
                                  lambda: app.click(selector=P + "accept-plan"))
        done_after(app, "payments accept", lambda: app.click_exact("Confirm", window=window))
        if not called(fake_log, "payments", "accept", "7", "--yes"):
            raise Failure("Confirm did not run `payments accept 7 --yes`")
        app.log("payment event #7: accepted after Confirm")

        app.click_within(P + "customers-tab", "Authority requests")
        app.until("the authority requests", lambda: count(app, "LOADED authority", "customers") > 0)
        app.frame(2)
        must_show(app, "LKA Berlin", "overdue")
        app.click_within(P + "authority-table", "#1")
        app.until("the request", lambda: count(app, "LOADED authority-show", "customers") > 0)
        app.frame(2)
        must_show(app, "photos/book.pdf", "gag order")
        app.text_input(P + "respond-decision", "partially complied")
        app.text_input(P + "respond-provided", "tier and status of d_7f3a")
        window = next_plan_window(app, "authority respond",
                                  lambda: app.click(selector=P + "respond-plan"))
        app.screenshot(os.path.join(out, "13d-plan-respond.png"))
        app.click_exact("Cancel", window=window)
        app.until("the decline", lambda: app.last("AZCTL_DECLINED") == "authority respond")
        responded = called(fake_log, "authority", "respond")
        if not responded or any("--yes" in c for c in responded):
            raise Failure("authority respond: expected only a plan, got %s" % responded)
        if not any("partially complied" in c and "1" in c for c in responded):
            raise Failure("authority respond: the decision is not in %s" % responded)
        app.text_input(P + "auth-authority", "LKA Hamburg")
        app.text_input(P + "auth-legal-basis", "StPO 100j")
        app.text_input(P + "auth-scope", "d_7f3a")
        done_after(app, "authority add", lambda: app.click(selector=P + "auth-submit"))
        added = called(fake_log, "authority", "add", "LKA Hamburg")
        if not added or any("--yes" in c for c in added):
            raise Failure("authority add: expected one run without --yes, got %s" % added)
        app.screenshot(os.path.join(out, "13e-authority.png"))
        page(app, "releases", "LOADED rollout")
        must_show(app, "v0.2.0", "pending")
        app.screenshot(os.path.join(out, "14-releases.png"))
        # ---- the Finance page (TAX-PLAN.md §15): figures, returns, a filing after Confirm ----
        page(app, "finance", "LOADED finance-summary", "LOADED finance-deadlines")
        must_show(app, "EUR 109.78", "OSS return", "EUR 10,000")
        app.screenshot(os.path.join(out, "14b-finance.png"))
        app.click_within(P + "finance-tab", "Returns")
        app.until("the returns", lambda: count(app, "LOADED finance-oss", "finance") > 0)
        app.frame(2)
        must_show(app, "Kz 83", "-49.24", "EUR 14.94")
        app.screenshot(os.path.join(out, "14c-finance-returns.png"))
        replace_text(app, "fin-reference", "BZSt-0001")
        window = next_plan_window(app, "finance filed",
                                  lambda: app.click(selector=P + "fin-filed-oss"))
        done_after(app, "finance filed", lambda: app.click_exact("Confirm", window=window))
        if not called(fake_log, "finance", "filed", "oss", "BZSt-0001", "--yes"):
            raise Failure("Confirm did not run `finance filed oss ... --reference BZSt-0001 --yes`")
        app.click_within(P + "finance-tab", "Projection")
        app.until("the projection", lambda: count(app, "LOADED finance-project", "finance") > 0)
        app.frame(2)
        must_show(app, "paddle", "Revenue against costs")
        app.screenshot(os.path.join(out, "14d-finance-projection.png"))
        app.log("finance: figures, returns, a filing after Confirm, the projection")
        page(app, "settings", "LOADED dev-status")
        must_show(app, "libsql://127.0.0.1:8080?tls=0", FAKE)
        app.screenshot(os.path.join(out, "15-settings.png"))

        # ---- 6. a long command's Cancel; follow and Stop ----
        page(app, "network")
        app.click(selector=P + "speed-run")
        app.until("the speed test", lambda: run_id(app, " speed ") is not None)
        job = run_id(app, " speed ")
        app.until("its progress", lambda: app.has_id("__azctl_progress"))
        app.frame(3)
        app.screenshot(os.path.join(out, "16-speed-running.png"))
        app.click(selector=P + "cancel-%d" % job)
        wait_line(app, "AZCTL_CANCEL", str(job), "the cancel")
        app.until("the speed test killed",
                  lambda: any(l.startswith("%d cancelled" % job) for l in app.printed("AZCTL_DONE")))
        app.log("speed test %d cancelled" % job)
        page(app, "logs", "LOADED logs")
        app.click(selector=P + "follow")
        app.until("the follow", lambda: run_id(app, "--follow") is not None)
        follow_job = run_id(app, "--follow")
        app.until("three follow lines", lambda: app.last("AZCTL_LINES") == "3")
        app.frame(2)
        must_show(app, "repair_finished", "heartbeat_late")
        until_kinds(app, "the followed event in its place",
                    ["s3_error", "repair_started", "repair_finished", "heartbeat_late",
                     "disk_failed"])
        app.screenshot(os.path.join(out, "17-follow.png"))
        app.click(selector=P + "follow")
        app.until("the follow stopped",
                  lambda: any(l.startswith("%d cancelled" % follow_job)
                              for l in app.printed("AZCTL_DONE")))

        # ---- 7. dark ----
        page(app, "overview")
        app.must("set_mode", mode="dark")
        app.must("wait_settled")
        app.screenshot(os.path.join(out, "18-dark.png"))
        app.log("PASS (%d azctl calls)" % len(calls(fake_log)))
        return True
    except Failure:
        print("---- stdout ----\n%s---- stderr ----\n%s"
              % (e2e.tail(app.out_path), e2e.tail(app.err_path)))
        raise
    finally:
        app.stop()


def real_body(args, logs, out):
    binary = find_app(args.bin)
    azctl = find_real_azctl()
    probe = subprocess.run([azctl, "--json", "--env", "dev", "dev", "status"],
                           capture_output=True, text=True, timeout=60)
    try:
        status = json.loads(probe.stdout or "{}")
    except ValueError:
        status = {}
    if probe.returncode != 0 or "error" in status or status.get("contract") != 1:
        raise Failure("--real needs the local dev environment (`azctl dev up --processes`) and an "
                      "azctl with --json: `azctl --json --env dev dev status` answered %r %r"
                      % (probe.stdout[:300], probe.stderr[:300]))
    data_dir = os.path.join(logs, "data")
    os.makedirs(data_dir, exist_ok=True)
    app = e2e.App(TAG, binary, ["--azctl", azctl, "--env", "dev", "--data-dir", data_dir,
                                "--size", "1320x900", "--mode", "light"],
                  args.debug_port, logs, args.timeout)
    try:
        app.until("AZCTL_READY", lambda: app.last("AZCTL_READY") == azctl)
        app.until("the overview", lambda: count(app, "LOADED status", "overview") > 0)
        must_show(app, "Block b1")
        app.screenshot(os.path.join(out, "r01-overview.png"))
        for name, markers in [
            ("connections", ["LOADED connections"]),
            ("capacity", ["LOADED capacity", "LOADED hetzner"]),
            ("logs", ["LOADED logs"]),
            ("disks", ["LOADED disks"]),
            ("keys", ["LOADED secrets-status"]),
            ("customers", ["LOADED reports"]),
            ("releases", ["LOADED rollout"]),
            ("finance", ["LOADED finance-summary"]),
            ("settings", ["LOADED dev-status"]),
        ]:
            page(app, name, *markers)
            app.screenshot(os.path.join(out, "r-%s.png" % name))
        # the Customers page's legal tabs (empty lists in dev)
        page(app, "customers", "LOADED reports")
        app.click_within(P + "customers-tab", "Payments")
        app.until("the payment events", lambda: count(app, "LOADED payments", "customers") > 0)
        app.click_within(P + "customers-tab", "Authority requests")
        app.until("the authority requests",
                  lambda: count(app, "LOADED authority", "customers") > 0)
        app.screenshot(os.path.join(out, "r-customers-legal.png"))
        errors = [e for e in app.printed("AZCTL_ERROR") if e != "keys not_configured"]
        if errors:
            raise Failure("error documents on the read pages: %s" % errors)
        page(app, "selftest")
        app.click(selector=P + "selftest-run")
        app.until("the self-test", lambda: count(app, "LOADED selftest", "selftest") > 0)
        app.screenshot(os.path.join(out, "r-selftest.png"))
        page(app, "network")
        app.click(selector=P + "net-run")
        app.until("the network check",
                  lambda: count(app, "LOADED net", "network") + count(app, "FINDINGS net", "network") > 0)
        replace_text(app, "speed-size", "1MB")
        replace_text(app, "speed-count", "2")
        app.click(selector=P + "speed-run")
        app.until("the speed test",
                  lambda: count(app, "LOADED speed", "network") + count(app, "FINDINGS speed", "network") > 0)
        app.screenshot(os.path.join(out, "r-network.png"))
        # a plan, never a run: declined
        page(app, "keys", "LOADED secrets-status")
        app.click(selector=P + "rotate-master")
        window = plan_window(app, "secrets rotate")
        app.click_exact("Cancel", window=window)
        app.until("the decline", lambda: app.last("AZCTL_DECLINED") == "secrets rotate")
        declines = app.count("AZCTL_DECLINED", re_escape("secrets rotate"))
        window = next_plan_window(app, "secrets rotate",
                                  lambda: app.click(selector=P + "admin-rotate-n1"))
        app.screenshot(os.path.join(out, "r-plan-admin-rotate.png"))
        app.click_exact("Cancel", window=window)
        app.until("the decline of the admin token rotation",
                  lambda: app.count("AZCTL_DECLINED", re_escape("secrets rotate")) > declines)
        app.log("PASS (real dev environment)")
        return True
    except Failure:
        print("---- stdout ----\n%s---- stderr ----\n%s"
              % (e2e.tail(app.out_path), e2e.tail(app.err_path)))
        raise
    finally:
        app.stop()


def body(args, logs, out):
    return real_body(args, logs, out) if REAL else fake_body(args, logs, out)


if __name__ == "__main__":
    e2e.run(TAG, body, argv=REST, default_port=8805)
