#!/usr/bin/env python3
"""AzNotes end to end over the debug server (headless).

    1. starts AzNotes on an empty, temporary data folder (--data-dir, azul-appkit's switch) and checks the empty state;
    2. checks the window has no title row (the tab strip is the title bar) and the editor no title
       or tag field; creates a page (Ctrl/Cmd+N) and types it: its
       first line is its title, then the body WITH MARKDOWN SHORTCUTS - "# " (heading), "- "
       (bullets), Enter on an empty item (out of the list), "[ ] " (a check item) - and an inline
       "#errands" (its tag); the sidebar's pages name it by its first line; then a paragraph in Arabic,
       which must stand at the note's right edge (the Latin one above it at the left); pins it;
    3. waits for the autosave and reads the note's FILE back from disk:
       notes/Notes/<id>.md with its front matter (title, tags, pinned) and Markdown body;
    4. searches the list ("bakery" finds the note, "bakeryzz" finds nothing);
    5. opens the command palette (Ctrl+K) and closes it (Escape); runs "Export as PDF" from it
       (save_bytes mocked) and checks the app reports the bytes;
    6. closes the window (pending saves first), starts AzNotes again on the same folder and
       checks the note, its heading and its tag are read back from the file;
    7. takes screenshots in flat and flora, light and dark (each settled and contrast-checked),
       and of the settings screen (Ctrl+,).

The window is azul's app frame (the sidebar holds the tree, the search field and the pages; the ribbon's File tab is the
location): the commands the old window had as toolbar buttons are keys and palette commands here, which is how this script
runs them. The scenario files of the window itself are examples/azul-notes/e2e/*.json (scripts/ci/wp_b_gate.sh).

Usage (from the azul repository, after building libazul with the debug server and AzNotes):

    python3 scripts/aznotes_e2e.py [--bin target/release/AzNotes] [--debug-port 8773]
        [--timeout 180] [--out <dir>] [--keep]

`AZNOTES_BIN` also names the binary. Run it through the capped runner on a small machine.
Never run while an app is running on the same port.
"""

import argparse
import base64
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

# The user's shared Azlin config (~/.azlin/config.json) stays out of the test: the app
# reads and writes one of its own (scripts/azlin_e2e.py does the same for the others).
if not os.environ.get("AZLIN_CONFIG"):
    os.environ["AZLIN_CONFIG"] = os.path.join(
        tempfile.mkdtemp(prefix="azlin-e2e-config-"), "config.json")

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import azlin_e2e  # noqa: E402  (contrast_findings, settle_animations)


def log(line):
    print("[aznotes] %s" % line, flush=True)


class Failure(Exception):
    pass


def repo_roots():
    repo = os.path.abspath(os.path.join(HERE, ".."))
    roots = [repo]
    try:
        common = subprocess.run(
            ["git", "-C", repo, "rev-parse", "--path-format=absolute", "--git-common-dir"],
            check=True, capture_output=True, text=True,
        ).stdout.strip()
        main = os.path.dirname(common)
        if main and main not in roots:
            roots.append(main)
    except (OSError, subprocess.CalledProcessError):
        pass
    return roots


def find_binary(explicit):
    candidates = []
    if explicit:
        candidates.append(explicit)
    if os.environ.get("AZNOTES_BIN"):
        candidates.append(os.environ["AZNOTES_BIN"])
    for root in repo_roots():
        for sub in ("release", "debug", "consumer/release", "consumer/debug"):
            candidates.append(os.path.join(root, "target", sub, "AzNotes"))
    for c in candidates:
        if c and os.path.isfile(c) and os.access(c, os.X_OK):
            return c
    raise Failure("no AzNotes binary; pass --bin or set AZNOTES_BIN (tried %s)" % candidates)


def strings(value):
    if isinstance(value, str):
        yield value
    elif isinstance(value, list):
        for v in value:
            yield from strings(v)
    elif isinstance(value, dict):
        for v in value.values():
            yield from strings(v)


def dicts(value):
    if isinstance(value, dict):
        yield value
        for v in value.values():
            yield from dicts(v)
    elif isinstance(value, list):
        for v in value:
            yield from dicts(v)


def tail(path, lines=40):
    try:
        with open(path, "r", encoding="utf-8", errors="replace") as f:
            return "".join(f.readlines()[-lines:])
    except OSError:
        return "(no output)"


class App:
    """AzNotes under its debug server, on the notes folder `data`."""

    def __init__(self, binary, port, data, logs, deadline, run):
        self.port = port
        self.deadline = deadline
        self.out_path = os.path.join(logs, "aznotes-%d.stdout" % run)
        self.err_path = os.path.join(logs, "aznotes-%d.stderr" % run)
        env = dict(os.environ)
        env.update({"AZ_BACKEND": "headless", "AZ_DEBUG": str(port)})
        self.process = subprocess.Popen(
            [binary, "--data-dir", data, "--size", "1200x760", "--language", "en"], env=env, stdin=subprocess.DEVNULL,
            stdout=open(self.out_path, "wb"), stderr=open(self.err_path, "wb"),
        )

    def stop(self):
        if self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.process.kill()

    def op(self, op, **params):
        body = {"op": op}
        body.update(params)
        request = urllib.request.Request(
            "http://127.0.0.1:%d/" % self.port,
            data=json.dumps(body).encode("utf-8"), method="POST",
        )
        with urllib.request.urlopen(request, timeout=15) as response:
            return json.loads(response.read().decode("utf-8") or "{}")

    def must(self, op, **params):
        answer = self.op(op, **params)
        if isinstance(answer, dict) and answer.get("status") == "error":
            raise Failure("%s %s failed: %s" % (op, json.dumps(params), json.dumps(answer)[:300]))
        return answer

    def value(self, op, **params):
        answer = self.must(op, **params)
        data = answer.get("data") if isinstance(answer, dict) else None
        if isinstance(data, dict) and "value" in data:
            return data["value"]
        return data if data is not None else answer

    def frame(self, n=1):
        for _ in range(n):
            self.must("wait_frame")

    def texts(self):
        return list(strings(self.op("get_node_hierarchy")))

    def shows(self, text):
        return any(text in t for t in self.texts())

    def has_id(self, name):
        """Whether a node of the window has the id `name` (without the '#')."""
        return any(d.get("id") == name for d in dicts(self.op("get_node_hierarchy")))

    def classes(self):
        out = set()
        for d in dicts(self.op("get_node_hierarchy")):
            for c in d.get("classes") or []:
                out.add(c)
        return out

    def printed(self, key, pattern=r".+"):
        try:
            with open(self.out_path, "r", encoding="utf-8", errors="replace") as f:
                text = f.read()
        except OSError:
            return []
        return re.findall(r"^%s (%s)$" % (re.escape(key), pattern), text, re.M)

    def until(self, what, check, interval=0.25):
        last = None
        while time.time() < self.deadline:
            if self.process.poll() is not None:
                raise Failure("AzNotes exited (%s) while waiting for %s" % (self.process.returncode, what))
            try:
                value = check()
                if value:
                    return value
            except (OSError, ValueError, urllib.error.URLError) as e:
                last = e
            time.sleep(interval)
        raise Failure("timed out waiting for %s%s" % (what, " (last error: %s)" % last if last else ""))

    def key(self, key, shift=False, ctrl=False, meta=False, primary=False):
        # `primary`: the platform's shortcut modifier, as the apps read it
        # (KeyModifiers::primary_down) - Cmd on macOS, Ctrl elsewhere.
        if primary:
            if sys.platform == "darwin":
                meta = True
            else:
                ctrl = True
        mods = {"shift": shift, "ctrl": ctrl, "alt": False, "meta": meta}
        self.must("key_down", key=key, modifiers=mods)
        # A tap of the chord: the key and its modifiers come up together. An op's `modifiers`
        # are the whole modifier state at its key (layout/src/e2e/full.rs), so a key_up with
        # the chord's modifiers left them held - every later click a Cmd / Shift + click
        # (the shared driver's rule, scripts/azlin_e2e.py).
        self.must("key_up", key=key, modifiers={"shift": False, "ctrl": False, "alt": False,
                                                "meta": False})
        self.frame(2)

    def type(self, text):
        self.must("text_input", text=text)
        self.frame(2)

    def click(self, selector):
        self.must("click", selector=selector)
        self.frame(2)

    def type_into(self, selector, text):
        """Types into a text field (AzMail's / AzCalendar's way: focus the field's root by
        its id, let a redraw settle, focus again, then type)."""
        self.must("focus_node", selector=selector)
        self.frame(1)
        time.sleep(0.2)
        self.must("focus_node", selector=selector)
        self.frame(1)
        self.type(text)

    def screenshot(self, path):
        value = self.value("take_screenshot")
        data = value.get("data") if isinstance(value, dict) else None
        if not isinstance(data, str) or "base64," not in data:
            raise Failure("take_screenshot returned no PNG: %s" % json.dumps(value)[:200])
        with open(path, "wb") as f:
            f.write(base64.b64decode(data.split("base64,", 1)[1]))
        log("screenshot %s (%d bytes)" % (path, os.path.getsize(path)))


def read_note(data, notebook, note_id):
    path = os.path.join(data, "notes", notebook, "%s.md" % note_id)
    try:
        with open(path, "r", encoding="utf-8") as f:
            return f.read()
    except OSError:
        return ""


def expect_in(text, needles, what):
    missing = [n for n in needles if n not in text]
    if missing:
        raise Failure("%s lacks %s:\n%s" % (what, missing, text))


def first_session(app, data, out):
    app.until("the empty library to load", lambda: app.printed("AZNOTES_LOADED", r"\d+"))
    app.must("resize", width=1200, height=760)
    app.frame(2)
    if not app.shows("No pages"):
        raise Failure("an empty folder shows no 'No pages' in the sidebar")
    if not app.shows("No page open"):
        raise Failure("an empty folder shows no 'No page open' empty state in the main view")
    log("empty state shown")
    if "__azul-native-titlebar" in app.classes():
        raise Failure("the window still draws a title row above its panes")
    app.key("n", primary=True)  # New page
    note_id = app.until("the new note", lambda: (app.printed("AZNOTES_NEW", r"[0-9a-f-]+") or [None])[-1])
    app.until("the new note to open", lambda: note_id in app.printed("AZNOTES_OPEN", r"[0-9a-f-]+"))
    log("new note %s" % note_id)
    for field in ("#__aznotes_note-title", "#__aznotes_tag-input"):
        if app.has_id(field[1:]):
            raise Failure("the editor still has a separate field %s: the first line is the title, "
                          "#tags are written into the text" % field)

    # The text: its first line is the title, then the body with Markdown shortcuts and a tag.
    app.must("focus_node", selector="#__aznotes_note-body")
    app.frame(2)
    app.click("#__aznotes_note-body-0")  # the caret into the note's first (empty) block (`<host id>-<index>`; every id carries the app's prefix `__aznotes_`)
    app.type("Shopping list")
    app.key("return")
    app.type("# ")
    app.type("Groceries")
    app.key("return")
    app.type("- ")
    app.type("milk")
    app.key("return")
    app.type("eggs")
    app.key("return")
    app.key("return")  # an empty item leaves the list
    app.type("[ ] ")
    app.type("call the bakery")
    app.key("return")
    app.key("return")  # out of the checklist
    app.type("for the weekend #errands")
    app.until("the tags section in the sidebar", lambda: app.shows("Tags"))
    app.until("the sidebar's pages name the page by its first line", lambda: app.shows("Shopping list"))
    arabic_reads_from_the_right(app, out)

    # The pin.
    app.key("p", primary=True, shift=True)  # Pin
    log("typed, tagged, pinned")

    # The autosave writes the file.
    def saved():
        text = read_note(data, "Notes", note_id)
        return text if "call the bakery" in text and "pinned: true" in text else None

    text = app.until("the note's file on disk", saved)
    expect_in(
        text,
        ["title: Shopping list", "tags: [errands]", "pinned: true", "\nShopping list\n", "# Groceries",
         "- milk", "- eggs", "- [ ] call the bakery", "#errands"],
        "notes/Notes/%s.md" % note_id,
    )
    log("file on disk:\n%s" % text)

    # Search as you type.
    app.click("#__aznotes_search")
    app.type("bakery")
    app.frame(2)
    if app.shows("No pages"):
        raise Failure("searching 'bakery' finds nothing")
    app.type("zz")
    app.until("the search to find nothing", lambda: app.shows("No pages"))
    log("search finds and filters")

    # The command palette.
    app.key("k", primary=True)
    app.until("the command palette", lambda: "__azul-native-command-palette-panel" in app.classes())
    app.screenshot(os.path.join(out, "palette.png"))
    app.key("escape")
    app.until("the palette to close", lambda: "__azul-native-command-palette-panel" not in app.classes())

    # Export as PDF, run from the palette (the save dialog answers yes).
    app.must("mock", set={"save_bytes": {"accept": True}})
    before = len(app.printed("AZNOTES_EXPORTED", r"pdf \d+"))
    app.key("k", primary=True)
    app.until("the command palette again", lambda: "__azul-native-command-palette-panel" in app.classes())
    app.type("Export as PDF")
    app.key("return")
    app.until("the PDF export", lambda: len(app.printed("AZNOTES_EXPORTED", r"pdf \d+")) > before)
    log("exported %s" % app.printed("AZNOTES_EXPORTED", r"pdf \d+")[-1])

    # Looks: flat / flora x light / dark.
    looks(app, out)
    app.key(",", primary=True)  # Settings
    # azul-appkit's settings page: AzNotes' categories, then the kit's.
    app.until("the settings", lambda: app.shows("General") and app.shows("Text size"))
    app.screenshot(os.path.join(out, "settings.png"))
    app.key("escape")
    return note_id


# "Hello, world" in Arabic: a paragraph in a right-to-left script.
ARABIC = "\u0645\u0631\u062d\u0628\u0627 \u0628\u0627\u0644\u0639\u0627\u0644\u0645"


def ink_columns(path, rect, scale):
    """The leftmost and rightmost pixel columns (logical px) of the screenshot at `path` inside
    the logical `rect` that differ clearly from the rect's most common colour (its paper), or
    None when nothing is drawn there."""
    _, _, rows = azlin_e2e.read_png(path)
    x0, y0 = int(rect["x"] * scale), int(rect["y"] * scale)
    x1, y1 = int((rect["x"] + rect["width"]) * scale), int((rect["y"] + rect["height"]) * scale)
    counts = {}
    for y in range(max(y0, 0), min(y1, len(rows))):
        for x in range(max(x0, 0), min(x1, len(rows[y]))):
            counts[rows[y][x][:3]] = counts.get(rows[y][x][:3], 0) + 1
    if not counts:
        return None
    paper = max(counts, key=counts.get)
    columns = [x for y in range(max(y0, 0), min(y1, len(rows)))
               for x in range(max(x0, 0), min(x1, len(rows[y])))
               if sum(abs(a - b) for a, b in zip(rows[y][x][:3], paper)) > 150]
    if not columns:
        return None
    return min(columns) / scale, max(columns) / scale


def arabic_reads_from_the_right(app, out):
    """A paragraph typed in Arabic stands at the note's right edge on its own (its direction
    comes from its first strong letter, as `dir=auto` does in a browser), while the Latin
    paragraph above it stays at the left edge."""
    app.key("return")
    app.type(ARABIC)
    app.frame(3)
    nodes = list(dicts(app.op("get_node_hierarchy")))
    by_index = {d.get("index"): d for d in nodes}

    def block_of(text):
        # The editor's blocks are `<host id>-<index>`; the list's preview shows the same words.
        for d in nodes:
            if text in (d.get("text") or ""):
                block = by_index.get(d.get("parent"))
                if (block and block.get("rect")
                        and (block.get("id") or "").startswith("__aznotes_note-body-")):
                    return block["rect"]
        raise Failure("no block of the note holds %r" % text)

    arabic, latin = block_of(ARABIC), block_of("for the weekend")
    path = os.path.join(out, "arabic.png")
    app.screenshot(path)
    width = azlin_e2e.read_png(path)[0]
    scale = width / 1200.0
    found = []
    for name, rect, side in (("Arabic", arabic, "right"), ("Latin", latin, "left")):
        ink = ink_columns(path, rect, scale)
        if ink is None:
            found.append("the %s paragraph draws nothing in its block %s" % (name, rect))
            continue
        left, right = ink
        if side == "right" and (rect["x"] + rect["width"] - right > 24 or left < rect["x"] + rect["width"] / 2):
            found.append("the Arabic paragraph's ink spans x %.0f..%.0f in its block x %.0f..%.0f: "
                         "it does not stand at the right edge"
                         % (left, right, rect["x"], rect["x"] + rect["width"]))
        if side == "left" and left - rect["x"] > 24:
            found.append("the Latin paragraph's ink starts at x %.0f, %.0f px into its block"
                         % (left, left - rect["x"]))
    if found:
        raise Failure("; ".join(found) + " (screenshot %s)" % path)
    log("the Arabic paragraph stands at the right edge, the Latin one at the left")


def looks(app, out):
    """The open note in flat and flora, each light and dark: the theme and the mode set
    explicitly (the first shot used to be whatever mode the machine was in), the switch's
    fades settled (flora's faces fade over --fl-dur), a screenshot each
    (flat-light.png ... flora-dark.png) and every text checked to read at 2:1 or better
    against what is painted under it (scripts/azlin_e2e.py contrast_findings, AzCalendar's
    check). Ends in flat light."""
    findings = []
    for theme in ("flat", "flora"):
        for mode in ("light", "dark"):
            app.must("set_theme", theme=theme)
            app.must("set_mode", mode=mode)
            app.frame(3)
            azlin_e2e.settle_animations(lambda: app.value("get_animations"), lambda: app.frame(1))
            app.frame(2)
            items = (app.value("get_display_list") or {}).get("items", [])
            base = (255.0, 255.0, 255.0) if mode == "light" else (30.0, 30.0, 30.0)
            for f in azlin_e2e.contrast_findings(items, base):
                findings.append("%s/%s: %s" % (theme, mode, f))
            app.screenshot(os.path.join(out, "%s-%s.png" % (theme, mode)))
    app.must("set_theme", theme="flat")
    app.must("set_mode", mode="light")
    app.frame(3)
    if findings:
        raise Failure("%d text(s) under 2:1 (screenshots in %s):\n  %s"
                      % (len(findings), out, "\n  ".join(findings[:40])))
    log("every text reads at 2:1 or better in flat / flora x light / dark")


def second_session(app, note_id):
    app.until("the library to load again", lambda: app.printed("AZNOTES_LOADED", r"\d+"))
    loaded = int(app.printed("AZNOTES_LOADED", r"\d+")[-1])
    if loaded != 1:
        raise Failure("the second start read %d notes, not 1" % loaded)
    app.frame(2)
    for text in ("Shopping list", "Groceries", "#errands", "call the bakery"):
        app.until("'%s' after the restart" % text, lambda t=text: app.shows(t))
    if note_id not in app.printed("AZNOTES_OPEN", r"[0-9a-f-]+"):
        raise Failure("the note was not opened after the restart")
    log("the restart reads the note back from its file")


def run(args, logs, out, data):
    binary = find_binary(args.bin)
    deadline = time.time() + args.timeout
    app = App(binary, args.debug_port, data, logs, deadline, 1)
    try:
        note_id = first_session(app, data, out)
        # Close: pending saves run first, then the window closes.
        app.op("close")
        end = time.time() + 20
        while app.process.poll() is None and time.time() < end:
            time.sleep(0.25)
        if app.process.poll() is None:
            log("the window did not close by itself; stopping it")
    except Failure as e:
        log("FAIL: %s" % e)
        print("---- stdout ----\n%s---- stderr ----\n%s" % (tail(app.out_path), tail(app.err_path)))
        raise
    finally:
        app.stop()

    app = App(binary, args.debug_port, data, logs, deadline, 2)
    try:
        second_session(app, note_id)
        app.screenshot(os.path.join(out, "restart.png"))
        log("PASS: screenshots in %s" % out)
        return True
    except Failure as e:
        log("FAIL: %s" % e)
        print("---- stdout ----\n%s---- stderr ----\n%s" % (tail(app.out_path), tail(app.err_path)))
        raise
    finally:
        app.stop()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--bin")
    parser.add_argument("--debug-port", type=int, default=8773)
    parser.add_argument("--timeout", type=int, default=180)
    parser.add_argument("--out")
    parser.add_argument("--keep", action="store_true", help="keep the notes folder and the logs")
    args = parser.parse_args()
    logs = tempfile.mkdtemp(prefix="aznotes-e2e-")
    data = os.path.join(logs, "data")
    os.makedirs(data, exist_ok=True)
    out = args.out or os.path.join(logs, "screenshots")
    os.makedirs(out, exist_ok=True)
    passed = False
    try:
        passed = run(args, logs, out, data)
    except Failure:
        passed = False
    finally:
        log("logs, notes folder and screenshots in %s" % logs)
        if passed and not args.keep and not args.out:
            shutil.rmtree(data, ignore_errors=True)
    sys.exit(0 if passed else 1)


if __name__ == "__main__":
    main()
