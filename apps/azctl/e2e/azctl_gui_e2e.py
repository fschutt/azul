#!/usr/bin/env python3
"""AzCtl end to end, headless, over azul's debug server.

DEFAULT (anywhere, no infrastructure): AzCtl's jobs run the FAKE azctl next to this script
(fake_azctl.py: the contract's documents from apps/azctl/fixtures/, every argument list it got
in a log) instead of its linked azctl - the script names it in AZCTL_E2E_FAKE, the one program a
job ever spawns and only under the E2E - and checks that

    1. the window comes up with the fake behind its jobs and the default environment (dev);
    2. every page renders its documents (Overview with a block's live figures, Connections,
       Capacity with the provider's servers, Logs, Disks, Network, Self-test, Keys & secrets,
       Customers - a report read -, Releases, Finance - the returns, `finance filed oss` after
       Confirm, the projection, the cost calculator's flags, the year-end of the year typed, the
       E-Bilanz written, "Close the year" planned and declined, the jurisdictions abroad and one
       code's checklist -, Prices - the ladder with each tier's capacity state, a draft's plan,
       `prices apply default` after Confirm, the ladder function -, Settings), and Refresh
       fetches again; the Logs
       table sorts by a header click (Kind, Z to A), and a refresh that brings a new event shows
       it in its place in that order;
    3. an error document renders with its hint (`secrets list`: not_configured);
    4. a paid action (`block order` from the capacity suggestion) shows its plan - azul's
       MessageBox numbering the plan's steps, Confirm in the danger face - and Cancel runs
       nothing: the fake saw `--dry-run` and no `--yes`; Confirm runs it with `--yes`;
    5. `secrets rotate token-master` and `reports decide 1 ... --block` run only after Confirm;
       `node provision` is planned and Escape declines it; n1's admin token rotation (Keys) and
       `payments accept 7` (Customers, Payments) run after Confirm; `authority respond 1` is
       planned and Cancel runs nothing; `authority add` (no confirm) runs at once; a cash-by-post
       code typed into the Cash by post tab is checked (`payments cash show`) and `payments cash
       activate <code> --received 1188` runs only after Confirm; a drive's ban (Incidents) is
       planned with its reason and grace and Cancel runs nothing;
    6. the local environment: the status light in the sidebar says running (3 of 3 nodes) and
       opens the Local environment page; the access keys show with the test drive's secret
       masked, "Reveal secrets" fetches `dev keys --show-secrets` and shows it, a copy button
       copies it (the notice names it, never the value), "Hide secrets" masks it again; "Create
       test drive" runs `dev drive create` and the new drive is listed; "Connect AzDrive to
       this test setup" (the Local page's alone) plans `dev use-local` and runs it after Confirm
       (AzCtl itself on dev); Wipe runs `dev stack wipe --yes` once its word is typed and the
       light goes to stopped; the sidebar's Start (its one place) runs the whole stack with the
       Single preset (`dev stack up --processes --preset single`), its progress shown, and the
       light comes back to running; the storage view shows each node's
       disks and the moves, "Add disk" on n1 runs `dev disk add --node n1`, "Evacuate" on its
       azlin-data0 plans `dev disk evacuate` and runs it after Confirm; no shell command shows
       anywhere;
    7. a long command (`speed`) shows its progress and Cancel kills it; `logs --follow` streams
       its lines (each new event in its place in the Logs table's order) and Stop ends it;
    7b. the coverage views (iso/docs/REVIEW-AZCTL-2026-10.md "Coverage"): the Overview's placement
       per datacenter with b1's warning (two of its three pieces in one datacenter), the Logs
       page's operator actions and n1's own log and boots (Follow reads it again), the Vouchers
       and Bans tabs and the cash checkouts waiting, the certificates of both domains and the
       nodes' Turso tokens (the renewal job planned, Cancel installs nothing), the failover
       domain's state and its switch (`dns failover enable --yes` only after Confirm), the
       runtime knobs (a sealed one by its size), the buckets, the cold archive, the drive pool;
    7d. Servers & disks: the cluster-map editor (what the layout survives, the picture, the
       unpublished changes with who made them, the rules; a rule taken as a typed step, the
       preview, Apply refused until the cluster's name is typed, then run, the moves watched);
       the Add-server
       wizard registers a server after Confirm, shows its boot instructions, waits for its
       report, shows the configuration check and confirms its disks into burn-in; the disks'
       life (a burn-in's progress, SMART, "safe to remove: Slot 07, serial ZL2ABC07"), a Burn in
       refused without the typed serial, then planned, declined, and run after Confirm;
    7e. Health: "Is everything OK?" runs `check` (only then), the verdict and its rows, the
       placement groups, the suspect disks first (the compacting one "42 % - temporarily read
       via parity", the one with scrub findings), Compact planned and declined, Abort and Deep
       scrub at once, Repair now / Pause / Resume;
    8. a screenshot after each step, the dark mode at the end.

--real: no fake. AzCtl runs its linked azctl against the LOCAL dev environment - refused unless
`AzCtl --cli --json --env dev dev status` answers (start it with the window's Start, or
`AzCtl --cli dev up --processes`); the read
pages must load without an error document (but `secrets list`, which has no repo in dev) - the
Customers page's Payments and Authority requests tabs included -, the Local environment page
shows the light running and the access keys, and the self-test, a small speed test and the
network check run. It never confirms a plan (the token master's and n1's admin token's rotations
and "Use this environment in my apps" are planned and declined).

AzCtl must be built in the azul-apps checkout (the workspace finds azul at ../azul):

    cd azul-apps && AZ_LINK_PATH=<azul>/target/release/libazul.a cargo build --release -p AzCtl
    (libazul linked in, apps/azctl/docs/BUILDING.md; --features dynamic-dev loads it instead;
    --real needs the local stack's commands too: --features dev, never in what is shipped)
    python3 apps/azctl/e2e/azctl_gui_e2e.py [--bin target/release/AzCtl] [--debug-port 8805]
        [--timeout 240] [--out <dir>] [--keep] [--real]

It imports azul's public E2E helper (scripts/azlin_e2e.py) from the azul checkout: $AZUL_DIR,
else the azul folder next to this repository. The shared Azlin config is a temporary file
(AZLIN_CONFIG), never the user's ~/.azlin/config.json.
"""

import json
import os
import re
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
APP_DIR = os.path.dirname(HERE)
REPO = os.path.dirname(os.path.dirname(APP_DIR))
FAKE = os.path.join(HERE, "fake_azctl.py")
TAG = "azctl"
# The window of the run. The pictures of the website are taken in a narrower one (azctl-pictures.yml), so that a
# card is as wide as the page of the site shows it and its words stay as big as they are on a screen.
WINDOW_SIZE = os.environ.get("AZCTL_E2E_SIZE") or "1320x900"
P = "#__azctl_"

# Never the user's shared config: one of the run's own, before the helper is imported.
if not os.environ.get("AZLIN_CONFIG"):
    os.environ["AZLIN_CONFIG"] = os.path.join(
        tempfile.mkdtemp(prefix="azctl-e2e-config-"), "config.json")


def azul_scripts():
    root = os.environ.get("AZUL_DIR") or REPO
    scripts = os.path.join(root, "scripts")
    if not os.path.isfile(os.path.join(scripts, "azlin_e2e.py")):
        sys.exit("azctl_gui_e2e: no scripts/azlin_e2e.py under %s - set AZUL_DIR to the azul "
                 "checkout" % root)
    return scripts


sys.path.insert(0, azul_scripts())
import azlin_e2e as e2e  # noqa: E402
from azlin_e2e import Failure  # noqa: E402


def take_own_switches(argv):
    """`--real` is this script's; the rest is the helper's."""
    real = "--real" in argv
    return real, [a for a in argv if a != "--real"]


REAL, REST = take_own_switches(sys.argv[1:])


def find_app(explicit):
    """AzCtl: --bin, else AZCTL_GUI_BIN, else apps/azctl/target/{release,debug}/AzCtl."""
    candidates = [explicit, os.environ.get("AZCTL_GUI_BIN")]
    candidates += [os.path.join(APP_DIR, "target", sub, "AzCtl") for sub in ("release", "debug")]
    for c in candidates:
        if c and os.path.isfile(c) and os.access(c, os.X_OK):
            return c
    raise Failure("no AzCtl binary; build it (cargo build --release -p AzCtl) or pass --bin "
                  "(tried %s)" % [c for c in candidates if c])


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


# Each Cancel of the run, with how often its command may run with `--yes` by the end: never, or
# once for a plan Confirmed later. A look right after Cancel passed a job that started a moment
# later (TESTREVIEW27 cancel_never_runs_yes); the end of the run looks again.
CANCELLED = []


def cancelled(log_path, what, *words, confirmed_later=False):
    """Cancel ran nothing now, and is checked again at the end ([`cancel_never_runs_yes`])."""
    if called(log_path, *words, "--yes"):
        raise Failure("Cancel still ran `%s --yes`" % what)
    CANCELLED.append((what, words, 1 if confirmed_later else 0))


def cancel_never_runs_yes(log_path):
    """At the end of the run: each cancelled command ran with `--yes` exactly as often as a later
    Confirm asked for, never more."""
    for what, words, want in CANCELLED:
        got = len(called(log_path, *words, "--yes"))
        if got != want:
            raise Failure("`%s --yes` ran %d time(s) after its Cancel, %d asked for" % (what, got, want))


def commands(log_path, *words):
    """The calls whose command (the words without the switches and `--env`'s value) starts
    with `words`: `check` is not `dns check`."""
    out = []
    for c in calls(log_path):
        ws, i = [], 0
        while i < len(c):
            if c[i].startswith("--"):
                i += 2 if c[i] == "--env" else 1
                continue
            ws.append(c[i])
            i += 1
        if ws[:len(words)] == list(words):
            out.append(c)
    return out


# The pages the sidebar lists as a part of another one: the host's row, the guest's row under
# it, what AzCtl prints when it shows, and the page its markers name. The Disks page's list of
# disks is Servers & disks' own Disks.
GUESTS = {
    "disks": ("servers", "nav-servers-disks", ("AZCTL_SECTION", "servers disks"), "servers"),
    "connections": ("network", "nav-network-connections", ("AZCTL_PAGE", "connections"), "connections"),
    "selftest": ("health", "nav-health-selftest", ("AZCTL_PAGE", "selftest"), "selftest"),
}


class InViewApp(e2e.App):
    """The app, whose clicks on a node of the window scroll it into view first, as a person scrolls
    before a click: the pages are longer than the window's 900 px, and a click at a node below its
    end would land on whatever is painted there (the Accept and Respond buttons)."""

    def click(self, selector=None, text=None, frames=2, every_dom=False, window=None):
        if selector and not window:
            try:
                self.op("scroll_into_view", selector=selector, block="center", behavior="instant")
            except Exception:  # not there yet: the click below waits for it
                pass
        return super().click(selector=selector, text=text, frames=frames, every_dom=every_dom,
                             window=window)

    def spot(self, scope, text):
        """Where the node holding `text` in `scope` (an id) shows on the window: its laid-out centre
        less the scroll of every scroll container it lies in. The helper's click by the node's
        index lands at the laid-out centre, which in a page that is scrolled (here by 195 px) is
        not where the node shows: a click at it hit the scrollbar below the table. Returns
        (x, y, the text node's index)."""
        def found():
            nodes, inside = self._within(scope)
            by_index = {n["index"]: n for n in nodes}
            for n in nodes:
                if n.get("text") == text and inside(n):
                    at = by_index.get(n.get("parent"))
                    while at is not None and not at.get("rect"):
                        at = by_index.get(at.get("parent"))
                    if at is not None:
                        return at, by_index, n["index"]
            return None

        self.until('the text "%s" in %s' % (text, scope), found)
        self.settle(limit=2.0)
        at, by_index, index = found() or self.until('the text "%s" in %s' % (text, scope), found)
        states = (self.value("get_scroll_states") or {}).get("scroll_states") or []
        scrolled = {st["node_id"]: (st.get("scroll_x", 0.0), st.get("scroll_y", 0.0)) for st in states}
        dx = dy = 0.0
        node = at
        for _ in range(256):
            if node is None:
                break
            sx, sy = scrolled.get(node["index"], (0.0, 0.0))
            dx, dy = dx + sx, dy + sy
            node = by_index.get(node.get("parent"))
        r = at["rect"]
        return (r["x"] + r["width"] / 2.0 - dx, r["y"] + r["height"] / 2.0 - dy, index)

    def texts(self, every_dom=True):
        """The rows of the tables too: each DataTable has a document of its own."""
        return super().texts(every_dom)

    def shows(self, text, every_dom=True):
        return super().shows(text, every_dom)

    def texts_within(self, scope, every_dom=True):
        return super().texts_within(scope, every_dom)

    def click_within(self, scope, text, frames=2, every_dom=False):
        """A node of a scrolled page is clicked where it shows (see `spot`), one of a table's rows
        by the engine."""
        if every_dom or not scope.startswith("#") or text not in super().texts_within(scope):
            return super().click_within(scope, text, frames=frames, every_dom=True)
        x, y, _ = self.spot(scope, text)
        self.must("click", x=x, y=y)
        self.frame(frames)


def into_view(app, selector):
    """Scrolls so `selector`'s node shows, as a person scrolls before a click: every page's
    sub-pages are listed, so the sidebar is taller than the window (and so is a long page), and a
    click at a node below its end would land on whatever is painted there."""
    app.op("scroll_into_view", selector=selector, block="center", behavior="instant")
    app.settle(limit=2.0)


def page(app, name, *markers):
    """Clicks page `name` in the sidebar (a part of another page: its host's row, then its own
    under it) and waits until its markers (`LOADED <slot>`, `FINDINGS <slot>`, `ERROR <kind>`)
    were printed (a page shown again within half a minute keeps its documents and fetches
    nothing new)."""
    if name in GUESTS:
        host, row, (key, said), marked = GUESTS[name]
        into_view(app, P + "nav-" + host)
        app.click(selector=P + "nav-" + host)
        app.frame(2)
    else:
        row, key, said, marked = "nav-" + name, "AZCTL_PAGE", name, name
    shown = len(app.printed(key, re_escape(said)))
    into_view(app, P + row)
    app.click(selector=P + row)
    app.until("%s %s" % (key, said), lambda: len(app.printed(key, re_escape(said))) > shown)
    for m in markers:
        app.until("%s on %s" % (m, name), lambda m=m: count(app, m, marked) > 0)
    app.frame(2)


def sub(app, page, name, title):
    """Clicks the sub-page `title` of `page` in the sidebar (its row stands inside the page's
    group `<page>-tab`) and waits until AzCtl says it shows it (`AZCTL_SECTION <page> <name>`)."""
    shown = app.count("AZCTL_SECTION", re_escape("%s %s" % (page, name)))
    row = P + "nav-%s-%s" % (page, name)
    # the row says its title in the page's group
    app.until('the text "%s" in the %s group' % (title, page),
              lambda: app.has(row) and title in app.texts_within(P + "%s-tab" % page))
    into_view(app, row)
    # by its id, which the app resolves when the click lands: the sidebar is rebuilt every second
    # (the status light's poll), and a node's number taken before may name a later row by then
    app.click(selector=row)
    app.until("the sub-page %s of %s" % (name, page),
              lambda: app.count("AZCTL_SECTION", re_escape("%s %s" % (page, name))) > shown)
    app.frame(2)


def re_escape(text):
    import re
    return re.escape(text)


def pick_option(app, stem, option):
    """Chooses `option` in the DropDown `stem`: a click opens its menu (a popup of its own, else
    in the window), and the option is clicked there."""
    app.click(selector=P + stem)
    kept = app.deadline
    app.deadline = min(kept, time.time() + 6)
    try:
        popup = app.until("the options of %s" % stem, app.popup)
    except Failure:
        popup = None
    finally:
        app.deadline = kept
    app.click_exact(option, window=popup) if popup else app.click_exact(option)
    app.frame(2)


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
        try:
            app.until('the text "%s"' % t, lambda t=t: app.shows(t))
        except Failure as failed:
            # what the window did show says at once whether the words or the page changed
            try:
                seen = " | ".join(x for x in app.texts_within(P + "page") if x.strip())
            except Exception:  # the app is gone: its own failure says why
                raise failed
            raise Failure("%s; the window shows: %s" % (failed, seen[:3000]))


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


def words_of_step(step):
    """What AzCtl shows of a plan's step: it shows no command (`model::strip_commands`), so a step
    "wait for delivery: `azctl providers status` lists the servers" reads "wait for delivery", and a
    step that is nothing but commands is not shown (the others are numbered without it)."""
    return re.split(r":?\s*`azctl", step)[0].strip()


def confirm_numbers_the_steps(app, window, steps):
    """The confirm (azul's MessageBox in the plan's window) numbers the plan's `steps` (as AzCtl
    shows them, [`words_of_step`]) and shows its Confirm in the danger face: the plan costs money or
    cannot be undone."""
    steps = [w for w in (words_of_step(x) for x in steps) if w]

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


def command_words(argv):
    """A call's command words: its arguments without the switches (`--env dev` with its value)."""
    out, i = [], 0
    while i < len(argv):
        a = argv[i]
        if a == "--env":
            i += 2
            continue
        if not a.startswith("--"):
            out.append(a)
        i += 1
    return out


def fleet_status(log_path):
    """The `status` calls the fake got (not the light's `dev status --quick`: every call carries
    `--env dev`, so its words are what tell them apart)."""
    return [c for c in calls(log_path) if command_words(c)[:1] == ["status"]]


MASK = "********"
# The test drive's secret in the fixtures (dev-keys-shown.json): it shows only once revealed.
SECRET = "kD9vS3cr3t-7f3a-Wq2eRty"


def light_says(app, word):
    """Whether the status light's last marker is `word` (`running`, `stopped`, ...)."""
    return (app.last("AZCTL_LOCAL") or "").startswith(word)


def no_shell_command(app):
    """No text of the window asks the operator to type a command."""
    for text in app.texts():
        for needle in ("azctl dev", "`azctl", "cargo build"):
            if text and needle in text:
                raise Failure("the window shows a shell command: %r" % text)


def local_environment(app, fake_log, out):
    """The status light, the Local environment page, keys masked and revealed, a test drive,
    AzDrive connected to the test setup, Wipe, the sidebar's Start."""
    app.until("the light running", lambda: light_says(app, "running"))
    # the sidebar's few words; Start and Stop are its own, connecting AzDrive the Local page's
    must_show(app, "Running, 3 of 3 nodes")
    if app.has_id("__azctl_local-everywhere"):
        raise Failure("the sidebar repeats the Local page's Connect AzDrive")
    shown = len(app.printed("AZCTL_PAGE", re_escape("local")))
    app.click(selector=P + "local-light")
    app.until("the light opens the Local environment page",
              lambda: len(app.printed("AZCTL_PAGE", re_escape("local"))) > shown)
    for m in ("LOADED dev-keys", "LOADED dev-logs"):
        app.until("%s on local" % m, lambda m=m: count(app, m, "local") > 0)
    app.frame(2)
    must_show(app, "http://127.0.0.1:8081", "http://127.0.0.1:9000", "n1 directly",
              "AZKQ4F2RZ7TQ", MASK, "Use in AzDrive")
    for twice in ("local-create", "local-teardown", "stack-start", "stack-stop"):
        if app.has_id("__azctl_" + twice):
            raise Failure("the Local page repeats the sidebar's Start or Stop: %s" % twice)
    if app.shows(SECRET):
        raise Failure("the test drive's secret shows before Reveal")
    no_shell_command(app)
    app.screenshot(os.path.join(out, "15b-local.png"))

    revealed = len(called(fake_log, "dev", "keys", "--show-secrets"))
    app.click(selector=P + "local-reveal")
    app.until("dev keys --show-secrets",
              lambda: len(called(fake_log, "dev", "keys", "--show-secrets")) > revealed)
    app.until("the secret shown", lambda: app.shows(SECRET))
    app.click(selector=P + "copy-d-7f3a-secret-key")
    app.until("the copy", lambda: app.last("AZCTL_COPIED") == "d_7f3a Secret key")
    if SECRET in " ".join(app.printed("AZCTL_NOTICE", r".*")):
        raise Failure("the notice names the secret's value")
    app.screenshot(os.path.join(out, "15c-local-revealed.png"))
    app.click(selector=P + "local-reveal")
    app.until("the secret masked again", lambda: not app.shows(SECRET))
    app.log("local: keys masked, revealed, copied, masked again")

    done_after(app, "dev drive create", lambda: app.click(selector=P + "drive-create"))
    made = called(fake_log, "dev", "drive", "create")
    if not made or "100GB" not in made[-1] or "Test drive" not in made[-1]:
        raise Failure("Create test drive did not run `dev drive create --tier 100GB --name "
                      "\"Test drive\"`: %s" % made)
    app.until("the new test drive", lambda: app.shows("d_9c41"))
    app.log("local: test drive d_9c41 created")

    window = next_plan_window(app, "dev use-local",
                              lambda: app.click(selector=P + "local-page-everywhere"))
    app.screenshot(os.path.join(out, "15d-plan-use-local.png"))
    if called(fake_log, "dev", "use-local", "--yes"):
        raise Failure("`dev use-local --yes` ran before the Confirm")
    done_after(app, "dev use-local", lambda: app.click_exact("Confirm", window=window))
    if not called(fake_log, "dev", "use-local", "--yes"):
        raise Failure("Confirm did not run `dev use-local --yes`")
    app.until("AzCtl itself on dev", lambda: app.last("AZCTL_EVERYWHERE") == "on")
    app.until("the page offers the way back", lambda: app.shows("Back to the real servers"))
    app.log("local: the apps use the local environment, AzCtl too")

    # Wipe: the word typed first, then everything the stack kept goes
    app.click(selector=P + "stack-wipe")
    app.until("the word asked for", lambda: app.has_id("__azctl_stack-wipe-word"))
    app.text_input(P + "stack-wipe-word", "wipe")
    app.screenshot(os.path.join(out, "15e-wipe-asks.png"))
    done_after(app, "dev stack wipe", lambda: app.click(selector=P + "stack-wipe-confirm"))
    if not called(fake_log, "dev", "stack", "wipe", "--yes"):
        raise Failure("Wipe did not run `dev stack wipe --yes`")
    app.until("the light stopped", lambda: light_says(app, "stopped"))
    must_show(app, "Stopped")
    no_shell_command(app)
    app.screenshot(os.path.join(out, "15f-local-stopped.png"))

    # the sidebar's Start: the whole stack, as the Local page chooses (the Single preset)
    app.click(selector=P + "local-start")
    app.until("the start", lambda: run_id(app, " dev stack up ") is not None)
    app.until("the light starting", lambda: light_says(app, "starting"))
    app.until("its progress", lambda: app.has_id("__azctl_progress"))
    app.frame(2)
    app.screenshot(os.path.join(out, "15g-local-starting.png"))
    app.until("started", lambda: app.last("AZCTL_ACTION") == "dev stack up done")
    up = called(fake_log, "dev", "stack", "up", "--processes")
    if not up or not all(x in up[-1] for x in ("--preset", "single")):
        raise Failure("Start did not start the Single preset (`dev stack up --processes --preset single`): %s" % up)
    app.until("the light running again", lambda: light_says(app, "running"))
    app.screenshot(os.path.join(out, "15h-local-running.png"))
    app.log("local: wiped, started again with the whole stack")

    # the storage view: each node's disks and the moves; a disk added, a disk evacuated
    app.until("the storage view", lambda: app.has(P + "local-storage"))
    must_show(app, "Spreading data", "azlin-data2")
    app.screenshot(os.path.join(out, "15i-local-storage.png"))
    done_after(app, "dev disk add", lambda: app.click(selector=P + "local-add-disk-n1"))
    if not called(fake_log, "dev", "disk", "add", "--node", "n1"):
        raise Failure("Add disk did not run `dev disk add --node n1`")
    window = next_plan_window(app, "dev disk evacuate",
                              lambda: app.click(selector=P + "local-evacuate-n1-azlin-data0"))
    confirm_numbers_the_steps(app, window, plan_steps("dev-disk-evacuate"))
    done_after(app, "dev disk evacuate", lambda: app.click_exact("Confirm", window=window))
    if not called(fake_log, "dev", "disk", "evacuate", "--node", "n1", "--disk", "azlin-data0", "--yes"):
        raise Failure("Confirm did not run `dev disk evacuate --node n1 --disk azlin-data0 --yes`")
    no_shell_command(app)
    app.log("local: the storage view, a disk added, a disk evacuated")


def coverage(app, fake_log, out):
    """Step 7b, the coverage views (iso/docs/REVIEW-AZCTL-2026-10.md "Coverage"): every table an
    operator needs has its view, and the new actions plan first."""
    # Overview: the placement per datacenter; on the local environment (this run's dev) every
    # server stands on this computer, so b1's two pieces in DC-A-8 are no warning there (the
    # warning itself: model_tests' placement_warnings)
    page(app, "overview", "LOADED status")
    app.until("the placement", lambda: count(app, "LOADED placement", "overview") > 0)
    must_show(app, "Placement", "DC-B-3", "all on this computer")
    if app.shows("would lose data if DC-A-8"):
        raise Failure("the local environment's placement warns")
    app.screenshot(os.path.join(out, "16a-placement.png"))
    # Logs: the operator's actions, then n1's own log and its boots; Follow fetches it again
    page(app, "logs", "LOADED logs")
    app.until("the audit trail", lambda: count(app, "LOADED audit", "logs") > 0)
    sub(app, "logs", "audit", "Operator actions")
    must_show(app, "Operator actions", "lb-sync", "1 creates, 0 updates, 0 deletes")
    sub(app, "logs", "node", "Server log")
    replace_text(app, "logs-node", "n1")
    app.click(selector=P + "node-log-show")
    app.until("n1's log", lambda: count(app, "LOADED node-logs", "logs") > 0)
    app.until("n1's boots", lambda: count(app, "LOADED node-boots", "logs") > 0)
    must_show(app, "n1's own log and boots", "slow fsync 812 ms on azlin-data1", "handover:0.9.3")
    app.screenshot(os.path.join(out, "16b-node-log.png"))
    before = len(called(fake_log, "node", "logs", "n1"))
    app.click(selector=P + "node-log-follow")
    app.until("a followed node log is read again",
              lambda: len(called(fake_log, "node", "logs", "n1")) > before + 1)
    app.click(selector=P + "node-log-follow")
    app.log("node log: n1's lines and boots shown, Follow reads it again")
    # Customers: vouchers (hashes only), bans with the grace's end, cash checkouts waiting
    page(app, "customers")
    sub(app, "customers", "vouchers", "Vouchers")
    app.until("the vouchers", lambda: count(app, "LOADED vouchers", "customers") > 0)
    must_show(app, "reseller:shop", "Issued", "Redeemed", "Voided")
    sub(app, "customers", "bans", "Bans")
    app.until("the bans", lambda: count(app, "LOADED bans", "customers") > 0)
    must_show(app, "Banned drives", "spam links", "grace: 28 h left")
    sub(app, "customers", "cash", "Cash by post")
    app.until("the cash checkouts", lambda: count(app, "LOADED cash-list", "customers") > 0)
    must_show(app, "Waiting for their money", "ck_cash1")
    app.screenshot(os.path.join(out, "16c-cash-waiting.png"))
    # Keys & secrets: the certificates of both domains, the nodes' Turso tokens; the renewal
    # job is planned and Cancel installs nothing
    page(app, "keys", "LOADED secrets-status")
    app.until("the certificates", lambda: count(app, "LOADED cert-status", "keys") > 0)
    sub(app, "keys", "certs", "Certificates")
    must_show(app, "Certificates", "azlin-dns-failover.com (failover)")
    window = next_plan_window(app, "cert schedule",
                              lambda: app.click(selector=P + "cert-schedule"))
    app.click_exact("Cancel", window=window)
    app.until("the decline", lambda: app.last("AZCTL_DECLINED") == "cert schedule")
    cancelled(fake_log, "cert schedule", "cert", "schedule")
    sub(app, "keys", "tokens", "Database tokens")
    must_show(app, "The servers' database tokens", "1 ending within 7 days")
    # Network: the failover domain's state; the switch is planned, and runs after Confirm
    page(app, "network")
    app.until("the failover domain", lambda: count(app, "LOADED failover", "network") > 0)
    sub(app, "network", "failover", "Failover")
    must_show(app, "Failover domain", "2 of 3: some DNS records are missing")
    window = next_plan_window(app, "dns failover enable",
                              lambda: app.click(selector=P + "failover-enable"))
    app.screenshot(os.path.join(out, "16d-plan-failover.png"))
    if called(fake_log, "dns", "failover", "enable", "--yes"):
        raise Failure("`dns failover enable --yes` ran before the Confirm")
    done_after(app, "dns failover enable", lambda: app.click_exact("Confirm", window=window))
    if not called(fake_log, "dns", "failover", "enable", "--yes"):
        raise Failure("Confirm did not run `dns failover enable --yes`")
    # Settings: the runtime knobs, a sealed one by its size only
    page(app, "settings", "LOADED config")
    app.until("the knobs", lambda: count(app, "LOADED node-config", "settings") > 0)
    sub(app, "settings", "knobs", "Server settings")
    must_show(app, "Server settings", "sealed (64 bytes)")
    # Capacity: the buckets and the cold archive; Connections: the drive pool
    page(app, "capacity", "LOADED capacity")
    app.until("the buckets", lambda: count(app, "LOADED buckets", "capacity") > 0)
    sub(app, "capacity", "buckets", "Buckets")
    must_show(app, "Buckets", "Cold archive", "d-devtest")
    page(app, "connections", "LOADED connections")
    must_show(app, "Drive pool", "1 tier empty: paid signups wait")
    app.screenshot(os.path.join(out, "16e-pool.png"))
    app.log("coverage: placement, audit, node log, vouchers, bans, cash, certificates, failover,"
            " knobs, buckets, cold archive and pool shown; the new actions plan first")


def alerts(app, fake_log, out):
    """Step 7c, the Alerts page: the open alerts in the notices' words with what to do, the
    mutes, the history; "Send a test alert", "Mute 2 h" and "Unmute" run their azctl command at
    once (none deletes anything)."""
    page(app, "alerts", "LOADED alerts")
    must_show(app, "Open alerts", "Azlin critical: block 1 cannot serve. Open AzCtl.",
              "What to do:", "Mutes", "Delivery", "Resolved (7 days)", "time-sync:n2")
    app.screenshot(os.path.join(out, "16f-alerts.png"))
    done_after(app, "alerts test", lambda: app.click(selector=P + "alert-test"))
    if not called(fake_log, "alerts", "test"):
        raise Failure("Send a test alert did not run `alerts test`")
    done_after(app, "alerts mute", lambda: app.click(selector=P + "alert-mute-block-down-b1"))
    if not called(fake_log, "alerts", "mute", "block-down", "--for", "2h", "--block", "1"):
        raise Failure("Mute 2 h did not run `alerts mute block-down --for 2h --block 1`: %s"
                      % calls(fake_log)[-2:])
    done_after(app, "alerts unmute",
               lambda: app.click(selector=P + "alert-unmute-node-down-node-3"))
    if not called(fake_log, "alerts", "unmute", "node-down", "--node", "3"):
        raise Failure("Unmute did not run `alerts unmute node-down --node 3`: %s"
                      % calls(fake_log)[-2:])
    app.log("alerts: open alerts, mutes and history shown; test, mute and unmute ran at once")


def servers(app, fake_log, out):
    """Step 7d, Servers & disks: the cluster-map editor shows what the layout survives (4 + 2,
    fixed), the picture of the datacenter with its servers, the unpublished changes in
    sentences with who made each step, the rules each with what it survives, the space; Use
    this rule runs a step on the draft as a typed call (its JSON on the command line the fake
    gets), the preview says what moves and asks for the cluster's name since protection drops,
    Apply without it runs nothing, with it `map apply --yes`, and the moves are watched. Then
    the Add-server wizard: the details,
    the costs, Register (`server add`, planned, then run after Confirm) shows the boot
    instructions; Check & confirm waits for the node's report, then shows the configuration
    check (green, amber and red rows with their fixes), and Confirm puts the disks into burn-in."""
    page(app, "servers", "LOADED map-editor", "LOADED map-moves", "LOADED disk-life")
    # the Map sub-page: the cluster-map editor (the page opens on the sub-page last shown: Disks)
    sub(app, "servers", "map", "Map")
    must_show(app, "Servers & disks", "Protection",
              "Each chunk is cut into 4 data pieces and 2 spare pieces", "is fixed for now",
              "ams1-s2", "Unpublished changes",
              "Add server ams1-s2 in ams1 with 6 disks (96.0 TB)",
              "Disk 3 on ams1-s1: share 100 % \u2192 50 %", "operator, ", "Placement rule",
              "At least 3 servers, at most 2 pieces on each", "Raw space")
    app.screenshot(os.path.join(out, "16g-servers.png"))
    # the Disks sub-page: the disks' life
    sub(app, "servers", "disks", "Disks")
    must_show(app, "Disk tests, health, removals",
              "ams1-s1: safe to remove: Slot 07, serial ZL2ABC07", "17.5 % (writing)",
              "SMART 197 (pending sectors) grew by 2 within a week", "not trusted")
    app.screenshot(os.path.join(out, "16g1-servers-disks.png"))
    # a burn-in overwrites a disk: without its serial typed it is not even planned
    burn = P + "disk-ams1-s2-azlin-data2-burnin"
    app.click(selector=burn)
    must_show(app, "type the serial of azlin-data2 on ams1-s2")
    if called(fake_log, "disk", "burnin"):
        raise Failure("Burn in ran without the serial typed")
    replace_text(app, "servers-burnin-confirm", "ZL2ABC14")
    window = next_plan_window(app, "disk burnin", lambda: app.click(selector=burn))
    app.click_exact("Cancel", window=window)
    app.frame(3)
    cancelled(fake_log, "disk burnin", "disk", "burnin", "ams1-s2", "azlin-data2", "--confirm",
              "ZL2ABC14", confirmed_later=True)
    window = next_plan_window(app, "disk burnin", lambda: app.click(selector=burn))
    done_after(app, "disk burnin", lambda: app.click_exact("Confirm", window=window))
    if not called(fake_log, "disk", "burnin", "ams1-s2", "azlin-data2", "--confirm", "ZL2ABC14",
                  "--yes"):
        raise Failure("Confirm did not run `disk burnin ... --confirm ZL2ABC14 --yes`: %s"
                      % calls(fake_log)[-2:])
    app.screenshot(os.path.join(out, "16g2-servers-burnin.png"))
    # back on Map: a rule is one step on the draft; the preview asks for the cluster's name
    # before a change that lowers protection is applied
    sub(app, "servers", "map", "Map")
    step = json.dumps({"edit": "set_rule", "rule": {"kind": "three-servers"}},
                      separators=(",", ":"))
    app.click(selector=P + "map-rule-three-servers")
    app.until("the rule's step", lambda: called(fake_log, "map", "edit", step))
    must_show(app, "set the placement rule to: At least 3 servers",
              "This rule needs at least 3 servers")
    app.click(selector=P + "map-preview-open")
    app.until("the preview", lambda: commands(fake_log, "map", "preview"))
    must_show(app, "Data that moves", "about 4.0 TB of the 12.0 TB stored (33.3 %)",
              "This change lowers what the cluster survives. Type eu1 to apply it anyway.")
    app.screenshot(os.path.join(out, "16g3-servers-preview.png"))
    app.click(selector=P + "map-apply")
    must_show(app, "A change that lowers protection is confirmed by typing eu1.")
    if called(fake_log, "map", "apply", "--yes"):
        raise Failure("Apply ran without the cluster's name typed")
    replace_text(app, "map-confirm", "eu1")
    done_after(app, "map apply", lambda: app.click(selector=P + "map-apply"))
    if not called(fake_log, "map", "apply", "--yes"):
        raise Failure("Apply with the name typed did not run `map apply --yes`")
    app.until("a look at the moves after Apply",
              lambda: len(commands(fake_log, "map", "moves")) > 1)
    must_show(app, "Data on the move")
    # the wizard (the Add a server sub-page): details, costs, register
    sub(app, "servers", "add", "Add a server")
    must_show(app, "Add a server")
    replace_text(app, "srv-name", "ams1-s2")
    replace_text(app, "srv-dc", "ams1")
    pick_option(app, "srv-profile", "qemu-x86-v1-virtio")
    replace_text(app, "srv-public-ip", "198.51.100.4")
    replace_text(app, "srv-ipmi-addr", "10.1.2.4")
    app.click_within(P + "servers-steps", "2 Costs")
    app.frame(2)
    replace_text(app, "cost-price", "2499.00")
    replace_text(app, "cost-rent", "514.00")
    app.screenshot(os.path.join(out, "16h-servers-costs.png"))
    app.click_within(P + "servers-steps", "3 Register & start")
    app.frame(2)
    window = next_plan_window(app, "server add", lambda: app.click(selector=P + "servers-register"))
    done_after(app, "server add", lambda: app.click_exact("Confirm", window=window))
    if not called(fake_log, "server", "add", "--name", "ams1-s2", "--dc", "ams1",
                  "--public-ip", "198.51.100.4", "--price", "2499.00", "--yes"):
        raise Failure("Register did not run `server add` with the wizard's fields: %s"
                      % calls(fake_log)[-2:])
    must_show(app, "Server 4 is registered", "AZLINESP")
    app.screenshot(os.path.join(out, "16i-servers-boot.png"))
    app.click_within(P + "servers-steps", "4 Check & confirm")
    app.frame(2)
    must_show(app, "waiting for ams1-s2")
    app.click(selector=P + "servers-watch")
    must_show(app, "ams1-s2 reported: 12 disks found", "No SSD found",
              "1 of 12 data disks refused", "Replace the refused disks")
    app.screenshot(os.path.join(out, "16j-servers-check.png"))
    app.click(selector=P + "servers-confirm")
    app.until("server confirm", lambda: called(fake_log, "server", "confirm", "4"))
    must_show(app, "11 disks being tested, 1 refused")
    app.log("servers: the map editor (protection, picture, changes with their steps, rules), a "
            "rule as a typed step, the preview, Apply refused until the cluster's name was typed, "
            "then run, the moves watched; the disks' life with what to pull; a burn-in refused untyped, declined, then run with the "
            "serial; a server registered, waited for, checked and its disks confirmed into "
            "burn-in")


def health(app, fake_log, out):
    """Step 7e, Health: the page fetches `repair status` and the SMART snapshots, never `check`
    on its own; "Is everything OK?" runs `check` and shows the verdict with its rows. The
    placement groups, the suspect disks first (compacting, scrub findings), Compact is planned
    and Cancel runs nothing, Abort and Deep scrub run at once, and so do Repair now, Pause and
    Resume."""
    page(app, "health", "LOADED repair-status", "LOADED health-smart")
    if commands(fake_log, "check"):
        raise Failure("the Health page ran `check` before it was asked")
    must_show(app, "Is everything OK?", "Data safety", "16,381 of 16,384 groups have all 6 pieces",
              "Being cleaned up: 42 %, its data is read from the other disks meanwhile",
              "2 bad pieces found, 3 groups being rebuilt onto it",
              "Repairs and data moves", "degraded")
    app.click(selector=P + "health-run")
    app.until("check", lambda: commands(fake_log, "check"))
    must_show(app, "Working, with something to watch", "3 placement groups at 5 of 6",
              "The off-site copy reports nothing", "Chunks checked", "Map version")
    app.screenshot(os.path.join(out, "16k-health.png"))
    window = next_plan_window(app, "disk compact",
                              lambda: app.click(selector=P + "health-compact-5"))
    app.click_exact("Cancel", window=window)
    app.frame(3)
    cancelled(fake_log, "disk compact 5", "disk", "compact", "5")
    app.click(selector=P + "health-abort-3")
    app.until("abort", lambda: called(fake_log, "disk", "compact", "3", "--abort"))
    app.click(selector=P + "health-scrub-7")
    app.until("deep scrub", lambda: called(fake_log, "scrub", "start", "--disk", "7", "--deep"))
    for stem, words in (("health-repair-now", ("repair", "now")),
                        ("health-pause", ("repair", "pause", "--for", "4h")),
                        ("health-resume", ("repair", "resume"))):
        app.click(selector=P + stem)
        app.until(" ".join(words), lambda w=words: called(fake_log, *w))
    app.log("health: the check ran on the click only and showed its verdict; the suspect "
            "disks, compaction planned and declined, abort, deep scrub and the repair triggers")


def fake_body(args, logs, out):
    binary = find_app(args.bin)
    data_dir = os.path.join(logs, "data")
    os.makedirs(data_dir, exist_ok=True)
    fake_log = os.path.join(logs, "fake-azctl.log")
    os.chmod(FAKE, 0o755)
    # English words whatever the system's language: the checks read them
    app = InViewApp(TAG, binary, ["--data-dir", data_dir, "--size", WINDOW_SIZE,
                                "--mode", "light", "--language", "en"],
                  args.debug_port, logs, args.timeout,
                  extra_env={"AZCTL_E2E_FAKE": FAKE, "AZCTL_FAKE_LOG": fake_log,
                             "AZCTL_FAKE_SLOW": "60"})
    try:
        # ---- 1. up, the fake behind the jobs, the default environment ----
        ready = app.until("AZCTL_READY", lambda: app.last("AZCTL_READY"))
        if ready != FAKE:
            raise Failure("AzCtl's jobs run %r, not the fake %r" % (ready, FAKE))
        app.until("dev when nothing names an environment", lambda: app.last("AZCTL_ENV") == "dev fallback")
        # the first start (no environment chosen yet, none asked for) opens Setup and its checklist
        app.until("Setup on the first start", lambda: app.last("AZCTL_PAGE") == "setup")
        app.until("the setup checklist", lambda: count(app, "LOADED setup-status", "setup") > 0)
        app.frame(2)
        app.screenshot(os.path.join(out, "00-setup.png"))
        page(app, "overview", "LOADED status")
        app.frame(3)
        must_show(app, "Block b1", "leader", "DOWN", "node-down")
        app.screenshot(os.path.join(out, "01-overview.png"))
        app.click(selector=P + "live-b1")
        app.until("the live figures", lambda: count(app, "LOADED live:b1", "overview") > 0)
        app.frame(2)
        must_show(app, "Live figures", "4211")
        n = len(fleet_status(fake_log))
        app.click(selector=P + "refresh")
        app.until("the refetch", lambda: len(fleet_status(fake_log)) > n)
        app.log("refresh fetched again (%d status calls)" % len(fleet_status(fake_log)))

        # ---- 2. every page renders its documents ----
        page(app, "connections", "LOADED connections")
        must_show(app, "connection refused", "dev-lb", "3 of 4")
        app.screenshot(os.path.join(out, "02-connections.png"))
        page(app, "capacity", "LOADED capacity", "LOADED providers")
        must_show(app, "ORDER THE NEXT BLOCK (50 %)")
        sub(app, "capacity", "providers", "Providers")
        must_show(app, "#2345003", "small-2")
        app.screenshot(os.path.join(out, "03-capacity.png"))
        page(app, "logs", "LOADED logs")
        must_show(app, "repair_started", "s3_error")
        app.screenshot(os.path.join(out, "04-logs.png"))
        logs_sort_survives_a_refresh(app, out)
        page(app, "disks", "LOADED disks")
        must_show(app, "azlin-data1", "failed")
        app.screenshot(os.path.join(out, "05-disks.png"))
        # Locate: where the object's chunks lie, the spread, the copy
        # Locate: a row under Servers & disks, the Disks page's second sub-page
        shown = app.count("AZCTL_SECTION", re_escape("disks locate"))
        into_view(app, P + "nav-disks-locate")
        app.click(selector=P + "nav-disks-locate")
        app.until("the sub-page Locate",
                  lambda: app.count("AZCTL_SECTION", re_escape("disks locate")) > shown)
        app.frame(2)
        app.text_input(P + "locate-bucket", "d-devtest")
        app.text_input(P + "locate-key", "photos/2026/a.jpg")
        app.click(selector=P + "locate-run")
        app.until("the object located", lambda: count(app, "LOADED locate", "disks") > 0)
        app.frame(2)
        must_show(app, "12 disks", "1 datacenter", "present", "substitute")
        app.screenshot(os.path.join(out, "05b-disks-locate.png"))
        if not called(fake_log, "locate", "object", "d-devtest", "photos/2026/a.jpg"):
            raise Failure("Locate did not run `locate object d-devtest photos/2026/a.jpg`")
        page(app, "network")
        sub(app, "network", "checks", "Checks")
        app.click(selector=P + "net-run")
        app.until("the network check", lambda: count(app, "FINDINGS net", "network") > 0)
        app.frame(2)
        must_show(app, "some checks need your attention", "connection refused")
        app.screenshot(os.path.join(out, "06-network.png"))
        page(app, "selftest")
        app.click(selector=P + "selftest-run")
        app.until("the self-test", lambda: count(app, "LOADED selftest", "selftest") > 0)
        app.frame(2)
        must_show(app, "blake3 matches", "404 after delete", "passed")
        app.screenshot(os.path.join(out, "07-selftest.png"))

        # ---- 3. an error document with its hint ----
        page(app, "keys", "LOADED secrets-status", "ERROR not_configured")
        must_show(app, "8, 9, 10", "in this computer's key store")
        app.screenshot(os.path.join(out, "08-keys.png"))
        # the error document of `secrets list` shows on the Secrets repo sub-page
        sub(app, "keys", "repo", "Secrets store")
        must_show(app, "Couldn't load secrets store", "Setup needed")
        app.click_within(P + "page", "Details")
        must_show(app, "no secrets repo")
        app.screenshot(os.path.join(out, "08b-keys-repo.png"))
        # the set-up: the repository typed and used (azctl's configuration), a local one planned
        app.text_input(P + "secrets-repo", "/Users/me/azlin-secrets")
        app.click(selector=P + "secrets-repo-use")
        app.until("the repository set",
                  lambda: called(fake_log, "config", "set", "secrets.repo", "/Users/me/azlin-secrets"))
        app.click(selector=P + "secrets-repo-init")
        window = plan_window(app, "secrets init")
        app.screenshot(os.path.join(out, "08c-plan-secrets-init.png"))
        app.click_exact("Cancel", window=window)
        app.until("the decline", lambda: app.last("AZCTL_DECLINED") == "secrets init")
        cancelled(fake_log, "secrets init", "secrets", "init")
        app.log("secrets repo: set from the form, a local repo planned and cancelled")

        # ---- 4. a paid action: plan, Cancel runs nothing, Confirm runs it ----
        page(app, "capacity", "LOADED capacity")
        sub(app, "capacity", "fill", "Fill")
        app.screenshot(os.path.join(out, "03a-capacity-fill.png"))
        app.click(selector=P + "suggestion-0")
        window = plan_window(app, "block order")
        confirm_numbers_the_steps(app, window, plan_steps("block-order"))
        app.screenshot(os.path.join(out, "09-plan-block-order.png"))
        app.click_exact("Cancel", window=window)
        app.until("the decline", lambda: app.last("AZCTL_DECLINED") == "block order")
        if not called(fake_log, "block", "order", "--dry-run"):
            raise Failure("the plan did not run `block order --dry-run`")
        cancelled(fake_log, "block order", "block", "order", confirmed_later=True)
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
        sub(app, "capacity", "growth", "Growth")
        must_show(app, "Survives a lost server", "Order at a provider")
        app.screenshot(os.path.join(out, "03b-capacity-growth.png"))
        app.text_input(P + "prov-server", "2345003")
        app.text_input(P + "prov-block", "b1")
        # a dedicated server (no type to create) names its boot disk and its data disks
        app.text_input(P + "prov-boot-disk", "/dev/nvme0n1")
        app.text_input(P + "prov-data-disks", "/dev/sdb, /dev/sdc")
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
        sub(app, "keys", "keys", "Keys")
        app.click(selector=P + "rotate-master")
        window = plan_window(app, "secrets rotate")
        app.click_exact("Confirm", window=window)
        app.until("the rotation", lambda: app.last("AZCTL_ACTION") == "secrets rotate done")
        if not called(fake_log, "secrets", "rotate", "token-master", "--yes"):
            raise Failure("Confirm did not run `secrets rotate token-master --yes`")

        page(app, "customers", "LOADED reports")
        must_show(app, "abc123", "Spam download page")
        app.click(text="#1", every_dom=True)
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
        sub(app, "keys", "keys", "Keys")
        must_show(app, "03ab77e1", "refused", "Pinned in its settings", "pending")
        window = next_plan_window(app, "secrets rotate",
                                  lambda: app.click(selector=P + "admin-rotate-n1"))
        app.screenshot(os.path.join(out, "13b-plan-admin-rotate.png"))
        done_after(app, "secrets rotate", lambda: app.click_exact("Confirm", window=window))
        if not called(fake_log, "secrets", "rotate", "node-admin", "n1", "--yes"):
            raise Failure("Confirm did not run `secrets rotate node-admin n1 --yes`")
        app.log("n1's admin token: planned, confirmed")

        page(app, "customers", "LOADED reports")
        sub(app, "customers", "payments", "Payments")
        app.until("the payment events", lambda: count(app, "LOADED payments", "customers") > 0)
        app.frame(2)
        must_show(app, "chargeback", "ck_3f2a", "EUR 4.99")
        app.click_within(P + "payments-table", "#7")
        app.until("the payment event", lambda: count(app, "LOADED payment-show", "customers") > 0)
        app.frame(2)
        must_show(app, "MD0001", "unlinkable")
        app.screenshot(os.path.join(out, "13c-payment.png"))
        # the Accept button stands below the event's figures, out of the window's 900 px
        into_view(app, P + "accept-plan")
        window = next_plan_window(app, "payments accept",
                                  lambda: app.click(selector=P + "accept-plan"))
        done_after(app, "payments accept", lambda: app.click_exact("Confirm", window=window))
        if not called(fake_log, "payments", "accept", "7", "--yes"):
            raise Failure("Confirm did not run `payments accept 7 --yes`")
        app.log("payment event #7: accepted after Confirm")

        sub(app, "customers", "authority", "Authority")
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

        # ---- 5c. cash by post (Customers): a code typed, checked, activated after Confirm ----
        code = "AZC1-AAAQ-EAYE-AUDA-OCAJ-BIFQ-YDIO-B4AA-ABFE-IVKV-F3QG-5NDF-5KZK-SMTY-I"
        sub(app, "customers", "cash", "Cash by post")
        app.text_input(P + "cash-code", code)
        app.click(selector=P + "cash-check")
        app.until("the code", lambda: count(app, "LOADED cash-show", "customers") > 0)
        app.frame(2)
        must_show(app, "ck_aaaqeayeaudaocajbifqydiob4", "can be activated", "EUR 11.88")
        app.text_input(P + "cash-received", "11.88")
        window = next_plan_window(app, "payments cash activate",
                                  lambda: app.click(selector=P + "cash-activate-plan"))
        app.screenshot(os.path.join(out, "13f-plan-cash.png"))
        done_after(app, "payments cash activate",
                   lambda: app.click_exact("Confirm", window=window))
        if not called(fake_log, "payments", "cash", "activate", code, "--received", "1188",
                      "--yes"):
            raise Failure("Confirm did not run `payments cash activate <code> --received 1188 --yes`")
        app.log("cash by post: the code checked, activated after Confirm")

        # ---- 5d. a drive's ban (Customers, Incidents): planned, the plan read, Cancel runs nothing ----
        sub(app, "customers", "incidents", "Incidents")
        app.text_input(P + "drive-id", "d_7f3a")
        app.click(selector=P + "drive-show")
        app.until("the drive", lambda: count(app, "LOADED incident-drive", "customers") > 0)
        app.frame(2)
        app.text_input(P + "ban-reason", "repeated uploads of films reported as infringing")
        window = next_plan_window(app, "drives ban", lambda: app.click(selector=P + "ban-plan"))
        must_show(app, "share manifest", "presigned links")
        app.screenshot(os.path.join(out, "13g-plan-ban.png"))
        app.click_exact("Cancel", window=window)
        app.until("the decline", lambda: app.last("AZCTL_DECLINED") == "drives ban")
        banned = called(fake_log, "drives", "ban", "d_7f3a")
        if not banned or any("--yes" in c for c in banned):
            raise Failure("drives ban: expected only a plan, got %s" % banned)
        cancelled(fake_log, "drives ban d_7f3a", "drives", "ban", "d_7f3a")
        if not any("--grace" in c and "48" in c for c in banned):
            raise Failure("drives ban: the grace is not in %s" % banned)
        app.log("a drive's ban: planned with its reason and 48 h, Cancel ran nothing")
        # Images: the lines and versions with their state, Verify on the uploaded one, the
        # profiles, the key and the approvers (the GUI never holds the key)
        page(app, "images", "LOADED images", "LOADED profiles", "LOADED release-key", "LOADED approvers")
        must_show(app, "generic-x86-v1", "Checked", "t640-x86-v4-xfs12disk", "v0.6.0")
        app.screenshot(os.path.join(out, "14j-images.png"))
        app.click(selector=P + "image-verify-0")
        app.until("the verification", lambda: app.last("AZCTL_ACTION") == "image verify done")
        if not called(fake_log, "image", "verify", "generic-x86-v1", "v0.5.0"):
            raise Failure("Verify did not run `image verify generic-x86-v1 v0.5.0`")
        sub(app, "images", "profiles", "Profiles")
        must_show(app, "qemu-arm64-v80-virtio", "draft")
        sub(app, "images", "keys", "Key & approvers")
        must_show(app, "k-dev-2026", "paired phone")
        app.screenshot(os.path.join(out, "14k-images-keys.png"))
        page(app, "releases", "LOADED rollout")
        must_show(app, "v0.2.0", "pending")
        app.screenshot(os.path.join(out, "14-releases.png"))
        # ---- the Finance page (PRICES.md §33): figures, returns, a filing after Confirm ----
        page(app, "finance", "LOADED finance-summary", "LOADED finance-deadlines")
        must_show(app, "EUR 109.78", "OSS return", "EUR 10,000")
        app.screenshot(os.path.join(out, "14b-finance.png"))
        sub(app, "finance", "returns", "Returns")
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
        sub(app, "finance", "projection", "Projection")
        app.until("the projection", lambda: count(app, "LOADED finance-project", "finance") > 0)
        app.frame(2)
        must_show(app, "paddle", "Revenue against costs")
        app.screenshot(os.path.join(out, "14d-finance-projection.png"))
        app.log("finance: figures, returns, a filing after Confirm, the projection")
        # the costs and assets: the calculator's fields become `finance costs --model` flags
        sub(app, "finance", "costs", "Costs & assets")
        app.until("the cost model", lambda: count(app, "LOADED finance-model", "finance") > 0)
        app.frame(2)
        must_show(app, "Break-even", "73 paying users", "Asset register 2026")
        replace_text(app, "calc-customers", "120")
        app.click(selector=P + "fin-calc")
        app.until("the calculator's flags",
                  lambda: called(fake_log, "finance", "costs", "--model", "--customers", "120"))
        app.frame(2)
        app.screenshot(os.path.join(out, "14e-finance-costs.png"))
        # the books: the year typed, the E-Bilanz written, the close planned and declined
        sub(app, "finance", "books", "Books")
        app.until("the year-end", lambda: count(app, "LOADED finance-yearend", "finance") > 0)
        replace_text(app, "fin-books-year", "2026")
        app.click(selector=P + "fin-books-show")
        app.until("the year 2026", lambda: called(fake_log, "finance", "yearend", "--year", "2026"))
        app.frame(2)
        must_show(app, "Year-end 2026", "Nicht durch Eigenkapital gedeckter Fehlbetrag",
                  "49 (3) GmbHG", "all 14 records verify")
        app.click(selector=P + "fin-ebilanz")
        app.until("the E-Bilanz", lambda: called(fake_log, "finance", "ebilanz", "--year", "2026"))
        app.frame(2)
        must_show(app, "ebilanz-2026.xml")
        app.screenshot(os.path.join(out, "14f-finance-books.png"))
        window = next_plan_window(app, "finance yearend",
                                  lambda: app.click(selector=P + "fin-close"))
        app.click_exact("Cancel", window=window)
        app.until("the decline", lambda: app.last("AZCTL_DECLINED") == "finance yearend")
        closed = called(fake_log, "finance", "yearend", "--post")
        if not closed or any("--yes" in c for c in closed):
            raise Failure("finance yearend --post: expected only a plan, got %s" % closed)
        # abroad: the jurisdictions that matter, then one code's checklist
        sub(app, "finance", "abroad", "Abroad")
        app.until("the jurisdictions",
                  lambda: count(app, "LOADED finance-jurisdictions", "finance") > 0)
        app.frame(2)
        must_show(app, "United Kingdom", "register now", "blocked (sanctions)")
        replace_text(app, "fin-code", "gb")
        app.click(selector=P + "fin-code-show")
        app.until("GB's checklist",
                  lambda: called(fake_log, "finance", "jurisdictions", "--code", "GB"))
        app.frame(2)
        must_show(app, "GB: registration and filing", "MTD")
        app.screenshot(os.path.join(out, "14g-finance-abroad.png"))
        app.log("finance: the calculator, the books of 2026, the close declined, abroad")
        # ---- the Prices page: the ladder and its capacity, a draft's plan, Apply after Confirm,
        # the ladder function with its charts ----
        page(app, "prices", "LOADED prices-show")
        must_show(app, "Version 1 (decided)", "temporarily unavailable (full)",
                  "growth alert: add capacity")
        app.screenshot(os.path.join(out, "14h-prices.png"))
        into_view(app, P + "prices-drafts-table")
        app.click_within(P + "prices-drafts-table", "default")
        app.until("the draft's plan", lambda: count(app, "LOADED prices-plan", "prices") > 0)
        app.frame(2)
        must_show(app, "default would be signed as version 2", "dearer")
        window = next_plan_window(app, "prices apply",
                                  lambda: app.click(selector=P + "prices-apply"))
        done_after(app, "prices apply", lambda: app.click_exact("Confirm", window=window))
        if not called(fake_log, "prices", "apply", "default", "--yes"):
            raise Failure("Confirm did not run `prices apply default --yes`")
        sub(app, "prices", "compute", "Compute")
        app.until("the ladder function",
                  lambda: count(app, "LOADED prices-compute", "prices") > 0)
        app.frame(2)
        must_show(app, "Stage 0 sold out at 100 % fill", "What if: a month")
        app.screenshot(os.path.join(out, "14i-prices-compute.png"))
        # a field left empty sends no flag (the library's own value counts); a typed one is sent
        replace_text(app, "prices-floor-fill", "30")
        app.click(selector=P + "prices-compute")
        app.until("the typed field as a flag",
                  lambda: called(fake_log, "prices", "compute", "--floor-fill", "30"))
        app.log("prices: the ladder and its capacity, a draft's plan, Apply after Confirm, "
                "the ladder function with its charts")
        page(app, "settings", "LOADED dev-status")
        sub(app, "settings", "azctl", "azctl")
        # azctl's configuration; no binary to show: AzCtl links azctl
        must_show(app, "libsql://127.0.0.1:8080?tls=0")
        app.screenshot(os.path.join(out, "15-settings.png"))

        # ---- 5c. the local environment ----
        local_environment(app, fake_log, out)

        # ---- 6. a long command's Cancel; follow and Stop ----
        page(app, "network")
        sub(app, "network", "speed", "Speed")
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
        sub(app, "logs", "events", "Events")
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
        coverage(app, fake_log, out)
        alerts(app, fake_log, out)
        servers(app, fake_log, out)
        health(app, fake_log, out)
        # the Help page: Markdown rendered
        page(app, "help")
        must_show(app, "Using AzCtl", "plan, confirm, run")
        app.screenshot(os.path.join(out, "16l-help.png"))
        # Runbooks: pick one; its steps stay in a column on the next page until Close
        page(app, "runbooks")
        must_show(app, "A disk dies, or shows trouble")
        app.click(selector=P + "runbook-disk-dies")
        app.until("the runbook", lambda: app.last("AZCTL_RUNBOOK") == "disk-dies")
        app.frame(2)
        must_show(app, "0 of 5")
        app.click(selector=P + "runbook-step-0")
        app.frame(2)
        must_show(app, "1 of 5")
        app.screenshot(os.path.join(out, "16m-runbooks.png"))
        page(app, "health")
        must_show(app, "1 of 5")
        app.screenshot(os.path.join(out, "16n-runbook-column.png"))
        app.click(selector=P + "rail-close")
        app.until("the runbook closed", lambda: app.last("AZCTL_RUNBOOK") == "closed")
        page(app, "overview")
        app.must("set_mode", mode="dark")
        app.frame(3)
        app.settle(limit=4.0)  # (`wait_settled` waits for an idle scrollbar to fade out as well)
        app.screenshot(os.path.join(out, "18-dark.png"))
        # every Cancel of the run, looked at again at its end: a `--yes` that started later counts
        cancel_never_runs_yes(fake_log)
        app.log("PASS (%d azctl calls, %d cancels held)" % (len(calls(fake_log)), len(CANCELLED)))
        return True
    except Failure:
        try:  # what the window showed when it failed, next to the other pictures
            app.screenshot(os.path.join(out, "zz-failed.png"))
        except Exception:  # the app is gone
            pass
        print("---- stdout ----\n%s---- stderr ----\n%s"
              % (e2e.tail(app.out_path), e2e.tail(app.err_path)))
        raise
    finally:
        app.stop()


def real_body(args, logs, out):
    binary = find_app(args.bin)
    # AzCtl itself as azctl: no azctl binary is needed for the probe either
    probe = subprocess.run([binary, "--cli", "--json", "--env", "dev", "dev", "status"],
                           capture_output=True, text=True, timeout=60)
    try:
        status = json.loads(probe.stdout or "{}")
    except ValueError:
        status = {}
    if probe.returncode != 0 or "error" in status or status.get("contract") != 1:
        raise Failure("--real needs the local dev environment (the window's Start, or "
                      "`AzCtl --cli dev up --processes`): `AzCtl --cli --json --env dev dev "
                      "status` answered %r %r" % (probe.stdout[:300], probe.stderr[:300]))
    data_dir = os.path.join(logs, "data")
    os.makedirs(data_dir, exist_ok=True)
    app = InViewApp(TAG, binary, ["--env", "dev", "--data-dir", data_dir,
                                "--size", WINDOW_SIZE, "--mode", "light", "--language", "en"],
                  args.debug_port, logs, args.timeout)
    try:
        app.until("AZCTL_READY", lambda: app.last("AZCTL_READY") == "library")
        app.until("the overview", lambda: count(app, "LOADED status", "overview") > 0)
        must_show(app, "Block b1")
        app.screenshot(os.path.join(out, "r01-overview.png"))
        for name, markers in [
            ("connections", ["LOADED connections"]),
            # the coverage views read from the real control database too (REVIEW-AZCTL Coverage)
            ("capacity", ["LOADED capacity", "LOADED providers", "LOADED buckets"]),
            ("logs", ["LOADED logs", "LOADED audit"]),
            ("disks", ["LOADED disks"]),
            # the cluster map: an empty draft has nothing to place, so its plan is a finding
            ("servers", ["LOADED map-show", "LOADED map-progress"]),
            ("keys", ["LOADED secrets-status", "LOADED cert-status"]),
            ("customers", ["LOADED reports"]),
            ("releases", ["LOADED rollout"]),
            # the watcher's pages in the dev database (`azctl schema apply` made the alert columns)
            ("alerts", ["LOADED alerts"]),
            ("finance", ["LOADED finance-summary"]),
            # the signed ladders in the dev database (`azctl prices draft seed`, `apply`)
            ("prices", ["LOADED prices-show"]),
            ("settings", ["LOADED dev-status", "LOADED node-config"]),
        ]:
            page(app, name, *markers)
            app.screenshot(os.path.join(out, "r-%s.png" % name))
        # the Customers page's legal tabs (empty lists in dev)
        page(app, "customers", "LOADED reports")
        sub(app, "customers", "payments", "Payments")
        app.until("the payment events", lambda: count(app, "LOADED payments", "customers") > 0)
        sub(app, "customers", "authority", "Authority")
        app.until("the authority requests",
                  lambda: count(app, "LOADED authority", "customers") > 0)
        app.screenshot(os.path.join(out, "r-customers-legal.png"))
        # the Local environment page: the light, the keys; "use local" planned and declined
        app.until("the light running", lambda: light_says(app, "running"))
        app.click(selector=P + "local-light")
        app.until("the local keys", lambda: count(app, "LOADED dev-keys", "local") > 0)
        app.frame(2)
        must_show(app, "Local environment: running", "S3 endpoint")
        app.screenshot(os.path.join(out, "r-local.png"))
        # the run's AZLIN_CONFIG is its own: "use local" unless it names the local environment
        # already (then the way back); either is planned and declined
        if app.has_id("__azctl_local-page-everywhere"):
            action, button = "dev use-local", "local-page-everywhere"
        else:
            action, button = "dev use-default", "local-page-default"
        window = next_plan_window(app, action, lambda: app.click(selector=P + button))
        app.click_exact("Cancel", window=window)
        app.until("the decline of %s" % action, lambda: app.last("AZCTL_DECLINED") == action)
        # `secrets list` has no repo in dev; `block placement` answers every block's (with its
        # warnings: exit 1, a document all the same)
        allowed = ("keys not_configured",)
        errors = [e for e in app.printed("AZCTL_ERROR") if e not in allowed]
        if errors:
            raise Failure("error documents on the read pages: %s" % errors)
        page(app, "selftest")
        app.click(selector=P + "selftest-run")
        app.until("the self-test", lambda: count(app, "LOADED selftest", "selftest") > 0)
        app.screenshot(os.path.join(out, "r-selftest.png"))
        page(app, "network")
        sub(app, "network", "checks", "Checks")
        app.click(selector=P + "net-run")
        app.until("the network check",
                  lambda: count(app, "LOADED net", "network") + count(app, "FINDINGS net", "network") > 0)
        sub(app, "network", "speed", "Speed")
        replace_text(app, "speed-size", "1MB")
        replace_text(app, "speed-count", "2")
        app.click(selector=P + "speed-run")
        app.until("the speed test",
                  lambda: count(app, "LOADED speed", "network") + count(app, "FINDINGS speed", "network") > 0)
        app.screenshot(os.path.join(out, "r-network.png"))
        # a plan, never a run: declined
        page(app, "keys", "LOADED secrets-status")
        sub(app, "keys", "keys", "Keys")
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
