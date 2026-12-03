#!/usr/bin/env python3
"""keyboard_lab.py: what a person sees when the soft keyboard comes up over a text field in the LOWER half of a scrolling page (ledger: the
keyboard job of WP-S, engine ledger E13).

    keyboard_lab.py --out DIR --apk PATH [--label "Full name"] [--serial S]

It drives an emulator that is already booted (scripts/ci/android_keyboard_lab.sh builds the app and boots it): the app is started cold, the page is
scrolled with a real swipe until the text field named `--label` stands in the lower part of the screen, a real tap raises the keyboard, and the
picture and the numbers say whether the field is still above it:

    01-field-low        the field low on the screen, no keyboard
    02-keyboard-up      after a real tap: the keyboard, and where the page put the field
    03-keyboard-down    BACK: the keyboard gone

The verdict is the field's bottom edge (the engine's accessibility tree through uiautomator) against the keyboard's top edge (the window system's own
IME inset, `dumpsys window`), in screen px; the engine's own `[Android] insets ... ime=N` lines say whether the keyboard reached it at all. The
analysis functions are pure (tests: scripts/ci/test_keyboard_lab.py).
"""
import argparse
import json
import re
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import flicker_audit as fa  # noqa: E402
import mobile_qa as q  # noqa: E402

LOW_FROM = 0.74          # the field's centre is "low" from this share of the screen's height down ...
LOW_TO = 0.90            # ... to this one: under the keyboard of a phone (the keyboard is about 36 % of the screen), above the bar at the bottom
BAND = 0.5 * (LOW_FROM + LOW_TO)
SCROLL_TRIES = 80        # the widgets showcase is about 25 screens long and its form is the second to last section
# Where a hunting swipe starts (share of the width, share of the height); it goes up by HUNT_SPAN of the height. The next place is taken when a
# swipe moved nothing (a widget under the finger took it: a slider, a text area, the margin of a page that is no scroller there).
HUNT_STARTS = ((0.50, 0.78), (0.30, 0.70), (0.72, 0.74), (0.96, 0.78), (0.04, 0.78))
HUNT_SPAN = 0.52         # about half a screen, so no part of the page is skipped
SWIPE_MS = 450           # QA's swipes are 350 ms: a finger, not a drag-and-hold


def node_attrs(xml_text):
    """The attributes of every node of a `uiautomator dump`, with its box as `box` (left, top, right, bottom) when it has one."""
    nodes = []
    for m in re.finditer(r"<node\b([^>]*)>", xml_text):
        attrs = dict(re.findall(r'([\w-]+)="([^"]*)"', m.group(1)))
        b = re.match(r"\[(-?\d+),(-?\d+)\]\[(-?\d+),(-?\d+)\]", attrs.get("bounds", ""))
        attrs["box"] = tuple(int(v) for v in b.groups()) if b else None
        nodes.append(attrs)
    return nodes


def field_box(xml_text, label):
    """The box (left, top, right, bottom) of the text FIELD named `label`: the editable node (`EditText`) first, then a focusable one, then the first node
    of that name with a box; None when there is none. A field and the label above it carry the same name in the showcase, and a tap on a label focuses
    nothing."""
    found = []
    for order, n in enumerate(node_attrs(xml_text)):
        if label not in (n.get("content-desc"), n.get("text")) or not n["box"]:
            continue
        left, top, right, bottom = n["box"]
        if right <= left or bottom <= top:
            continue
        rank = 0 if n.get("class", "").endswith("EditText") else 1 if n.get("focusable") == "true" else 2
        found.append((rank, order, n["box"]))
    return min(found)[2] if found else None


def centre(box):
    return ((box[0] + box[2]) // 2, (box[1] + box[3]) // 2)


def page_signature(xml_text):
    """What the screen shows, as a hash of the names and boxes of the nodes of a `uiautomator dump`: the same before and after a swipe means the page did
    not move."""
    return hash(tuple((n.get("content-desc") or n.get("text") or "", n["box"]) for n in node_attrs(xml_text) if n["box"]))


def ime_frame(dumpsys_text):
    """The keyboard's box (left, top, right, bottom) in screen px from the window system's IME inset source (`InsetsSource type=ime frame=[0,1360][1080,2400]
    visible=true`, API 30+); None while there is none or it is not visible."""
    best = None
    for line in dumpsys_text.splitlines():
        if not re.search(r"type=ime\b|ITYPE_IME", line):
            continue
        f = re.search(r"frame=\[(\d+),(\d+)\]\[(\d+),(\d+)\]", line)
        visible = re.search(r"\b(?:visible|mVisible)=(true|false)", line)
        if f and visible and visible.group(1) == "true":
            box = tuple(int(v) for v in f.groups())
            if box[3] > box[1] and (best is None or box[1] < best[1]):
                best = box
    return best


def ime_values(log_text):
    """The keyboard heights (physical px) the engine logged, in order: the `ime=N` of its `[Android] insets ...` lines."""
    return [int(m.group(1)) for m in re.finditer(r"\[Android\] insets [^\n]*? ime=(\d+)", log_text)]


def keyboard_from_engine(heard, dims):
    """The keyboard's box (left, top, right, bottom) from the engine's own last non-zero `ime=` value (physical px, the keyboard's height from the bottom edge of
    a screen `dims` = (width, height) px), for the day the window system's dump has no frame line; None while the engine heard no keyboard."""
    width, height = dims
    up = [v for v in heard if v > 0]
    if not up or not width or not height:
        return None
    return (0, height - up[-1], width, height)


def swipe_for(cy, height, band=BAND):
    """The finger's vertical travel that puts a field whose centre is at `cy` at `band` of the screen: positive moves the page down (the field goes lower), the finger
    going down. 0 when the field is in the low band already."""
    if LOW_FROM * height <= cy <= LOW_TO * height:
        return 0
    return int(round(band * height - cy))


def verdict(field_box_after, keyboard_box, tolerance=2):
    """(ok, text): the field's bottom edge is not below the keyboard's top edge (screen px)."""
    if keyboard_box is None:
        return False, "the window system reports no keyboard"
    if field_box_after is None:
        return False, "the field is not on the screen any more (the accessibility tree shows no box for it)"
    bottom, top = field_box_after[3], keyboard_box[1]
    if bottom <= top + tolerance:
        return True, f"the field ends at y = {bottom}, the keyboard starts at y = {top}"
    return False, f"the field ends at y = {bottom}, UNDER the keyboard that starts at y = {top} ({bottom - top} px of it covered)"


class Lab:
    def __init__(self, dev, label):
        self.dev, self.label = dev, label
        self.hunt = []          # one record per round of the hunt for the field, for the report
        self.last_xml = ""

    def dump(self):
        self.dev.sh("uiautomator dump /sdcard/kbd-ui.xml", timeout=40)
        self.last_xml = self.dev.sh("cat /sdcard/kbd-ui.xml")
        return self.last_xml

    def field(self):
        return field_box(self.dump(), self.label)

    def put_field_low(self):
        """Scroll with real swipes until the field is in the low band of the screen. -> (box, how many rounds) or (None, n)."""
        w, h = self.dev.dims
        pattern, previous, stuck = 0, None, 0
        for n in range(SCROLL_TRIES):
            xml = self.dump()
            box = field_box(xml, self.label)
            nodes = node_attrs(xml)
            signature = page_signature(xml)
            moved = previous is None or signature != previous
            self.hunt.append({
                "round": n, "nodes": len(nodes), "moved": moved, "start": HUNT_STARTS[pattern], "field": box,
                "names": [x for x in ((a.get("content-desc") or a.get("text") or "") for a in nodes) if x][:6],
            })
            if not moved:
                pattern = (pattern + 1) % len(HUNT_STARTS)      # the last swipe moved nothing: start somewhere else
            previous = signature
            fx, fy = HUNT_STARTS[pattern]
            if box is None:
                # below the fold: the page moves up under the finger
                self.dev.swipe(w * fx, h * fy, w * fx, h * (fy - HUNT_SPAN), SWIPE_MS)
                self.dev.settle(0.8)
                continue
            move = swipe_for(centre(box)[1], h)
            if move == 0:
                return box, n
            if not moved:
                stuck += 1
                if stuck >= 2:
                    return box, n       # as low as the page lets it get: a field of the first screen of a page that stands at its top
            start = h * 0.30 if move > 0 else h * 0.70
            end = max(0.05 * h, min(0.95 * h, start + move))     # a swipe stays on the screen; the next round measures again
            self.dev.swipe(w * fx, start, w * fx, end, SWIPE_MS)
            self.dev.settle(0.8)
        return self.field(), SCROLL_TRIES


def run(args):
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    package, activity = fa.apk_identity(args.apk) if args.apk else ("", "")
    package = args.package or package
    meta = {"label": args.label, "package": package}
    run_ = q.Run(out, "android", meta)
    dev = q.Android(run_, package, activity=args.activity or activity, serial=args.serial)
    if args.apk:
        installed = str(dev.adb("install", "-r", "-t", "-g", args.apk, timeout=300))
        (out / "install.log").write_text(installed)
        if "Success" not in installed:
            result = {"label": args.label, "started": False, "error": "the app did not install: " + installed.strip()[-300:]}
            (out / "keyboard-lab.json").write_text(json.dumps(result, indent=1))
            return 1
    dev.sh("setprop debug.az.env AZ_LOG=info")
    dev.sh("settings put secure show_ime_with_hard_keyboard 1")
    dev.sh("am force-stop " + package)
    dev.sh("input keyevent KEYCODE_HOME")
    time.sleep(2.0)
    dev.adb("logcat", "-c")
    dev.launch(cold=True)
    seconds = dev.wait_for_front(timeout=args.first_frame_timeout)
    result = {"label": args.label, "started": seconds is not None}
    if seconds is None:
        result["error"] = f"the app did not come up in {args.first_frame_timeout} s"
        (out / "logcat.txt").write_text(dev.adb("logcat", "-d", "-v", "threadtime", timeout=120))
        dev.capture("00-no-app")
        (out / "keyboard-lab.json").write_text(json.dumps(result, indent=1))
        return 1
    dev.settle(4.0)
    dev.capture("00-first-look")
    lab = Lab(dev, args.label)
    box, swipes = lab.put_field_low()
    result["field_low"] = {"box": box, "swipes": swipes}
    result["hunt"] = lab.hunt[-12:]
    result["hunt_rounds"] = len(lab.hunt)
    if box is None:
        result["error"] = f"no text field named '{args.label}' on the screen after {swipes} rounds"
        (out / "last-ui.xml").write_text(lab.last_xml[:60000])
        (out / "logcat.txt").write_text(dev.adb("logcat", "-d", "-v", "threadtime", timeout=120))
        dev.capture("99-hunt-end")
        (out / "keyboard-lab.json").write_text(json.dumps(result, indent=1))
        return 1
    dev.capture("01-field-low")
    x, y = centre(box)
    dev.tap(x, y)
    dev.settle(3.0)
    shown = dev.ime_shown()
    dev.capture("02-keyboard-up")
    keyboard = ime_frame(dev.sh("dumpsys window | grep -iE 'type=ime|ITYPE_IME'"))
    after = lab.field()
    log = dev.adb("logcat", "-d", "-v", "threadtime", timeout=120)
    (out / "logcat.txt").write_text(log)
    heard = ime_values(log)
    source = "the window system's IME inset"
    if keyboard is None:
        keyboard = keyboard_from_engine(heard, dev.dims)
        source = "the engine's own ime= value (the window system's dump gave no frame)" if keyboard else "none"
    ok, text = verdict(after, keyboard)
    result.update({
        "keyboard_shown": shown, "keyboard_box": keyboard, "keyboard_box_from": source, "field_after": after, "field_above_keyboard": ok,
        "verdict": text, "engine_heard_ime": heard[-5:], "engine_heard_ime_count": len(heard),
    })
    dev.back()
    dev.settle(2.0)
    dev.capture("03-keyboard-down")
    (out / "keyboard-lab.json").write_text(json.dumps(result, indent=1))
    lines = ["# Keyboard lab", "", f"field `{args.label}`, {swipes} swipes to put it low on the screen: {box}", "",
             f"- the keyboard came up after a real tap: **{shown}**, its box (from {source}): {keyboard}",
             f"- the field after the tap: {after}",
             f"- **{'ABOVE the keyboard' if ok else 'NOT above the keyboard'}**: {text}",
             f"- the engine heard the keyboard: {len(heard)} `ime=` values in its insets lines, the last ones {heard[-5:]}"]
    (out / "keyboard-lab.md").write_text("\n".join(lines) + "\n")
    print("\n".join(lines))
    return 0 if ok else 3


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--out", required=True)
    ap.add_argument("--apk", default="")
    ap.add_argument("--package", default="")
    ap.add_argument("--activity", default="")
    ap.add_argument("--label", default="Full name")
    ap.add_argument("--serial", default="")
    ap.add_argument("--first-frame-timeout", type=int, default=150, help="seconds the app has to show a frame after a cold start")
    return run(ap.parse_args(argv))


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
