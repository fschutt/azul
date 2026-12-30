#!/usr/bin/env python3
"""android_tap_probe.py: popups opened by a REAL touch on the Android emulator (`adb input tap`), not by the debug server's `click` op.

The overlays scenario (apps/widgets/e2e/overlays_phone.json) opens every popup through the debug server, which synthesizes the pointer
events inside the engine. A finger takes the Android shell's touch path first (touch down / up, the tap slop, the pointer that leaves the window
once the finger is gone). This probe starts the QA variant of AzWidgets (the debug server is on, no scenario runs), finds the controls in the
engine's accessibility tree (uiautomator when the tree does not name them), brings them on the screen with real swipes and taps them with real
taps. After every tap it asks the witnesses: the engine (`list_popups` of the debug server: what the engine thinks is open, right after the tap and
3 s later) and the screen (the text of the popup in uiautomator's dump or in the engine's tree, and the device's own picture: what a person sees).
Where they disagree, the engine's log lines of the tap (`AZ_LOG=debug`: `[Android] motion`, `[transient]`) say why.

  1. the Popover (a non-modal Dialog under its button): "Open popover" opens it; a tap on the label above it (outside it) closes it; opened again,
     the system's BACK closes it;
  2. the modal Dialog with a text field: "Rename file..." opens it (its scrim covers the window); BACK closes it (a second BACK when the first one
     only took the keyboard down).

Every step says what it saw; the pictures are shots/NN-<name>.png, the uiautomator dumps ui/<name>.xml, the engine's answers popups.json, the named
nodes of its tree logs/<name>-tree.json, its log lines of each tap logs/<name>.txt; the verdicts are in steps.json. Exit 0 always: a probe's answer is a
result, not a failure of the job.

  python3 scripts/ci/android_tap_probe.py --out <dir> --apk <AzWidgets e2e apk> [--tag portrait]
"""
import argparse
import json
import sys
import time
from pathlib import Path
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parent))
import mobile_qa as q  # noqa: E402
from android_azmail import find_label, package_and_activity  # noqa: E402
from mobile_e2e import Server  # noqa: E402

PORT = 8795
POPOVER_BUTTON = ("Open popover",)
POPOVER_BODY = ("A non-modal dialog below its button.",)
POPOVER_LABEL = ("Popover (click outside, Escape or",)
RENAME_BUTTON = ("Rename file…", "Rename file...")
# The dialog's own title (the invoker's label "Rename file..." and the dialog's button "Rename" are not it).
RENAME_TITLE = ("Rename “report.pdf”", 'Rename "report.pdf"')
# What the engine's own log (logcat tag `azul`, `AZ_LOG=debug`) says about a touch and what became of the popup it opened.
ENGINE_LINES = ("[android] motion", "[transient]", "[overlay]", "[menu]", "popup", "overlay", "dismiss", "click")


def swipe_for(y, width, height):
    """The real swipe that brings a node centred at `y` (px) to the middle of the screen, or None when it is in the band a finger can tap.
    A node that is not known at all (y is None) is somewhere further down the page: a swipe forward. -> (x1, y1, x2, y2, ms) | None"""
    x = width // 2
    # The band is the lower middle of the screen: the page's own header (title, mode and theme rows) stays on top of what scrolls under it, and a
    # tap there would press the header, not the control.
    top, bottom, aim = height * 0.35, height * 0.80, height * 0.58
    if y is None:
        return (x, int(height * 0.78), x, int(height * 0.38), 700)
    if y > bottom:
        dist = min(height * 0.40, y - aim)
        return (x, int(height * 0.80), x, int(height * 0.80 - dist), 700)
    if y < top:
        dist = min(height * 0.40, aim - y)
        return (x, int(height * 0.45), x, int(height * 0.45 + dist), 700)
    return None


def popup_count(answer):
    """How many popups the engine says are open as boxes over the page (the debug server's `list_popups` answer: `shown` is `overlay`), or None when
    it did not answer. AzWidgets has a popup of its own that is open all the time (the 'Tools' panel, `shown` is `inline`): it is not what a tap opens."""
    listed = q.find_key(answer, "popups") if isinstance(answer, (dict, list)) else None
    if isinstance(listed, list):
        return sum(1 for popup in listed if isinstance(popup, dict) and popup.get("shown") == "overlay")
    n = q.find_key(answer, "popup_count") if isinstance(answer, (dict, list)) else None
    return n if isinstance(n, int) else None


def classify(now, later, on_screen):
    """What became of a popup after a real tap, from what the engine said right after it (`now`), what it said a few seconds later (`later`; counts or
    None) and whether the screen shows it (`on_screen`). Candidates of the same names as scripts/ci/mobile_e2e.py's layers key: 'open' (engine and
    screen agree, whether it was open right after the tap or opened a moment later), 'C' (open in the engine, not on the screen), 'B-late' (open at
    first, closed again), 'A/B' (never seen open: the tap did not reach the control's click, or the popup opened and closed within one pass), '?'
    (no answer)."""
    if now is None or later is None:
        return "?", "the debug server did not answer"
    if later:
        if on_screen:
            return "open", f"the engine has {later} open ({now} right after the tap) and the screen shows it"
        return "C", f"the engine has {later} open ({now} right after the tap) and the screen does not show it"
    if now:
        return "B-late", f"{now} was open right after the tap and none a few seconds later: a dismiss after the tap"
    return "A/B", "never seen open: the real tap did not reach the control's click (A), or the popup opened and closed within one pass (B)"


def has_label(xml, wanted):
    return find_label(xml, wanted) is not None


def tree_nodes(answer):
    """The nodes of the ENGINE's accessibility tree (the debug server's `get_accessibility_tree`: data.value.nodes, boxes in window physical px, the
    same px `adb input tap` takes) as (name, hidden, (x0, y0, x1, y1)). The tree is the first witness: uiautomator waits for an idle app and finds
    nothing in one that redraws all the time (scripts/ci/mobile_e2e.py asks the tree for the same reason)."""
    data = answer.get("data") if isinstance(answer, dict) else None
    value = data.get("value") if isinstance(data, dict) else None
    out = []
    for n in (value or {}).get("nodes") or []:
        box = n.get("bounds")
        if not (isinstance(box, list) and len(box) == 4):
            continue
        # A control is named by its name; the text run inside it carries the same words as its value.
        labels = []
        for key in ("name", "value"):
            label = str(n.get(key) or "")
            if label and label not in labels:
                labels.append(label)
        for label in labels or [""]:
            out.append((label, bool(n.get("hidden")), tuple(float(v) for v in box)))
    return out


def find_in_tree(nodes, wanted, window=None):
    """(label, x, y) of the first node of the engine's tree that is not hidden, has a box and is named like one of `wanted` (the exact name first, then
    a substring: the rule of find_label); the centre in device px. With `window` = (width, height) only a node whose centre is inside it counts
    (what is on the screen); without it a node scrolled out of the window counts too (where to swipe to)."""
    def usable(node):
        name, hidden, (x0, y0, x1, y1) = node
        if not name or hidden or x1 <= x0 or y1 <= y0:
            return False
        cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
        return window is None or (0 < cx < window[0] and 0 < cy < window[1])

    def centre(node):
        return node[0], int((node[2][0] + node[2][2]) / 2), int((node[2][1] + node[2][3]) / 2)

    found = [n for n in nodes if usable(n)]
    for want in wanted:
        for n in found:
            if n[0] == want:
                return centre(n)
    for want in wanted:
        for n in found:
            if want.lower() in n[0].lower():
                return centre(n)
    return None


def picture_changed(diff):
    return diff is not None and diff > q.SAME_BELOW


def shown_after(was_there, is_there, diff):
    """Does the screen show what the tap opened? The text it looks for (in the tree or the dump) is the witness when it was NOT there before the tap
    (a closed dialog's text that is there anyway proves nothing): it is there now. Else the device picture: it must differ from the one before."""
    if not was_there:
        return is_there
    return picture_changed(diff)


def gone_after(is_there, diff):
    """Does the screen show that a popup closed? Its text is gone, or (the text is there whether the popup is open or not) the picture changed."""
    return not is_there or picture_changed(diff)


def diagnosis(nodes, xml, wanted):
    """Why a control was not found, in a line: how many nodes the engine's tree has (named ones, hidden ones) and the labels of both witnesses that hold
    a word (of four letters or more) of what was looked for; case does not matter."""
    words = [w for w in wanted[0].lower().replace("…", " ").replace(".", " ").split() if len(w) >= 4] if wanted else []
    close = lambda label: any(w in label.lower() for w in words)  # noqa: E731
    named = [n for n in nodes if n[0]]
    near_tree = sorted({n[0] for n in named if close(n[0])})[:6]
    near_dump = sorted({label for label, _x, _y in q.parse_bounds(xml) if close(label)})[:6]
    return (f"tree {len(nodes)} rows, {len(named)} named, {sum(1 for n in nodes if n[1])} hidden, close to {words}: {near_tree}; "
            f"dump {len(xml)} bytes, {len(q.parse_bounds(xml))} labels, close to it: {near_dump}")


def engine_lines(log, limit=160):
    """The lines of a logcat read that are about touches and popups, newest last."""
    lines = [l for l in log.splitlines() if any(k in l.lower() for k in ENGINE_LINES)]
    return lines[-limit:]


def debug_log_lines(answer, limit=200):
    """The lines of the debug server's own log buffer (`get_logs`: data.logs = [{timestamp_us, level, category, message}]) that are about touches,
    callbacks and popups, newest last. The buffer holds every record the engine wrote at `AZ_LOG=debug`; logcat's ring buffer may drop them."""
    entries = q.find_key(answer, "logs") if isinstance(answer, (dict, list)) else None
    out = []
    for e in entries if isinstance(entries, list) else []:
        if not isinstance(e, dict):
            continue
        text = f"{e.get('level')} {e.get('category')} {e.get('message')}"
        if any(k in text.lower() for k in ENGINE_LINES) or str(e.get("category")).lower() in ("input", "callbacks"):
            out.append(f"{e.get('timestamp_us')} {text}"[:400])
    return out[-limit:]


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", required=True)
    ap.add_argument("--apk", required=True)
    ap.add_argument("--tag", default="")
    ap.add_argument("--wait", type=float, default=90.0, help="seconds to wait for the debug server after a start")
    ap.add_argument("--log", default="debug", help="the engine's log level (AZ_LOG) while the probe runs")
    ap.add_argument("--serial", default="")
    args = ap.parse_args(argv)
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    run = q.Run(args.out, "android", {"label": "tap probe"})
    pkg, act = package_and_activity(args.apk)
    pkg = pkg or "io.azlin.widgets"
    dev = q.Android(run, pkg, act, args.serial)
    srv = Server(PORT)
    steps = []
    popups_seen = {}
    logs = run.logs_dir
    ui = out / "ui"
    ui.mkdir(parents=True, exist_ok=True)
    screen = {"w": 1080, "h": 2400}
    tag = f"-{args.tag}" if args.tag else ""

    def write_steps():
        (out / "steps.json").write_text(json.dumps(steps, indent=1), encoding="utf-8")
        (out / "popups.json").write_text(json.dumps(popups_seen, indent=1), encoding="utf-8")

    def step(name, ok, note):
        steps.append({"step": name, "ok": ok, "note": note})
        print(f"[{'ok' if ok else '--'}] {name}: {note}", flush=True)

    def shot(name):
        """The device's own picture -> shots/NN-<name>.png (the emulator's raw capture, as the QA matrix takes it). -> its signature, or None."""
        try:
            sig, w, h, _fname = dev.capture(f"{name}{tag}")
        except Exception as e:  # noqa: BLE001 - a capture that fails is a note, never a crash
            step(f"picture-{name}", False, f"{type(e).__name__}: {e}"[:160])
            return None
        if w and h:
            screen["w"], screen["h"] = w, h
        return sig

    def differs(after, before):
        """How much two pictures differ (0..1), or None when one of them is missing."""
        return q.sig_diff(after, before) if after is not None and before is not None else None

    def changed(diff):
        return "the device picture was not taken" if diff is None else f"the device picture differs {diff:.3f} from the one before"

    def engine_popups(name):
        """What the engine says is open (`list_popups`), kept under `name`. -> the number of overlays, or None."""
        try:
            answer = srv.op("list_popups", timeout=15)
        except Exception as e:  # noqa: BLE001 - a debug server that does not answer is the finding
            popups_seen[name] = {"error": f"{type(e).__name__}: {e}"[:200]}
            return None
        popups_seen[name] = answer
        return popup_count(answer)

    def tree(name=None):
        """The engine's accessibility tree as (name, hidden, box) rows ([] when the server does not answer); the named ones kept in logs/<name>-tree.json."""
        try:
            nodes = tree_nodes(srv.op("get_accessibility_tree", timeout=60))
        except Exception:  # noqa: BLE001
            return []
        if name:
            named = [[n, h, list(b)] for n, h, b in nodes if n]
            (logs / f"{name}{tag}-tree.json").write_text(json.dumps(named), encoding="utf-8")
        return nodes

    def dump(name):
        """uiautomator's dump of the screen -> ui/<name>.xml; its text ('' when it could not dump: an app that redraws all the time never idles)."""
        dev.sh("uiautomator dump /sdcard/tap-probe-ui.xml", timeout=30)
        xml = dev.sh("cat /sdcard/tap-probe-ui.xml", timeout=30)
        (ui / f"{name}{tag}.xml").write_text(xml, encoding="utf-8")
        return xml

    def keep_engine_log(name):
        """The engine's lines about touches and popups since the last clear into logs/<name>.txt, the last 400 lines of the engine's log whatever
        they say into logs/<name>-raw.txt; clears the buffer."""
        log = dev.adb("logcat", "-d", "-v", "threadtime", "azul:V", "RustStdoutStderr:I", "*:S", timeout=120)
        (logs / f"{name}{tag}.txt").write_text("\n".join(engine_lines(log)) + "\n", encoding="utf-8")
        (logs / f"{name}{tag}-raw.txt").write_text("\n".join(log.splitlines()[-400:]) + "\n", encoding="utf-8")
        dev.adb("logcat", "-c")

    def debug_log(name=None):
        """The debug server's log buffer since its last read (`get_logs` empties it); the lines about touches and popups into logs/<name>-debuglog.txt."""
        try:
            lines = debug_log_lines(srv.op("get_logs", timeout=30))
        except Exception:  # noqa: BLE001 - no answer: no lines
            return []
        if name:
            (logs / f"{name}{tag}-debuglog.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
        return lines

    def present(xml, nodes, wanted):
        """Is `wanted` on the screen: in uiautomator's dump or in the engine's tree (a node of the window). -> (bool, which witnesses said so)"""
        in_dump = has_label(xml, wanted)
        in_tree = find_in_tree(nodes, wanted, (screen["w"], screen["h"])) is not None
        return in_dump or in_tree, f"dump {'yes' if in_dump else 'no'}, engine tree {'yes' if in_tree else 'no'}"

    def locate(wanted, name):
        """Where `wanted` is (label, x, y in device px): the engine's tree first (always answers), uiautomator when the tree does not name it."""
        return find_in_tree(tree(), wanted) or find_label(dump(name), wanted)

    def engine_scroll(wanted):
        """The page is moved to the control by the engine itself (the debug server's `scroll_into_view`, what the overlays scenarios do): the tap is what the
        probe tests, not how long a page takes to scroll under a finger. A phone that does not know the op is not a failure here: the swipes follow."""
        try:
            srv.op("scroll_into_view", text=wanted[0], block="center", behavior="instant", timeout=30)
        except Exception:  # noqa: BLE001
            return
        time.sleep(2.0)

    def scroll_to(wanted, name):
        """The engine's scroll first, then real swipes until a node of `wanted` is in the band a finger can tap. -> (label, x, y) | None"""
        engine_scroll(wanted)
        for turn in range(24):
            hit = locate(wanted, f"{name}-{turn}")
            move = swipe_for(hit[2] if hit else None, screen["w"], screen["h"])
            if hit and move is None:
                # The page may still be flinging after the last swipe: the control counts when it stands in the band at the same place a moment later.
                time.sleep(1.5)
                again = locate(wanted, f"{name}-{turn}-again")
                if again and abs(again[2] - hit[2]) <= 6 and abs(again[1] - hit[1]) <= 6 and swipe_for(again[2], screen["w"], screen["h"]) is None:
                    return again
                continue
            dev.swipe(*move)
            time.sleep(2.0)
        return None

    installed = dev.adb("install", "-r", "-t", str(args.apk), timeout=300)
    if "Success" not in installed:
        step("install", False, installed.strip()[-200:])
        write_steps()
        return 0
    step("install", True, f"{pkg} / {act or '?'}")

    def start(note):
        """A cold start with the debug server on and the engine's log at `--log`. -> whether the debug server answered."""
        dev.sh(f"am force-stop {pkg}")
        dev.open_debug_port(PORT)
        dev.sh(f"setprop debug.az.env 'AZ_DEBUG={PORT};AZ_LOG={args.log}'")
        dev.adb("logcat", "-c")
        dev.launch(cold=True)
        seconds, _first = srv.ready(args.wait)
        alive = dev.sh(f"pidof {pkg}").strip() != ""
        ok = seconds is not None
        step(note, ok, f"the debug server answered after {seconds:.0f} s" if ok else f"the debug server did not answer (process alive: {alive})")
        if ok:
            time.sleep(4.0)
            shot(f"{note}-page")
        return ok

    def act_and_look(name, wanted, action):
        """Does `action` (a real tap, the system's BACK) and looks: the engine right after it (a popup that opens and closes again is seen open here)
        and 3 s later, then the screen. `wanted` is the text of the popup. -> the look"""
        before = shot(f"{name}-before")
        was_there, _how = present(dump(f"{name}-before"), tree(), wanted)
        dev.adb("logcat", "-c")
        debug_log()
        action()
        now = engine_popups(f"{name}-right-after")
        time.sleep(3.0)
        later = engine_popups(name)
        diff = differs(shot(name), before)
        xml, nodes = dump(name), tree(name)
        is_there, how = present(xml, nodes, wanted)
        debug_log(name)
        keep_engine_log(name)
        return SimpleNamespace(now=now, later=later, was_there=was_there, is_there=is_there, how=how, diff=diff, xml=xml, nodes=nodes)

    def find_and_tap(button, what, wanted):
        """Real swipes until `button` can be tapped, then a real tap on it. -> (node, look) or (None, None)"""
        hit = scroll_to(button, f"find-{what}")
        if not hit:
            why = diagnosis(tree(f"find-{what}-failed"), dump(f"find-{what}-failed"), button)
            shot(f"find-{what}-failed")
            step(f"find-{what}", False, f"no {button[0]!r} named by the engine's tree or in the dump after the engine's scroll and 24 real swipes ({why})")
            return None, None
        step(f"find-{what}", True, f"{hit[0]!r} at {hit[1]},{hit[2]} (screen {screen['w']}x{screen['h']})")
        return hit, act_and_look(f"{what}-tapped", wanted, lambda: dev.tap(hit[1], hit[2]))

    def verdict(look):
        return classify(look.now, look.later, shown_after(look.was_there, look.is_there, look.diff))

    # 1. the Popover, opened by a finger
    if start("start"):
        before = engine_popups("popover-before-the-tap")
        step("nothing-is-open-at-the-start", before == 0, f"the engine says {before} overlays are open")
        hit, look = find_and_tap(POPOVER_BUTTON, "popover-button", POPOVER_BODY)
        if hit:
            code, why = verdict(look)
            known = "was NOT there before the tap" if not look.was_there else "was there before the tap too: the picture is the witness"
            step("popover-opens-on-a-real-tap", code == "open", f"{code}: {why}; {changed(look.diff)}; the popover's text {known} ({look.how})")
            if look.later:
                label = find_in_tree(look.nodes, POPOVER_LABEL, (screen["w"], screen["h"])) or find_label(look.xml, POPOVER_LABEL)
                if label:
                    outside = act_and_look("popover-tapped-outside", POPOVER_BODY, lambda: dev.tap(label[1], label[2]))
                    gone = gone_after(outside.is_there, outside.diff)
                    step("a-real-tap-outside-closes-it", outside.later == 0 and gone,
                         f"the engine says {outside.later} open ({outside.now} right after); the screen shows it {'closed' if gone else 'still open'} ({outside.how}); {changed(outside.diff)}")
                else:
                    step("a-real-tap-outside-closes-it", False, "the label above the popover is named neither by the tree nor in the dump (nothing to tap outside)")
                hit2, look2 = find_and_tap(POPOVER_BUTTON, "popover-button-again", POPOVER_BODY)
                if hit2 and look2.later:
                    back = act_and_look("popover-back", POPOVER_BODY, dev.back)
                    gone = gone_after(back.is_there, back.diff)
                    step("back-closes-the-popover", back.later == 0 and gone,
                         f"the engine says {back.later} open ({back.now} right after); the screen shows it {'closed' if gone else 'still open'} ({back.how}); {changed(back.diff)}")
    write_steps()

    # 2. the modal Dialog with a text field, opened by a finger (a fresh start: the page is where it began)
    if start("start-again"):
        hit, look = find_and_tap(RENAME_BUTTON, "rename-button", RENAME_TITLE)
        if hit:
            code, why = verdict(look)
            step("dialog-opens-on-a-real-tap", code == "open", f"{code}: {why}; {changed(look.diff)} ({look.how})")
            if look.later:
                back = act_and_look("rename-back", RENAME_TITLE, dev.back)
                remaining, note = back.later, "the first BACK closed it"
                if remaining:
                    second = act_and_look("rename-back-again", RENAME_TITLE, dev.back)
                    remaining, note = second.later, "the first BACK took the keyboard down, the second closed it"
                step("back-closes-the-dialog", remaining == 0, f"the engine says {remaining} open ({note})")
    write_steps()

    (out / "tap-probe.log").write_text(dev.adb("logcat", "-d", "-v", "threadtime", "AndroidRuntime:E", "DEBUG:I", "*:S", timeout=120), encoding="utf-8")
    dev.sh(f"am force-stop {pkg}")
    dev.sh(f"setprop debug.az.env ''; setprop {q.debug_key.PHONE_PROPERTY} ''")
    write_steps()
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
