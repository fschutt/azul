#!/usr/bin/env python3
"""android_tap_probe.py: popups opened by a REAL touch on the Android emulator (`adb input tap`), not by the debug server's `click` op.

The overlays scenario (examples/azul-widgets/e2e/overlays_phone.json) opens every popup through the debug server, which synthesizes the pointer
events inside the engine. A finger takes the Android shell's touch path first (touch down / up, the tap slop, the pointer that leaves the window
once the finger is gone). This probe starts the QA variant of AzWidgets (the debug server is on, no scenario runs), finds the controls in the screen's
accessibility dump, brings them on the screen with real swipes and taps them with real taps. After every tap it asks two witnesses: the engine
(`list_popups` of the debug server: what the engine thinks is open) and the screen (the accessibility dump and the device's own picture: what a
person sees). Where they disagree, the engine's log lines of the tap (`AZ_LOG=debug`: `[Android] motion`, `[transient]`) say why.

  1. the Popover (a non-modal Dialog under its button): "Open popover" opens it; a tap on the label above it (outside it) closes it; opened again,
     the system's BACK closes it;
  2. the modal Dialog with a text field: "Rename file..." opens it (its scrim covers the window); BACK closes it (a second BACK when the first one
     only took the keyboard down).

Every step says what it saw; the pictures are shots/NN-<name>.png, the dumps ui/<name>.xml, the debug server's answers popups.json, the engine's log
lines of each tap logs/<name>.txt; the verdicts are in steps.json. Exit 0 always: a probe's answer is a result, not a failure of the job.

  python3 scripts/ci/android_tap_probe.py --out <dir> --apk <AzWidgets e2e apk> [--tag portrait]
"""
import argparse
import json
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import mobile_qa as q  # noqa: E402
from android_azmail import dump_ui, find_label, package_and_activity  # noqa: E402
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
    A node that is not in the dump at all (y is None) is somewhere further down the page: a swipe forward. -> (x1, y1, x2, y2, ms) | None"""
    x = width // 2
    top, bottom = height * 0.14, height * 0.86
    if y is None:
        return (x, int(height * 0.78), x, int(height * 0.38), 700)
    if y > bottom:
        dist = min(height * 0.40, y - height * 0.50)
        return (x, int(height * 0.80), x, int(height * 0.80 - dist), 700)
    if y < top:
        dist = min(height * 0.40, height * 0.50 - y)
        return (x, int(height * 0.30), x, int(height * 0.30 + dist), 700)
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
    None) and whether the screen shows it (`on_screen`, the accessibility dump). Candidates of the same names as scripts/ci/mobile_e2e.py's layers key:
    'open' (engine and screen agree, whether it was open right after the tap or opened a moment later), 'C' (open in the engine, not on the screen),
    'B-late' (open at first, closed again), 'A/B' (never seen open: the tap did not reach the control's click, or the popup opened and closed within
    one pass), '?' (no answer)."""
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


def picture_changed(diff):
    return diff is not None and diff > q.SAME_BELOW


def shown_after(xml_before, xml_after, wanted, diff):
    """Does the screen show what the tap opened? The accessibility dump is the witness when the text it looks for was NOT in the dump before the tap
    (a closed dialog's text that is in the dump anyway proves nothing): the text is in it now. Else the device picture: it must differ from the one
    before the tap."""
    if not has_label(xml_before, wanted):
        return has_label(xml_after, wanted)
    return picture_changed(diff)


def gone_after(xml_after, wanted, diff):
    """Does the screen show that a popup closed? Its text is out of the dump, or (the text is in the dump whether the popup is open or not) the
    picture changed."""
    return not has_label(xml_after, wanted) or picture_changed(diff)


def engine_lines(log, limit=160):
    """The lines of a logcat read that are about touches and popups, newest last."""
    lines = [l for l in log.splitlines() if any(k in l.lower() for k in ENGINE_LINES)]
    return lines[-limit:]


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
    pkg = pkg or "com.azul.AzWidgets"
    dev = q.Android(run, pkg, act, args.serial)
    srv = Server(PORT)
    steps = []
    popups_seen = {}
    logs = run.logs_dir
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

    def engine_popups(name):
        """What the engine says is open (`list_popups`), kept under `name`. -> the count or None."""
        try:
            answer = srv.op("list_popups", timeout=15)
        except Exception as e:  # noqa: BLE001 - a debug server that does not answer is the finding
            popups_seen[name] = {"error": f"{type(e).__name__}: {e}"[:200]}
            return None
        popups_seen[name] = answer
        return popup_count(answer)

    def keep_engine_log(name):
        """The engine's lines about touches and popups since the last clear into logs/<name>.txt, the last 400 lines of the engine's log whatever
        they say into logs/<name>-raw.txt; clears the buffer."""
        log = dev.adb("logcat", "-d", "-v", "threadtime", "azul:V", "RustStdoutStderr:I", "*:S", timeout=120)
        lines = engine_lines(log)
        (logs / f"{name}{tag}.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")
        (logs / f"{name}{tag}-raw.txt").write_text("\n".join(log.splitlines()[-400:]) + "\n", encoding="utf-8")
        dev.adb("logcat", "-c")
        return lines

    def scroll_to(wanted, name):
        """Real swipes, and a dump after each, until a node of `wanted` is in the band a finger can tap. -> (label, x, y) | None"""
        for turn in range(24):
            xml = dump_ui(dev, out, f"{name}-{turn}{tag}")
            hit = find_label(xml, wanted)
            move = swipe_for(hit[2] if hit else None, screen["w"], screen["h"])
            if hit and move is None:
                return hit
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
        dev.adb("forward", f"tcp:{PORT}", f"tcp:{PORT}")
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

    def tap_and_look(name, hit):
        """A real tap at the node `hit`; what the engine says right after it (a popup that opens and closes again is seen open here) and 3 s later,
        then what the screen shows. -> (engine count right after, engine count later, dump before, dump after, how much the device picture changed)"""
        before = shot(f"{name}-before")
        xml_before = dump_ui(dev, out, f"{name}-before{tag}")
        dev.adb("logcat", "-c")
        dev.tap(hit[1], hit[2])
        now = engine_popups(f"{name}-right-after")
        time.sleep(3.0)
        later = engine_popups(name)
        diff = differs(shot(name), before)
        xml = dump_ui(dev, out, f"{name}{tag}")
        keep_engine_log(name)
        return now, later, xml_before, xml, diff

    def changed(diff):
        return "the device picture was not taken" if diff is None else f"the device picture differs {diff:.3f} from the one before the tap"

    def find_and_tap(button, what):
        """Real swipes until `button` can be tapped, then a real tap on it. -> (node, count right after, count later, dump before, dump after, picture
        change) or six Nones"""
        hit = scroll_to(button, f"find-{what}")
        if not hit:
            step(f"find-{what}", False, f"no {button[0]!r} in the dump after 24 real swipes")
            return None, None, None, None, None, None
        step(f"find-{what}", True, f"{hit[0]!r} at {hit[1]},{hit[2]} (screen {screen['w']}x{screen['h']})")
        now, later, xml_before, xml, diff = tap_and_look(f"{what}-tapped", hit)
        return hit, now, later, xml_before, xml, diff

    # 1. the Popover, opened by a finger
    if start("start"):
        before = engine_popups("popover-before-the-tap")
        step("nothing-is-open-at-the-start", before == 0, f"the engine says {before} overlays are open")
        hit, now, later, xml0, xml, diff = find_and_tap(POPOVER_BUTTON, "popover-button")
        if hit:
            code, why = classify(now, later, shown_after(xml0, xml, POPOVER_BODY, diff))
            witness = "the popover's text was not in the dump before the tap" if not has_label(xml0, POPOVER_BODY) else "the popover's text is in the dump when it is closed too: the picture is the witness"
            step("popover-opens-on-a-real-tap", code == "open", f"{code}: {why}; {changed(diff)}; {witness}")
            if later:
                label = find_label(xml, POPOVER_LABEL)
                if label:
                    now2, later2, _xml0, xml2, diff2 = tap_and_look("popover-tapped-outside", label)
                    gone = gone_after(xml2, POPOVER_BODY, diff2)
                    step("a-real-tap-outside-closes-it", later2 == 0 and gone, f"the engine says {later2} open ({now2} right after); the screen shows it {'closed' if gone else 'still open'}; {changed(diff2)}")
                else:
                    step("a-real-tap-outside-closes-it", False, "the label above the popover is not in the dump (nothing to tap outside)")
                hit2, _now3, later3, _xml30, xml3, _diff3 = find_and_tap(POPOVER_BUTTON, "popover-button-again")
                if hit2 and later3:
                    before_back = shot("popover-before-back")
                    dev.adb("logcat", "-c")
                    dev.back()
                    time.sleep(3.0)
                    count4 = engine_popups("popover-after-back")
                    diff4 = differs(shot("popover-after-back"), before_back)
                    gone = gone_after(dump_ui(dev, out, f"popover-after-back{tag}"), POPOVER_BODY, diff4)
                    keep_engine_log("popover-after-back")
                    step("back-closes-the-popover", count4 == 0 and gone, f"the engine says {count4} open; the screen shows it {'closed' if gone else 'still open'}; {changed(diff4)}")
    write_steps()

    # 2. the modal Dialog with a text field, opened by a finger (a fresh start: the page is where it began)
    if start("start-again"):
        hit, now, later, xml0, xml, diff = find_and_tap(RENAME_BUTTON, "rename-button")
        if hit:
            code, why = classify(now, later, shown_after(xml0, xml, RENAME_TITLE, diff))
            step("dialog-opens-on-a-real-tap", code == "open", f"{code}: {why}; {changed(diff)}")
            if later:
                dev.adb("logcat", "-c")
                dev.back()
                time.sleep(3.0)
                remaining = engine_popups("rename-after-back-1")
                note = "the first BACK closed it"
                if remaining:
                    dev.back()
                    time.sleep(3.0)
                    remaining = engine_popups("rename-after-back-2")
                    note = "the first BACK took the keyboard down, the second closed it"
                shot("rename-after-back")
                keep_engine_log("rename-after-back")
                step("back-closes-the-dialog", remaining == 0, f"the engine says {remaining} open ({note})")
    write_steps()

    (out / "tap-probe.log").write_text(dev.adb("logcat", "-d", "-v", "threadtime", "AndroidRuntime:E", "DEBUG:I", "*:S", timeout=120), encoding="utf-8")
    dev.sh(f"am force-stop {pkg}")
    dev.sh("setprop debug.az.env ''")
    write_steps()
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
