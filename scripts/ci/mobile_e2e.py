#!/usr/bin/env python3
"""mobile_e2e.py: drive a phone app that carries the engine's debug server (a `mobile-e2e` libazul: features
debug-server + e2e-scripting) from outside, on an emulator or a simulator that is already running the app
(standard library only).

    mobile_e2e.py android --out DIR --port 8795 --package com.azul.AzWidgets [--scenario file.json ...]
    mobile_e2e.py ios     --out DIR --port 8795 --udid UDID --bundle com.azul.AzWidgets [--scenario file.json ...]

The app is started with the server's port in its environment (Android: `setprop debug.az.env AZ_DEBUG=<port>`
before the launch and `adb forward tcp:<port> tcp:<port>`; iOS Simulator: SIMCTL_CHILD_AZ_DEBUG=<port>, the
Simulator shares the host's loopback). This script then
  1. waits for the server and reads the window (get_state, list_windows, get_theme);
  2. takes the ENGINE's own frame (take_screenshot: a full repaint of the display list) and the DEVICE's frame
     (screencap / simctl io screenshot) of the same moment and keeps both, with the layout of every node
     (get_all_nodes_layout): the pair tells a layout/paint fault of the engine from a fault of the shell's
     present path (the engine frame is right and the device frame is not = the shell);
  3. runs each scenario file's tests through the server (`run_e2e_tests`, the format of tests/e2e/*.json and
     examples/*/e2e/*.json) and takes a device picture after each;
  4. touches: the server's in-process touch events (touch_start / touch_move / touch_end) as a swipe, on Android
     also `adb shell input swipe` / `input tap`, and says whether the page scrolled (get_scroll_states);
  5. the keyboard: a click on a text field and, on Android, whether the soft keyboard came up.
Everything lands in DIR like scripts/ci/mobile_qa.py's output (qa.json, qa.md, shots/, logs/).

    --audit-only          the phone-fit session of ANY app with a mobile-e2e build (Android): 1 and 2 above, then the layout audit
                          (scripts/ci/layout_audit.py: boxes over the window's edges, tappable and text boxes under the status and
                          navigation bars, touch targets under 48 dp, text boxes crossing an edge) in portrait AND landscape with
                          the engine's frame and the device's frame of each, the system dark mode asked of the engine (get_mode:
                          did the window's mode change, and did the picture), and the app's own script when --script names one.
    --script paint|writer|maps|meet|clock|calculator|reader   a scripted check of one app (clock, calculator, reader: real touches on the
                          floating + and the label field with the keyboard, on 7 x 6 = and the converter's field, on the reader's
                          page, slider and sheet; see their functions): paint draws a stroke with a real swipe and undoes it (the app prints
                          AZPAINT_STROKES), writer taps into the page and types (the text in the accessibility tree, the keyboard,
                          whether the window shrinks above it, the ribbon against the width), maps taps the sidebar toggle at the
                          place the server names and double-taps the map (AZMAPS_SIDEBAR, AZMAPS_VIEW), meet looks at the lobby for
                          the raw `azmeet-loading-key` line the app showed while its create callback did not run.
"""
import argparse
import base64
import json
import os
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import mobile_qa as q  # noqa: E402
import layout_audit as la  # noqa: E402


class Server:
    def __init__(self, port, host="127.0.0.1"):
        self.url = f"http://{host}:{port}/"

    def op(self, op, timeout=40, **params):
        body = {"op": op}
        body.update(params)
        req = urllib.request.Request(self.url, data=json.dumps(body).encode("utf-8"), method="POST")
        with urllib.request.urlopen(req, timeout=timeout) as response:
            text = response.read().decode("utf-8") or "{}"
        try:
            return json.loads(text)
        except ValueError:
            return {"status": "error", "raw": text[:300]}

    def must(self, op, **params):
        answer = self.op(op, **params)
        if isinstance(answer, dict) and answer.get("status") == "error":
            raise RuntimeError(f"{op} {json.dumps(params)[:120]} failed: {json.dumps(answer)[:300]}")
        return answer

    def ready(self, seconds):
        t0 = time.time()
        last = ""
        while time.time() - t0 < seconds:
            try:
                answer = self.op("get_state", timeout=5)
                if isinstance(answer, dict) and answer.get("status") != "error":
                    return time.time() - t0, answer
                last = json.dumps(answer)[:200]
            except (urllib.error.URLError, OSError, TimeoutError) as e:
                last = str(e)[:200]
            time.sleep(1.0)
        return None, last


def find_data_url(obj):
    """The first 'data:image/png;base64,...' string anywhere in a debug-server answer."""
    if isinstance(obj, str):
        return obj if "base64," in obj else None
    if isinstance(obj, dict):
        for v in obj.values():
            r = find_data_url(v)
            if r:
                return r
    if isinstance(obj, list):
        for v in obj:
            r = find_data_url(v)
            if r:
                return r
    return None


def find_key(obj, key):
    """The first value stored under `key` anywhere in a debug-server answer (None when absent)."""
    if isinstance(obj, dict):
        if key in obj:
            return obj[key]
        for v in obj.values():
            r = find_key(v, key)
            if r is not None:
                return r
    elif isinstance(obj, list):
        for v in obj:
            r = find_key(v, key)
            if r is not None:
                return r
    return None


def walk_nodes(obj, out=None):
    """Every dict that looks like a node with a rect, for the layout log."""
    out = [] if out is None else out
    if isinstance(obj, dict):
        if any(k in obj for k in ("rect", "bounds", "layout")) and any(k in obj for k in ("text", "tag", "id", "node_id", "class")):
            out.append(obj)
        for v in obj.values():
            walk_nodes(v, out)
    elif isinstance(obj, list):
        for v in obj:
            walk_nodes(v, out)
    return out


def not_applicable_here(test, platform):
    """A test whose `only_on` names other platforms runs no step on this one: not a failure of the app (SIDEBAR's phone_sections.json says only_on linux / windows / macos and was reported
    'FAIL (0 steps)' on an Android emulator, 2 Dec 2026)."""
    only = (test or {}).get("only_on")
    return bool(only) and platform not in only


def layout_overflow(layout_answer, width, scroll_answer=None, height=None, html_answer=None):
    """The nodes of `get_all_nodes_layout` whose rect crosses the window's right edge: the page does not fit a phone's width
    (a toolbar that cannot wrap, a card or video of a fixed 480 px). -> (count, [(tag, id, classes, x, y, w, h), ...] the
    widest first, without the nodes inside an offender that starts at the same place). With the answer of `get_scroll_states`:
    not the nodes inside a scroll container that scrolls sideways and fits the window itself (a chips row: its content is
    reached by scrolling): the nodes that start inside such a container, and the nodes inside those. With `height` (the window's): only a ROW counts as such a container (at most
    half the window's height, scripts/ci/layout_audit.py SIDEWAYS_ROW_MAX_SHARE): a tall scroller that scrolls sideways is the page, whose overflow is the finding.
    With the answer of `get_html_string` the DOM itself says what lies inside such a scroller (a tab of the ribbon's row that stands past the row's box, 2 Dec 2026):
    a node it knows is excused when an ancestor is one, wherever the node stands, and not otherwise; without it the geometry alone decides (what starts inside the box)."""
    data = (layout_answer or {}).get("data") or {}
    nodes = ((data.get("value") or {}).get("nodes") if isinstance(data, dict) else None) or []
    by_id = {n.get("node_id"): n for n in nodes}
    scrollers, scroller_ids = [], set()
    parents = la.html_parents(html_answer) if html_answer else {}
    sdata = (scroll_answer or {}).get("data") or {}
    for st in ((sdata.get("value") or {}).get("scroll_states") if isinstance(sdata, dict) else None) or []:
        r = (by_id.get(st.get("node_id")) or {}).get("rect")
        if st.get("max_scroll_x", 0.0) > 1.0 and r and r.get("width", 0) > 0 and r["x"] >= -1.0 and r["x"] + r["width"] <= width + 1.0 \
                and (not height or r.get("height", 0) <= la.SIDEWAYS_ROW_MAX_SHARE * height):
            scrollers.append((r["x"], r["y"], r["x"] + r["width"], r["y"] + r["height"]))
            scroller_ids.add(st.get("node_id"))

    def inside_a_scroller(node_id):
        cur, hops = parents.get(node_id), 0
        while cur is not None and hops < 500:
            if cur in scroller_ids:
                return True
            cur, hops = parents.get(cur), hops + 1
        return False

    over, scrolled = [], []
    for n in nodes:
        r = n.get("rect")
        if not r or r.get("width", 0) <= 0:
            continue
        if r["x"] < width and r["x"] + r["width"] > width + 1.0:
            box = (r["x"], r["y"], r["x"] + r["width"], r["y"] + r["height"])
            if n.get("node_id") in parents:
                excused = inside_a_scroller(n.get("node_id"))
            else:
                excused = any(box[0] >= l - 1.0 and box[0] < rr and box[1] >= t - 1.0 and box[3] <= b + 1.0 for l, t, rr, b in scrollers)
            if excused:
                scrolled.append(box)
                continue
            over.append((n.get("tag"), n.get("id"), n.get("classes") or [], r["x"], r["y"], r["width"], r["height"]))
    if scrolled:
        # the nodes inside a scrolled one (the text inside a chip that starts past the scroller's edge)
        over = [o for o in over if not any(o[3] >= l - 1.0 and o[4] >= t - 1.0 and o[3] + o[5] <= rr + 1.0 and o[4] + o[6] <= b + 1.0 for l, t, rr, b in scrolled)]
    top = []
    for o in sorted(over, key=lambda t: (-t[5], t[4])):
        if not any(abs(o[3] - t[3]) < 1 and t[4] - 1 <= o[4] <= t[4] + t[6] for t in top):
            top.append(o)
    return len(over), top


def held_pull_plan(box, scale, direction="up", inset_dp=8.0, step_px=20, short_px=100, past_px=200):
    """The way of ONE finger that pulls on a tab panel and HOLDS (TABS' flip chip, 2 Dec 2026), in device pixels. `box` = the panel's paragraph (`#touch-panel-text`: x, y, width, height in the
    window's logical pixels), `scale` = device pixels per logical pixel. A pull UP (the next tab) goes down `inset_dp` above the box's bottom edge and moves up, a pull DOWN (the previous tab) goes down
    `inset_dp` under its top edge: a finger that leaves the box is no longer the panel's. The chip shows from 16.4 dp of travel, the tab flips at 64 dp (168 px on a 2.625 device): `short_px` stops short
    of it, `past_px` goes beyond. -> {"down": (x, y), "short": [(x, y) ...] up to short_px of travel, "past": [(x, y) ...] from short_px to past_px, "inside": the whole way lies inside the box}."""
    cx = int((box["x"] + box["width"] / 2) * scale)
    if direction == "up":
        y0, sign = int((box["y"] + box["height"] - inset_dp) * scale), -1
    else:
        y0, sign = int((box["y"] + inset_dp) * scale), 1
    short = [(cx, y0 + sign * d) for d in range(step_px, short_px + 1, step_px)]
    past = [(cx, y0 + sign * d) for d in range(short_px + step_px, past_px + 1, step_px)]
    top, bottom = box["y"] * scale, (box["y"] + box["height"]) * scale
    inside = all(top <= y <= bottom for _x, y in [(cx, y0)] + short + past)
    return {"down": (cx, y0), "short": short, "past": past, "inside": inside}


def scrolled_column(values):
    """The app prints `AZCODE_SCROLLED <first line>` (so far) and `AZCODE_SCROLLED <first line> <first column>` (its next commit, AzCode 2 Dec 2026): -> the column of the LAST value that has one, or None."""
    for value in reversed(list(values)):
        parts = str(value).split()
        if len(parts) >= 2 and parts[1].lstrip("-").isdigit():
            return int(parts[1])
    return None


def grid_scroller(states):
    """AzCalendar's time grid among the scroll states of `get_scroll_states`: the scroller with the tallest content (a day on a phone has one scroller; the grid is 24 hours high). -> its state or None."""
    best = None
    for st in states or []:
        if best is None or (st.get("content_height") or 0.0) > (best.get("content_height") or 0.0):
            best = st
    return best


def grid_opens_at(now_minutes, hour_dp, max_scroll):
    """Where AzCalendar's time grid opens on today (week::first_minute_shown and y_of_minute): an hour before now, on the hour, held to the end of its range. `now_minutes` = minutes after midnight."""
    first = max(now_minutes - 60, 0) // 60 * 60
    return min(first * hour_dp / 60.0, max_scroll)


def offset_drift(readings, slack=1.5):
    """The readings of one offset taken one after the other: -> (the first reading, the readings that differ from it by more than `slack`, as (label, value) pairs). A reading is (label, value)."""
    if not readings:
        return None, []
    first = readings[0][1]
    return first, [(label, value) for label, value in readings[1:] if abs(value - first) > slack]


def layers_key_verdict(now, later, window):
    """WP-E2 / main, 2 Dec 2026: the layers key of AzMaps opens nothing on a phone with a REAL tap, and it opens on the host (a Pixel 8 sized host window: popup_count 1 after the tap, the popover drawn inside
    the window below the key). Three candidates: (A) the real tap never reaches the invoker's click, (B) the popup opens and closes in the same pass (an 'outside' dismiss or a focus move after the tap),
    (C) it opens but the real screen does not paint the inline popup. `now` / `later` = popup_state() right after the tap and 2 s later, `window` = (width, height) in dp.
    -> (code, sentence): 'ok' open, staying open, its menu node laid out, 'A/B' never seen open, 'B-late' open at first and closed within 2 s, 'C' open and staying open but the menu node has no layout rect (not
    laid out, not painted), 'offscreen' open with its box outside the window, 'late' opened after the first look, '?' the op failed."""
    if "error" in now or "error" in later:
        return "?", f"list_popups failed: {now.get('error') or later.get('error')}"
    n, l = int(now.get("popup_count") or 0), int(later.get("popup_count") or 0)
    box = now.get("menu_box") or ((now.get("popups") or [{}])[0].get("rect") if n else None)
    if n and l:
        if isinstance(box, dict) and window and (box.get("x", 0) + box.get("width", 0) <= 0 or box.get("y", 0) + box.get("height", 0) <= 0 or box.get("x", 0) >= window[0] or box.get("y", 0) >= window[1]):
            return "offscreen", f"the engine has the popup open (popup_count {n}, then {l}) but its box {box} lies outside the {window[0]:.0f} x {window[1]:.0f} dp window"
        if isinstance(now.get("menu_box"), dict):
            # run 46978704115 (WP-P's ff44dcee30): the popover is open, its menu node has a box, and it is painted: the happy case
            return "ok", f"the popup is open right after the tap and 2 s later (popup_count {n}, then {l}) and its menu has a box {now['menu_box']} inside the window (laid out)"
        return "C", (f"the engine has the popup open right after the tap and 2 s later (popup_count {n}, then {l}; overlay box {box}) but the menu node has no layout rect: its content is never laid out, so the "
                     "screen paints nothing (2 Dec 2026, run 46970788738: the layout exit that kept the old layout without noticing the popup, fixed by WP-P's ff44dcee30)")
    if n and not l:
        return "B-late", f"the popup was open right after the tap (popup_count {n}) and closed again within 2 s (popup_count {l}): a dismiss after the tap"
    if l:
        return "late", f"the popup was not open right after the tap but 2 s later (popup_count {l}): slower than the first look"
    return "A/B", "no popup was open right after the tap or 2 s later: the real tap did not reach the key's click (A), or the popup opened and closed within the same pass (B); the logcat of the tap tells which"


def e2e_session(args):
    run = q.Run(args.out, args.platform, {"label": args.label, "port": args.port, "kind": "e2e"})
    if args.platform == "android":
        dev = q.Android(run, args.package, args.activity, args.serial)
    else:
        dev = q.IOS(run, args.udid, args.bundle, args.exe or args.bundle.rsplit(".", 1)[-1], None)
    srv = Server(args.port)
    state = {"ready": False, "first": None}

    def device_shot(step, name):
        sig, _w, _h, fname = dev.capture(name)
        step.shots.append(fname)
        return sig

    # ---- the device is fresh: the launcher baseline, so "not the launcher" means something
    def s_baseline(s):
        if args.apk:
            if args.platform == "android":
                out = dev.adb("install", "-r", "-t", args.apk, timeout=240)
                s.check("adb install succeeds", "Success" in out, out.strip()[-160:])
                if qa_extra_env():
                    dev.adb("logcat", "-G", "16M")     # the knobs asked for print more lines: the default buffer (256 KB) would wrap before the scenario ends
                dev.adb("logcat", "-c")
                dev.sh("settings put system accelerometer_rotation 0")
                dev.sh("settings put secure show_ime_with_hard_keyboard 1")
            else:
                rc, _o, err = dev.simctl("install", args.udid, args.apk, timeout=180)
                s.check("simctl install succeeds", rc == 0, err.strip()[:160])
        if args.platform == "android":
            dev.home()
            dev.settle(2.0)
        sig, w, h, f = dev.capture("home-baseline")
        dev.home_sig = sig
        s.shots.append(f)
        s.note(f"screen {w}x{h}")

    run.step("e00-baseline", "the launcher before the app starts", s_baseline)

    # ---- start the app with the server on
    def launch_app():
        """(Re)start the app with the debug server on and the knobs of AZ_QA_EXTRA_ENV: Android forwards the port and sets the property `debug.az.env`, iOS passes the environment. -> the launch answer"""
        if args.platform == "android":
            dev.adb("forward", f"tcp:{args.port}", f"tcp:{args.port}")
            dev.sh(f"setprop debug.az.env '{android_env_property(args.port, qa_extra_env())}'")
            return dev.launch(cold=True)
        out = dev.launch(extra_env=dict({"AZ_DEBUG": str(args.port), "AZ_DUMP_PRESENT": "1"}, **qa_extra_env()), cold=True)
        return json.dumps({k: v for k, v in out.items() if k != "console"})

    def s_start(s):
        out = launch_app()
        s.note(f"launch: {str(out).strip()[:160]}")
        t = dev.wait_for_front(timeout=args.first_frame_timeout)
        s.check("the app shows a first frame", t is not None, f"after {t:.1f} s" if t is not None else "no frame")
        took, answer = srv.ready(args.server_timeout)
        s.check("the debug server answers get_state", took is not None, f"after {took:.1f} s" if took is not None else f"never: {answer}")
        state["ready"] = took is not None
        if args.platform == "android" and (t is None or took is None):
            # a start that showed no frame or never opened the server says why in the system log (a crash, a panic, a missing symbol): keep it,
            # the crash buffer first (the session ends here and the emulator goes away with it)
            crash = dev.adb("logcat", "-d", "-b", "crash", "-v", "threadtime", timeout=60)
            dev.save_log("logcat-start-failed.txt", crash + "\n---- the whole log ----\n" + dev.adb("logcat", "-d", "-v", "threadtime", timeout=60))
            pid = dev.pid()
            s.note(f"the app's process after the failed start: {pid or 'gone'}")
            if pid:
                # alive and silent is a hang: where every thread of it stands (needs a rootable emulator image; the file says so when it is not)
                dev.adb("root", timeout=30)
                dev.adb("wait-for-device", timeout=60)
                native = dev.sh(f"debuggerd -b {pid} 2>&1 | head -c 600000", timeout=90)
                dev.sh(f"kill -3 {pid}", timeout=30)
                dev.settle(3.0)
                art = dev.sh("cat /data/anr/anr_* 2>&1 | head -c 600000", timeout=60)
                dev.save_log("threads-start-failed.txt", "---- debuggerd -b ----\n" + native + "\n---- SIGQUIT traces (/data/anr) ----\n" + art)
        if took is not None:
            (run.logs_dir / "get_state.json").write_text(json.dumps(answer, indent=2), encoding="utf-8")
            state["get_state"] = answer
            s.note("get_state: " + json.dumps(answer)[:300])
            dpi = find_key(answer, "dpi")
            if isinstance(dpi, (int, float)) and dpi > 0:
                state["scale"] = dpi / 96.0
                s.note(f"the window's dpi {dpi} = {state['scale']:.3f} device pixels per logical pixel")

    run.step("e01-start-with-the-server", "start the app with the debug server on; the server answers", s_start)
    if not state["ready"]:
        run.write()
        return run

    # ---- AzCalendar's day grid: its offset is READ after the start and after each action, and never set by this harness before the last reading of the start.
    # Why: the audit moments below (e03 and the ones after) scroll EVERY scroller to its top before they dump the layout. A grid that opened at 722 (e02, an hour before now
    # at the end of its range) and read 0 at e03 looked like a reset by the app. It was this harness. The two steps here read the offset without touching it.
    calendar_on_android = args.platform == "android" and str(getattr(args, "package", "") or "").endswith("AzCalendar")

    def grid_now():
        """The tallest scroller's state (the grid), or None."""
        return grid_scroller(la.scroll_states(srv.op("get_scroll_states", timeout=30)))

    def device_minutes():
        """The device's clock as minutes after midnight (the grid opens from the app's local time)."""
        text = dev.sh("date +%H:%M", timeout=20).strip().split()
        h, m = text[-1].split(":")
        return int(h) * 60 + int(m)

    def s_grid_after_start(s):
        before = device_minutes()
        try:
            srv.op("wait_settled", timeout_ms=3000, timeout=15)
        except Exception as e:  # noqa: BLE001
            s.note(f"wait_settled: {str(e)[:100]}")
        readings, nodes = [], []
        first_state = None
        t0 = time.time()
        for at in (0.0, 3.0, 6.0, 10.0):
            wait = at - (time.time() - t0)
            if wait > 0:
                time.sleep(wait)
            st = grid_now()
            if st is None:
                s.note(f"{at:.0f} s after the start: no scroller")
                continue
            first_state = first_state or st
            readings.append((f"{time.time() - t0:.1f} s after the first reading", float(st.get("scroll_y", 0.0))))
            nodes.append(st.get("node_id"))
        after = device_minutes()
        s.check("the day grid is among the scrollers (the tallest content, 24 hours)", first_state is not None and (first_state.get("content_height") or 0) > 0,
                json.dumps(first_state)[:200] if first_state else "get_scroll_states names no scroller")
        if not readings:
            return
        for (label, value), node in zip(readings, nodes):
            s.note(f"offset {value:.1f} dp at {label} (node {node})")
        first, drifted = offset_drift(readings)
        s.check("the grid keeps its offset for ten seconds after the start (nothing scrolls it back to midnight)", not drifted,
                f"readings {[round(v, 1) for _l, v in readings]}; moved: {drifted}")
        s.check("the grid keeps its node", len({n for n in nodes if n is not None}) <= 1, f"nodes {nodes}")
        hour_dp = (first_state.get("content_height") or 0.0) / 24.0
        wanted = {round(grid_opens_at(m, hour_dp, first_state.get("max_scroll_y", 0.0)), 1) for m in (before, after)}
        s.check("the grid opened an hour before now (on the hour), or at the end of its range", any(abs(first - w) < 2.0 for w in wanted),
                f"offset {first:.1f} dp, wanted {sorted(wanted)} for the device clock {before // 60:02d}:{before % 60:02d} to {after // 60:02d}:{after % 60:02d}, hour {hour_dp:.1f} dp", required=False)

    if calendar_on_android:
        run.step("e01a-day-grid-offset-after-the-start", "AzCalendar's day grid: the offset read at the start and for ten seconds after it, never set", s_grid_after_start)

    # ---- the engine's frame against the device's frame
    def s_frames(s):
        for op in ("list_windows", "get_theme"):
            try:
                s.note(f"{op}: " + json.dumps(srv.op(op))[:200])
            except Exception as e:  # noqa: BLE001
                s.note(f"{op}: {e}")
        try:
            srv.op("wait_settled", timeout_ms=3000, timeout=15)
        except Exception as e:  # noqa: BLE001
            s.note(f"wait_settled: {e}")
        dev.settle(1.0)
        device_sig = device_shot(s, "device-frame")
        eng = srv.op("take_screenshot", timeout=60)
        url = find_data_url(eng)
        s.check("take_screenshot returns the engine's own frame", bool(url), json.dumps(eng)[:160] if not url else "")
        if url:
            png = base64.b64decode(url.split("base64,", 1)[1])
            (run.shots_dir / "engine-frame.png").write_bytes(png)
            s.shots.append("engine-frame.png")
            s.note(f"engine frame {len(png)} bytes; compared with the device frame offline (scripts/ci/mobile_gallery.py)")
        for op, fname in (("get_html_string", "dom.html.json"), ("get_scroll_states", "scroll-states.json"),
                          ("get_accessibility_tree", "a11y-tree.json")):
            try:
                (run.logs_dir / fname).write_text(json.dumps(srv.op(op, timeout=60)), encoding="utf-8")
            except Exception as e:  # noqa: BLE001
                s.note(f"{op}: {e}")
        try:
            layout = srv.op("get_all_nodes_layout", timeout=60)
            (run.logs_dir / "nodes-layout.json").write_text(json.dumps(layout), encoding="utf-8")
            s.note(f"{len(walk_nodes(layout))} nodes with a rect logged")
            width = find_key(state.get("get_state"), "logical_width") or 0
            if width:
                try:
                    scrolls = json.loads((run.logs_dir / "scroll-states.json").read_text(encoding="utf-8"))
                except (OSError, ValueError):
                    scrolls = None
                try:
                    dom_answer = json.loads((run.logs_dir / "dom.html.json").read_text(encoding="utf-8"))
                except (OSError, ValueError):
                    dom_answer = None
                count, top = layout_overflow(layout, float(width), scrolls, float(find_key(state.get("get_state"), "logical_height") or 0) or None, dom_answer)
                first = ", ".join(f"{t[0]}{'#' + t[1] if t[1] else ''} x {t[3]:.0f}..{t[3] + t[5]:.0f} at y {t[4]:.0f}" for t in top[:4])
                s.check(f"the page fits the window's width ({float(width):.0f} logical px): no node crosses the right edge", count == 0,
                        f"{count} nodes cross it; widest: {first}", required=False)
                (run.logs_dir / "layout-overflow.json").write_text(json.dumps({"width": width, "count": count, "top": top[:40]}), encoding="utf-8")
        except Exception as e:  # noqa: BLE001
            s.note(f"get_all_nodes_layout: {e}")
        try:
            # the startup timeline (GET /startup, when the engine has one): marks in ms since process start, for the startup work
            with urllib.request.urlopen(f"http://127.0.0.1:{args.port}/startup", timeout=15) as response:
                text = response.read().decode("utf-8", "replace")
            (run.logs_dir / "startup.json").write_text(text, encoding="utf-8")
            s.note(f"GET /startup: {len(text)} bytes kept in logs/startup.json")
        except Exception as e:  # noqa: BLE001
            s.note(f"GET /startup: {str(e)[:100]} (the engine has no startup timeline in this build)")
        state["first"] = device_sig

    run.step("e02-engine-frame-and-device-frame", "the engine's full-repaint frame and the device's frame of the same moment, plus every node's layout", s_frames)

    # ---- the layout audit: boxes, bars and touch targets in both orientations, each with the engine's frame and the device's frame
    audits = []

    def engine_frame(s, name):
        eng = srv.op("take_screenshot", timeout=60)
        url = find_data_url(eng)
        s.check(f"take_screenshot returns the engine's own frame ({name})", bool(url), json.dumps(eng)[:160] if not url else "")
        if url:
            png = base64.b64decode(url.split("base64,", 1)[1])
            (run.shots_dir / f"{name}.png").write_bytes(png)
            s.shots.append(f"{name}.png")

    def audit_moment(s, orient):
        """The dumps of this moment and orientation (kept as logs/<name>-<orientation>.*, so that layout_audit.py can read them
        again), both pictures, and the audit's lists."""
        try:
            srv.op("wait_settled", timeout_ms=3000, timeout=15)
        except Exception as e:  # noqa: BLE001
            s.note(f"wait_settled: {str(e)[:100]}")
        dev.settle(1.0)
        try:
            # every scroller to its top: the boxes of the dumps are then those of the first screen (the report says what stood where)
            for st in la.scroll_states(srv.op("get_scroll_states", timeout=30)):
                if abs(st.get("scroll_x", 0.0)) > 0.5 or abs(st.get("scroll_y", 0.0)) > 0.5:
                    srv.op("scroll_node_to", node_id=st["node_id"], x=0.0, y=0.0, timeout=30)
            srv.op("wait_frame", timeout=15)
        except Exception as ex:  # noqa: BLE001
            s.note(f"scrolling to the top: {str(ex)[:100]}")
        dumps = {}
        for op, name in (("get_state", "get_state"), ("get_all_nodes_layout", "nodes-layout"), ("get_accessibility_tree", "a11y-tree"),
                         ("get_scroll_states", "scroll-states"), ("get_mode", "mode"), ("get_html_string", "dom-html")):
            try:
                dumps[name] = srv.op(op, timeout=90)
                (run.logs_dir / f"{name}-{orient}.json").write_text(json.dumps(dumps[name]), encoding="utf-8")
            except Exception as e:  # noqa: BLE001
                s.note(f"{op}: {str(e)[:120]}")
        window = dev.sh("dumpsys window | grep -E 'InsetsSource|mAppBounds|mMaxBounds|mCurrentFocus|mDisplayRotation' | head -n 160", timeout=60)
        dev.save_log(f"dumpsys-window-{orient}.txt", window)
        device_shot(s, f"device-frame-{orient}")
        engine_frame(s, f"engine-frame-{orient}")
        bars = la.parse_system_bars(window)
        s.note(f"bars the window system names: {[(b['name'], list(b['rect'])) for b in bars['bands']]}; app bounds {bars['app']}; screen {bars['screen']}")
        result = la.audit(dumps.get("nodes-layout"), dumps.get("a11y-tree"), dumps.get("get_state"), bars, orient, dumps.get("scroll-states"), dumps.get("dom-html"))
        (run.logs_dir / f"layout-audit-{orient}.json").write_text(json.dumps(result, indent=2), encoding="utf-8")
        s.check(f"the layout and accessibility dumps of the {orient} window could be audited", "error" not in result, result.get("error", ""))
        if "error" in result:
            return result
        s.note(la.summary_line(result))
        s.check(f"{orient}: no box crosses the window's right or left edge", result["edge_right"]["count"] + result["edge_left"]["count"] == 0,
                f"{result['edge_right']['count']} cross the right edge ({result['edge_right']['outer']} outermost), {result['edge_left']['count']} the left", required=False)
        u = result["under_bars"]
        s.check(f"{orient}: no tappable node lies under a system bar", u["tappable"]["count"] == 0, f"{u['tappable']['count']} do", required=False)
        s.check(f"{orient}: no text lies under a system bar", u["text"]["count"] == 0, f"{u['text']['count']} do", required=False)
        t = result["small_targets"]
        s.check(f"{orient}: every tappable node is at least {la.MIN_TARGET_DP:.0f} dp in both directions", t["small"] == 0,
                f"{t['small']} of {t['tappable']} are smaller", required=False)
        rk = result["raw_keys"]
        s.check(f"{orient}: no text is a localisation key (a missing translation)", rk["count"] == 0,
                f"{rk['count']}: " + ", ".join(repr(e['text']) for e in rk["top"][:4] if e.get("text")), required=False)
        # WP-A11Y's E16 (master 3d2c8beee4): the accessibility tree is published in DEVICE pixels at the density the layout was made with; the root group has the window's bounds (portrait
        # [0, 128, 1080, 2274] on the Pixel 8 image for every app: an empty AzReader library was published at 1.0 before), a node's box lies inside its layout node's box
        au = result.get("a11y_units") or {}
        s.check(f"{orient}: the accessibility tree's root group has the window's bounds in device pixels", au.get("root_matches_app") is True,
                f"root {au.get('root_bounds')} against the app bounds {au.get('app_bounds')}" + ("; published in dp" if au.get("published_in_dp") else ""), required=False)
        s.check(f"{orient}: no accessibility box is published in dp (a box a density-th of its layout node's size)", au.get("dp_like", 0) == 0,
                f"{au.get('dp_like')} of {au.get('compared')} are", required=False)
        # 3 Dec 2026 (run 46999482836): 197 of 2247 boxes were LARGER than their layout node: the touch target floor's growth of a small control (a 15 x 15 dp checkbox is 48 x 48 in the tree: layout/src/managers/a11y.rs
        # touch_target_bounds, commit 927d6f9e45, by design: WP-A11Y), now counted apart (grown_by_the_floor); what is left is a composite widget's container or a role on another node
        s.check(f"{orient}: no accessibility box is larger than its layout node's box beyond the touch target floor's growth", au.get("outside", 0) == 0,
                f"{au.get('outside')} of {au.get('compared')} are (plus {au.get('grown_by_the_floor', 0)} grown to the floor by design)", required=False)
        # the screen-coordinate WITNESS for the tree's view-local boxes (WP-A11Y, 3 Dec 2026: the engine's dump is view-local, scripts/android/AzulAccessibilityBridge.java adds the host's location on the screen
        # for setBoundsInScreen): the system's own view of the app's root (`uiautomator dump`) must be the tree's root plus the window's origin (the left letterbox of a landscape window: [128, 63][2274, 1080])
        try:
            dev.sh("uiautomator dump /sdcard/qa-ui.xml", timeout=60)
            ui_xml = dev.sh("cat /sdcard/qa-ui.xml", timeout=60)
            witness = la.ui_root_bounds(ui_xml, args.package) if ui_xml.strip() else None
            if ui_xml.strip():
                (run.logs_dir / f"uiautomator-{orient}.xml").write_text(ui_xml, encoding="utf-8")
        except Exception as ex:  # noqa: BLE001
            witness = None
            s.note(f"uiautomator dump: {str(ex)[:100]}")
        if witness and au.get("root_bounds"):
            root = au["root_bounds"]
            origin_x = bars["app"][0] if bars.get("app") and bars["app"][0] > 0 else 0
            expected = [round(root[0] + origin_x), round(root[1]), round(root[2] + origin_x), round(root[3])]
            s.check(f"{orient}: the system's own view of the app's root (uiautomator) is the tree's root plus the window's origin", all(abs(a - b) <= 2 for a, b in zip(witness, expected)),
                    f"uiautomator {witness}; the tree's root {root} + x {origin_x} = {expected}", required=False)
        else:
            s.note(f"{orient}: no uiautomator witness of the app's root (the dump gave {'nothing' if witness is None else witness})")
        sw = result["sideways_scroll"]
        pages = [e for e in sw["top"] if e.get("container_h", 0.0) > la.SIDEWAYS_ROW_MAX_SHARE * float(result["window_dp"][1])]
        s.check(f"{orient}: the page does not scroll sideways (no tall scroll container is wider than the window; {sw.get('rows', 0)} rows that scroll by design are not counted)", not pages,
                f"{len(pages)} do: " + ", ".join(f"{e['node']} {e['content_w']} dp in {e['container_w']}" for e in pages[:3]), required=False)
        return result

    def write_audit_report():
        if audits:
            (run.out / "layout-audit.md").write_text(la.report_markdown(audits, args.label), encoding="utf-8")
            (run.out / "layout-audit.json").write_text(json.dumps(audits, indent=2), encoding="utf-8")
            run.meta["layout_audit"] = " | ".join(
                f"{a['orientation']}: edge {a['edge_right']['count']}, bars {a['under_bars']['tappable']['count']}+{a['under_bars']['text']['count']}, "
                f"small {a['small_targets']['small']}/{a['small_targets']['tappable']}" for a in audits if "error" not in a)

    def s_audit_portrait(s):
        audits.append(audit_moment(s, "portrait"))
        write_audit_report()

    def band_probe(s, orient):
        """The stale half-width band after a rotation, asked two ways (informational): (1) the first rect of the live display list against the window's
        width (a root background of the OLD width = a stale display list), (2) a forced redraw: does the phone's picture change (a band that a redraw
        heals is stale incremental state, one that stays is in the list)."""
        try:
            width = float(find_key(srv.op("get_state"), "logical_width") or 0)
            dl = srv.op("get_display_list", timeout=90)
            items = find_key(dl, "items") or []
            (run.logs_dir / f"display-list-head-{orient}.json").write_text(json.dumps(items[:60]), encoding="utf-8")
            rects = [i for i in items if (i.get("type") or i.get("item_type")) == "rect" and i.get("width")]
            if rects:
                r = rects[0]
                s.note(f"{orient}: the display list's first rect is ({r.get('x')}, {r.get('y')}) {r.get('width')} x {r.get('height')} dp in a window {width:.0f} dp wide; "
                       f"{len(items)} items; widest rect of the first 40: {max(float(i['width']) for i in rects[:40]):.0f} dp")
                # the root is inset by the bars and the cutout (landscape: a display cutout at the side takes 49 dp): the window minus its safe area counts as spanning it too
                try:
                    safe = find_key(srv.op("get_display_features", timeout=30), "safe_area") or {}
                    inset = float(safe.get("left", 0.0)) + float(safe.get("right", 0.0))
                except Exception:  # noqa: BLE001
                    inset = 0.0
                w_first = float(r.get("width"))
                s.check(f"{orient}: the display list's first rect spans the window (or the window minus its side insets)", abs(w_first - width) < 2.0 or abs(w_first - (width - inset)) < 2.0,
                        f"{r.get('width')} dp against {width:.0f} (side insets {inset:.0f})", required=False)
            before = device_shot(s, f"band-before-redraw-{orient}")
            srv.op("redraw", timeout=30)
            srv.op("wait_frame", timeout=15)
            dev.settle(1.5)
            after = device_shot(s, f"band-after-redraw-{orient}")
            diff = q.sig_diff(after, before)
            s.note(f"{orient}: a forced redraw changes the phone's picture by {diff:.3f}" + (" (the band healed: stale incremental state)" if diff > q.SAME_BELOW else " (unchanged: the picture is what the display list says)"))
        except Exception as ex:  # noqa: BLE001
            s.note(f"{orient} band probe: {str(ex)[:160]}")

    def s_audit_landscape(s):
        dev.rotate(1)
        dev.settle(3.0)
        t = dev.wait_for_front(timeout=30)
        s.check("the app is in front after the rotation", t is not None, f"after {t:.1f} s" if t is not None else "no")
        audits.append(audit_moment(s, "landscape"))
        write_audit_report()
        band_probe(s, "landscape")
        # TABS (2 Dec 2026): a window under 480 dp high STARTS with the tab content folded (WindowFlags::tab_content_hidden, set by the engine before the first layout and again on a rotation into
        # compact height): what the audit above measured is the folded start. The person's unfold shows the ribbons' bands and the touch panel: audited as `landscape-unfolded`. `get_tab_content`
        # answers {"hidden": true} while folded; a build without the op, or a window that is not folded, gives no second audit. The unfold holds through the rotation back.
        try:
            folded = find_key(srv.op("get_tab_content", timeout=30), "hidden") is True
        except Exception as e:  # noqa: BLE001
            folded = False
            s.note(f"get_tab_content: {str(e)[:100]} (a build without the op: no unfolded audit)")
        if folded:
            try:
                srv.op("toggle_tab_content", hidden=False, timeout=30)
                srv.op("wait_frame", timeout=15)
                dev.settle(1.5)
                audits.append(audit_moment(s, "landscape-unfolded"))
                write_audit_report()
            except Exception as e:  # noqa: BLE001
                s.note(f"the unfolded landscape audit: {str(e)[:160]}")
        dev.rotate(0)
        dev.settle(3.0)

    if args.platform == "android":
        run.step("e03-layout-audit-portrait", "the layout audit of the portrait window: edges, bars, touch targets, both pictures", s_audit_portrait)
        run.step("e04-layout-audit-landscape", "the same after a rotation to landscape", s_audit_landscape)

    # ---- the system's dark mode as the engine sees it: (a) the window's mode did not change, or (b) it did and the picture did not
    def s_dark(s):
        before = device_shot(s, "dark-before")
        mode0 = srv.op("get_mode")
        dev.sh("cmd uimode night yes")
        dev.settle(6.0)
        try:
            srv.op("wait_frame")
        except Exception as e:  # noqa: BLE001
            s.note(f"wait_frame: {str(e)[:100]}")
        mode1 = srv.op("get_mode")
        after = device_shot(s, "dark-after")
        engine_frame(s, "dark-engine-frame")
        choice, was, now = find_key(mode1, "mode"), find_key(mode0, "resolved"), find_key(mode1, "resolved")
        diff = q.sig_diff(after, before)
        s.note(f"get_mode before: {json.dumps(mode0)[:160]}; after the night mode: {json.dumps(mode1)[:160]}; the picture differs {diff:.3f}")
        if choice not in (None, "system"):
            verdict = f"the app pins its mode to {choice}: it does not follow the system on purpose"
        elif now != "dark":
            verdict = "(a) the window's mode did not change: the shell's UiMode push (or the engine's adoption of it) did not arrive"
        elif diff <= q.SAME_BELOW:
            verdict = "(b) the window's mode changed to dark and the picture did not: the app looks the same in both modes"
        else:
            verdict = "the window's mode and the picture both changed"
        run.meta["dark_mode"] = verdict[:120]
        s.note("DARK MODE VERDICT: " + verdict)
        s.check("the engine's mode followed the system's night mode (resolved=dark)", now == "dark" or choice not in (None, "system"),
                f"resolved {was} -> {now}; mode choice {choice}")
        s.check("the picture changed with the mode", diff > q.SAME_BELOW or choice not in (None, "system"), f"differs {diff:.3f}", required=False)
        dev.sh("cmd uimode night no")
        dev.settle(4.0)

    if args.platform == "android" and args.audit_only:
        run.step("e30-system-dark-mode", "cmd uimode night yes: did the engine's mode change (get_mode), did the picture", s_dark)

    # ---- the system text size as the engine sees it (WP-A11Y: `get_system_accessibility` answers {"text_scale", "effective_text_scale", "text_size_category", ...}); a build without the op says
    # so (informational); with AZ_QA_TEXT_SIZE_HARD=1 the checks are required
    def text_scale_of(answer):
        value = find_key(answer, "effective_text_scale")
        return float(value) if isinstance(value, (int, float)) else None

    def s_text_size(s):
        hard = q.text_size_hard()
        before = device_shot(s, "textsize-1.0")
        a0 = srv.op("get_system_accessibility")
        has_op = isinstance(a0, dict) and a0.get("status") != "error" and text_scale_of(a0) is not None
        s.note(f"get_system_accessibility at font scale 1.0: {json.dumps(a0)[:240]}")
        dev.sh("settings put system font_scale 2.0")
        scale = None
        for _ in range(12):                      # the shell re-reads at its ConfigChanged: a few seconds
            dev.settle(1.0)
            a1 = srv.op("get_system_accessibility")
            scale = text_scale_of(a1)
            if scale is not None and scale >= TEXT_SCALE_AT_FONT_SCALE_2:
                break
        try:
            srv.op("wait_frame")
        except Exception as e:  # noqa: BLE001
            s.note(f"wait_frame: {str(e)[:100]}")
        dev.settle(1.0)
        after = device_shot(s, "textsize-2.0")
        engine_frame(s, "textsize-2.0-engine-frame")
        diff = q.sig_diff(after, before)
        s.note(f"after font scale 2.0: effective_text_scale {scale}; the picture differs {diff:.3f}")
        run.meta["text_size"] = f"engine reports {scale}, picture differs {diff:.3f}" if has_op else "this build has no get_system_accessibility"
        s.check(f"the engine reports the system text size (get_system_accessibility: effective_text_scale reaches {TEXT_SCALE_AT_FONT_SCALE_2} at font scale 2.0)", scale is not None and scale >= TEXT_SCALE_AT_FONT_SCALE_2,
                "this build has no get_system_accessibility" if not has_op else f"effective_text_scale {scale}", required=hard)
        s.check("the page changes with the system text size", diff > q.SAME_BELOW, f"the picture differs {diff:.3f}" + ("" if diff > q.SAME_BELOW else "; " + q.TEXT_SIZE_IGNORED.format(what="font scale 2.0", diff=diff)),
                required=hard)
        # the whole page at the largest ordinary text size, audited like e03 (boxes across an edge, text across an edge, touch targets, with the section of every finding), labelled `portrait-text-2.0`:
        # the widgets' sweeps for large text sizes (InfoBar, Avatar, DatePicker, the ribbon, the sidebar: 2 Dec 2026) show in the page's lower sections, which one frame of its top does not
        if scale is not None and scale >= TEXT_SCALE_AT_FONT_SCALE_2:
            try:
                audits.append(audit_moment(s, "portrait-text-2.0"))
                write_audit_report()
            except Exception as ex:  # noqa: BLE001
                s.note(f"the layout audit at font scale 2.0: {str(ex)[:160]}")
        dev.sh("settings put system font_scale 1.0")
        dev.settle(3.0)

    if args.platform == "android" and args.audit_only:
        run.step("e31-system-text-size", "settings put system font_scale 2.0: does the engine report it (get_system_accessibility), does the picture change", s_text_size)

    # ---- the language: per-app locale de-DE while the app runs (the ConfigChanged path) and at a cold start, then back to en-US
    def s_locale(s):
        pkg = args.package

        def tree():
            # The words of two trees are compared node by node (the DOM index). A tree taken while the app still adds nodes (a status pie that
            # appears when the battery was read, a line that goes when the key is loaded) shifts every index after it: wait until the count is the
            # same twice in a row.
            last, kept = None, None
            for _ in range(5):
                kept = srv.op("get_accessibility_tree", timeout=90)
                count = len(la.a11y_nodes(kept))
                if count == last:
                    break
                last = count
                dev.settle(1.5)
            return kept

        def wait_server(what):
            took, answer = srv.ready(args.server_timeout)
            s.check(f"the debug server answers again after {what}", took is not None, f"after {took:.1f} s" if took is not None else str(answer))
            return took is not None

        # The two trees are compared node by node, so both come from the same state. The German tree comes from a cold start.
        # The English tree gets one too. The steps before this one leave rooms, a pushed view or a draft in the app.
        # A cold start has none of them, and the two trees would not be the same page.
        dev.sh(f"am force-stop {pkg}")
        dev.home()
        time.sleep(2.0)
        dev.launch(cold=True)
        dev.wait_for_front(timeout=args.first_frame_timeout)
        wait_server("a cold start in English before the comparison")
        dev.settle(2.0)
        base, pid0 = tree(), dev.pid()
        dev.sh(f"cmd locale set-app-locales {pkg} --locales de-DE")
        dev.settle(4.0)
        try:
            srv.op("wait_frame", timeout=15)
        except Exception as ex:  # noqa: BLE001
            s.note(f"wait_frame: {str(ex)[:100]}")
        running = tree()
        device_shot(s, "locale-de-running")
        held = dev.sh(f"cmd locale get-app-locales {pkg}").strip()[:80]
        w = la.compare_words(base, running)
        run.meta["locale_running"] = f"{w['changed']}/{w['named']} texts changed, same process {dev.pid() == pid0}"
        s.note(f"app locales held: {held}; running switch en -> de: {w['changed']} of {w['named']} named nodes changed ({w['share'] * 100:.0f} %); first: {w['sample'][:3]}")
        s.check("the language switched while the app ran, without a restart", dev.pid() == pid0 and bool(pid0), f"pid {pid0} -> {dev.pid()}")
        s.check("the words changed with the language (texts of the same nodes differ)", w["changed"] > 0, f"{w['changed']} of {w['named']}; {w['sample'][:2]}", required=q.text_size_hard())
        s.check("no text is a message id after the switch", not w["raw_keys_b"], f"{w['raw_keys_b'][:4]}", required=False)
        # a cold start in German: the words must be German at the first frame
        dev.sh(f"am force-stop {pkg}")
        dev.home()
        time.sleep(2.0)
        dev.launch(cold=True)
        dev.wait_for_front(timeout=args.first_frame_timeout)
        if wait_server("a cold start in German"):
            dev.settle(2.0)
            cold = tree()
            device_shot(s, "locale-de-cold")
            c = la.compare_words(base, cold)
            run.meta["locale_cold"] = f"{c['changed']}/{c['named']} texts changed"
            s.note(f"cold start in German: {c['changed']} of {c['named']} named nodes differ from English; first: {c['sample'][:3]}")
            s.check("the cold start in German shows words, not message ids", not c["raw_keys_b"], f"{c['raw_keys_b'][:4]}", required=False)
            # WP-A11Y's live language (E11, master 733264a967): the running switch must show the SAME words as the cold start
            s.check("a running switch to German shows the same words as a cold start in German (locale_running equals locale_cold)", w["changed"] == c["changed"],
                    f"running {w['changed']} of {w['named']}, cold {c['changed']} of {c['named']} texts changed", required=q.text_size_hard())
        dev.sh(f"cmd locale set-app-locales {pkg} --locales en-US")
        dev.settle(4.0)
        try:
            srv.op("wait_frame", timeout=15)
        except Exception as ex:  # noqa: BLE001
            s.note(f"wait_frame: {str(ex)[:100]}")
        live_back = tree()
        lb = la.compare_words(base, live_back)
        s.check("setting English again while the app runs gives the English words again, without a restart", lb["changed"] == 0,
                f"{lb['changed']} of {lb['named']} named nodes differ from the English ones; first: {lb['sample'][:3]}", required=q.text_size_hard())
        if lb["changed"] == 0:
            return
        # the engine did not follow the language back while it ran: without a restart the steps after this one would run in German (the AzMaps pictures of run 46136628553 were
        # German). A cold start back in English, with the server up again, so that they run in English.
        dev.sh(f"am force-stop {pkg}")
        dev.home()
        time.sleep(2.0)
        dev.launch(cold=True)
        dev.wait_for_front(timeout=args.first_frame_timeout)
        if wait_server("a cold start back in English"):
            dev.settle(2.0)
            back = tree()
            b = la.compare_words(base, back)
            s.check("after the language is set back, a cold start shows the English words again", b["changed"] == 0, f"{b['changed']} of {b['named']} named nodes differ from the English ones; first: {b['sample'][:3]}", required=False)

    if args.platform == "android" and args.audit_only:
        run.step("e35-language-de-and-back", "cmd locale set-app-locales de-DE: while the app runs and at a cold start, the texts of the same nodes against English", s_locale)

    # ---- the scripted check of one app (--script)
    def tap_node(s, selector):
        """A REAL touch on the node the server names (its window-space box, logical pixels, times the pixel ratio): (x, y) in device pixels."""
        answer = srv.op("get_node_layout", selector=selector, timeout=30)
        box = find_key(answer, "screen_rect") or find_key(answer, "rect")
        if not isinstance(box, dict):
            return None
        scale = state.get("scale") or 1.0
        x, y = int((box["x"] + box["width"] / 2) * scale), int((box["y"] + box["height"] / 2) * scale)
        dev.tap(x, y)
        return x, y

    def popup_state(label, menu_selector="#__azmaps_layers-menu"):
        """What the ENGINE says about open popups right now (`list_popups`: popup_count and each popup's selector, box, anchor, dismiss) and the box of the menu node when it has one (an open
        popover's node has a rect; a closed one has none). -> a small dict kept in logs/maps-layers-popups.json."""
        state = {"label": label}
        try:
            answer = srv.op("list_popups", timeout=30)
            state["popup_count"] = find_key(answer, "popup_count")
            state["popups"] = [{k: p.get(k) for k in ("selector", "rect", "anchor", "dismiss", "shown", "covers_window")} for p in (find_key(answer, "popups") or [])[:4]]
        except Exception as e:  # noqa: BLE001
            state["error"] = str(e)[:120]
            return state
        try:
            menu = srv.op("get_node_layout", selector=menu_selector, timeout=30)
            state["menu_box"] = find_key(menu, "screen_rect") or find_key(menu, "rect")
        except Exception as e:  # noqa: BLE001
            state["menu_box"] = None
            state["menu_note"] = str(e)[:80]
        try:
            state["focus"] = find_key(srv.op("get_focus_state", timeout=30), "selector")        # which node holds the focus: the key got the press (A excluded) or not
        except Exception as e:  # noqa: BLE001
            state["focus_note"] = str(e)[:80]
        return state

    def find_named(name, role=None, min_y=None):
        """The centre (device pixels) of the first node the ENGINE's accessibility tree names `name` (role optional; `min_y`: only below that line, so that
        a tab pill of the same name in the strip is not the one), or None. Not uiautomator: it waits for an idle app and finds nothing in one that redraws all
        the time."""
        for n in la.a11y_nodes(srv.op("get_accessibility_tree", timeout=90)):
            b = n.get("bounds")
            if n.get("name") == name and b and (role is None or n.get("role") == role) and (min_y is None or b[1] >= min_y):
                return int((b[0] + b[2]) / 2), int((b[1] + b[3]) / 2)
        return None

    def tree_says(text):
        """Does any node of the engine's accessibility tree carry `text` in its name or value?"""
        needle = text.lower()
        return any(needle in str(n.get(k) or "").lower() for n in la.a11y_nodes(srv.op("get_accessibility_tree", timeout=90)) for k in ("name", "value"))

    def s_script_paint(s):
        mark = dev.now_mark()
        before = device_shot(s, "paint-before")
        w, h = dev.dims                                  # read after a picture: the one before this step may have been a landscape one
        x0, y0, x1, y1 = (int(w * 200 / 1080), int(h * 900 / 2400), int(w * 800 / 1080), int(h * 1400 / 2400))
        dev.swipe(x0, y0, x1, y1, 300)
        dev.settle(1.5)
        drawn = device_shot(s, "paint-after-stroke")
        log = dev.adb("logcat", "-d", "-v", "threadtime", timeout=60)
        counts = q.marker_values(log, "AZPAINT_STROKES", since=mark)
        earlier = q.marker_values(log, "AZPAINT_STROKES")[:len(q.marker_values(log, "AZPAINT_STROKES")) - len(counts)]
        had = int(earlier[-1]) if earlier and earlier[-1].isdigit() else 0          # the last count the app printed before the swipe
        s.note(f"AZPAINT_STROKES before the swipe {had}, after it: {counts}")
        s.check(f"a swipe on the canvas adds exactly one stroke (the app prints AZPAINT_STROKES {had + 1})", counts[-1:] == [str(had + 1)],
                f"printed {counts}, there were {had}")
        # a thin stroke changes well under 1.5 % of the samples (SAME_BELOW is the bar for a whole screen): any change of the canvas shows it
        s.check("the picture shows it", q.sig_diff(drawn, before) > 0.0005, f"differs {q.sig_diff(drawn, before):.4f}")
        # the button is named in the language the app runs in: the locale step before this one can leave German on ('Rückgängig')
        found = find_named("Undo", "Button") or find_named("Rückgängig", "Button")
        s.check("the accessibility tree names the phone toolbar's 'Undo' (or 'Rückgängig') with a position", bool(found), str(found))
        if not found:
            tree = srv.op("get_accessibility_tree", timeout=90)
            (run.logs_dir / "paint-a11y-after-stroke.json").write_text(json.dumps(tree), encoding="utf-8")
            named = [(n.get("role"), n.get("name")) for n in la.a11y_nodes(tree) if n.get("name") and n.get("role") in ("Button", "ToggleButton", "MenuItem")]
            s.note(f"after the swipe the engine's tree names these buttons: {named[:14]}")
            return
        mark2 = dev.now_mark()
        dev.tap(*found)
        dev.settle(1.5)
        undone = device_shot(s, "paint-after-undo")
        counts2 = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZPAINT_STROKES", since=mark2)
        s.note(f"AZPAINT_STROKES after Undo: {counts2}")
        s.check(f"Undo takes the stroke away (AZPAINT_STROKES {had})", counts2[-1:] == [str(had)], f"printed {counts2}")
        s.check("the picture is the empty canvas again", q.sig_diff(undone, before) <= q.SAME_BELOW * 2, f"differs from before {q.sig_diff(undone, before):.3f}", required=False)

    def s_script_writer(s):
        before = device_shot(s, "writer-before")
        w, h = dev.dims
        height0 = (find_key(srv.op("get_state"), "logical_height") or 0)
        at = None
        for selector in ("#__azwriter_doc-page-0", ".__azul-native-rich-text-editor-host"):     # the document's editor: the first line of the page
            at = tap_node(s, selector)
            if at:
                s.note(f"tapped the document editor {selector} at {at}")
                break
        if not at:
            dev.tap(int(w * 0.5), int(h * 0.45))      # into the page, where the editor is not known
        dev.settle(1.5)
        up = dev.ime_shown()
        dev.sh("input text hello")
        dev.settle(2.0)
        typed = device_shot(s, "writer-typed")
        engine_frame(s, "writer-engine-frame")
        height1 = (find_key(srv.op("get_state"), "logical_height") or 0)
        dev.sh("uiautomator dump /sdcard/qa-ui.xml", timeout=60)
        xml = dev.sh("cat /sdcard/qa-ui.xml", timeout=60)
        dev.save_log("writer-ui.xml", xml)
        focused = find_key(srv.op("get_state"), "focused_node")
        s.note(f"after the tap the engine's focused node is {focused}")
        s.check("a tap into the page raises the keyboard", up, "the window system says " + ("shown" if up else "hidden") + f"; engine focus {focused}")
        s.check("the typed text 'hello' is in the accessibility tree", tree_says("hello") or "hello" in xml.lower(),
                f"the engine's tree: {tree_says('hello')}; uiautomator's {len(xml)} bytes: {'hello' in xml.lower()}")
        pages = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZWRITER_PAGES")
        s.note(f"AZWRITER_PAGES printed {pages[-3:]} (the pagination timer starts in the app's create callback)")
        s.check("the picture changed after typing", q.sig_diff(typed, before) > q.SAME_BELOW, f"differs {q.sig_diff(typed, before):.3f}")
        s.note(f"window height {height0:.0f} dp without the keyboard, {height1:.0f} dp with it: "
               + ("the window shrinks above the keyboard" if height1 and height0 and height1 < height0 - 50 else "the window keeps its height (the keyboard covers it or the page insets itself)"))
        portrait = next((a for a in audits if a and a.get("orientation") == "portrait" and "error" not in a), None)
        if portrait:
            ribbon = [e for e in portrait["edge_right"]["top"] if e["y"] < portrait["window_dp"][1] * 0.25]
            s.check("the ribbon (the top quarter of the window) fits the width", not ribbon, f"{len(ribbon)} boxes cross the right edge: "
                    + ", ".join(f"{e['node']} {e.get('text', '')[:18]!r}" for e in ribbon[:4]), required=False)
        dev.back()
        dev.settle(1.0)

    def s_script_maps(s):
        """AzMaps, real touches. The refactored app (WP-E2, no sidebar): the layers key `#__azmaps_layers` (a popover of four styles `#__azmaps_style-0..3`,
        a pick prints AZMAPS_STYLE), the first chip under the search bar `#__azmaps_chip-0` (prints AZMAPS_CHIP), the search field `#__azmaps_search` (the
        soft keyboard, the sheet must lift above it, the zoom / locate / layers keys wait while it is up), a single tap on the map that drops a pin and opens its place
        (AZMAPS_PINS, AZMAPS_PLACE). The app before it: the sidebar key `#__azmaps_sidebar-toggle` (AZMAPS_SIDEBAR) and a double tap that dropped a pin. Whichever keys the
        server names are used; the picture sequence says which app it was. (AZMAPS_VIEW is not read: the app prints its first one before android_main installs the stdout
        bridge, so it never reaches logcat, and AzMaps has no double-tap zoom: a pin drops on a single tap.)"""
        dev.settle(15.0)
        before = device_shot(s, "maps-15s")
        mark = dev.now_mark()
        last = before
        state_before = popup_state("before the tap")
        layers = tap_node(s, "#__azmaps_layers")
        if layers:
            s.note("the layers key is #__azmaps_layers: the refactored AzMaps (no sidebar)")
            # WP-E2 / main (2 Dec 2026): what does the ENGINE say right after the REAL tap (before the first settle: a popup that opens and closes again is seen open here) and 2 s later; the engine's own frame
            # and the device's picture are kept so that (C) 'open in the engine, not on the screen' is read from the two
            now = popup_state("right after the real tap")
            dev.settle(2.0)
            later = popup_state("2 s after the real tap")
            popover = device_shot(s, "maps-layers-popover")
            engine_frame(s, "maps-layers-engine-frame")
            try:
                dev.save_log("maps-layers-nodes-layout.json", json.dumps(srv.op("get_all_nodes_layout", timeout=90)))
            except Exception as e:  # noqa: BLE001
                s.note(f"get_all_nodes_layout after the tap: {str(e)[:100]}")
            window_dp = (float(find_key(srv.op("get_state"), "logical_width") or 0), float(find_key(srv.op("get_state"), "logical_height") or 0))
            code, sentence = layers_key_verdict(now, later, window_dp)
            # the experiment for the popup's owner (run 46970788738: the popup is open, none of its nodes has a layout rect, the engine log says `hit the lifecycle cap: 3 FULL relayouts without
            # converging` right after the open): does ONE forced relayout (op `relayout`) lay the overlay out and paint it? yes = the open never got its layout pass; no = layout runs and the list lacks it
            try:
                srv.op("relayout", timeout=30)
                srv.op("wait_frame", timeout=15)
                srv.op("wait_frame", timeout=15)
            except Exception as e:  # noqa: BLE001
                s.note(f"relayout: {str(e)[:100]}")
            dev.settle(1.5)
            relaid = popup_state("after one forced relayout")
            relaid_picture = device_shot(s, "maps-layers-after-relayout")
            engine_frame(s, "maps-layers-engine-frame-after-relayout")
            dev.save_log("maps-layers-popups.json", json.dumps({"before": state_before, "now": now, "later": later, "after_relayout": relaid, "window_dp": window_dp, "verdict": code, "sentence": sentence,
                                                                "device_picture_differs_from_before": q.sig_diff(popover, before),
                                                                "device_picture_after_relayout_differs_from_before": q.sig_diff(relaid_picture, before)}, indent=2))
            s.note(f"AFTER ONE FORCED RELAYOUT: popup_count {relaid.get('popup_count')}, the menu node's box {relaid.get('menu_box')}, the device picture differs from the one before the tap by {q.sig_diff(relaid_picture, before):.3f}")
            s.check("one forced relayout lays the open popup out (the menu node has a box)", isinstance(relaid.get("menu_box"), dict), f"menu_box {relaid.get('menu_box')}, popup_count {relaid.get('popup_count')}", required=False)
            s.note(f"LAYERS KEY after a real tap: {code}: {sentence}; the device picture differs from the one before by {q.sig_diff(popover, before):.3f}")
            s.check("the engine has the layers popup open right after a real tap (list_popups popup_count 1)", int(now.get("popup_count") or 0) >= 1,
                    f"popup_count {now.get('popup_count')}, 2 s later {later.get('popup_count')}; {code}: {sentence}", required=False)
            # the popover covers about 5 % of the screen: the sampled signature of the picture differs by about 0.012 when it is painted (run 46978704115), so this check asks for more than 0.005, not SAME_BELOW;
            # informational until WP-P's fix (ff44dcee30, run 46978704115) is on master
            s.check("the layers key opens something (the picture changes)", q.sig_diff(popover, before) > 0.005, f"the picture differs {q.sig_diff(popover, before):.3f}; {code}", required=False)
            pick = tap_node(s, "#__azmaps_style-1")
            dev.settle(3.0)
            styled = device_shot(s, "maps-style-picked")
            styles = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZMAPS_STYLE", since=mark)
            s.note(f"AZMAPS_STYLE after a pick: {styles}; the picture differs {q.sig_diff(styled, popover):.3f}")
            s.check("a style pick in the popover changes the map (AZMAPS_STYLE, and the picture)", bool(pick) and (bool(styles) or q.sig_diff(styled, popover) > q.SAME_BELOW),
                    f"the pick found {pick}; printed {styles}; an open question for WP-E2: WP-P's inline popups are on master", required=False)
            mark_chip = dev.now_mark()
            chip = tap_node(s, "#__azmaps_chip-0")
            dev.settle(3.0)
            chipped = device_shot(s, "maps-chip-tapped")
            chips = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZMAPS_CHIP", since=mark_chip)
            s.note(f"AZMAPS_CHIP after a tap on the first chip: {chips}; the picture differs {q.sig_diff(chipped, styled):.3f}")
            s.check("a tap on the first chip searches (AZMAPS_CHIP, and the picture)", bool(chip) and (bool(chips) or q.sig_diff(chipped, styled) > q.SAME_BELOW),
                    f"the chip found {chip}; printed {chips}", required=False)
            field = tap_node(s, "#__azmaps_search")
            dev.settle(3.0)
            typed = device_shot(s, "maps-search-keyboard")
            up = dev.ime_shown()
            s.check("a tap into the search field raises the soft keyboard", bool(field) and up, f"the field found {field}; the window system says {'shown' if up else 'hidden'}", required=False)
            if up:
                # WP-E2 (via main, 2 Dec 2026): a REAL tap on the first suggestion; the keyboard should go away and the sheet settle at the bottom
                # (the engine frames of a scenario that types are taken with the keyboard up and are not comparable with the host's: the sheet is lifted by the keyboard's inset)
                try:
                    row_answer = srv.op("get_node_layout", selector="#__azmaps_place-0", timeout=30)
                    has_row = isinstance(find_key(row_answer, "screen_rect") or find_key(row_answer, "rect"), dict)
                except Exception:  # noqa: BLE001
                    has_row = False
                if has_row:
                    row = tap_node(s, "#__azmaps_place-0")
                    dev.settle(2.5)
                    row_up = dev.ime_shown()
                    device_shot(s, "maps-first-suggestion-tapped")
                    s.check("a real tap on the first suggestion takes the keyboard down", bool(row) and not row_up,
                            f"the row found {row}; the window system says {'shown' if row_up else 'hidden'}", required=False)
                else:
                    s.note("only the search field was tapped (nothing typed): no suggestion row #__azmaps_place-0 is in the tree, so the check of a tap on the first suggestion does not apply")
            if dev.ime_shown():
                dev.hide_ime()
                dev.settle(1.0)
            last = typed
        else:
            at = None
            for selector in ("#__azmaps_sidebar-toggle", "#sidebar-toggle"):         # the DOM id carries the app's prefix
                at = tap_node(s, selector)
                if at:
                    s.note(f"the sidebar toggle is {selector}")
                    break
            s.check("the server names the sidebar toggle with a box", bool(at), str(at))
            dev.settle(3.0)
            sidebar = device_shot(s, "maps-sidebar-tapped")
            marks = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZMAPS_SIDEBAR", since=mark)
            s.note(f"AZMAPS_SIDEBAR after one tap on the toggle: {marks}; the picture differs {q.sig_diff(sidebar, before):.3f}")
            s.check("one tap on the toggle changes the sidebar (AZMAPS_SIDEBAR, and the picture)", bool(marks) or q.sig_diff(sidebar, before) > q.SAME_BELOW,
                    f"printed {marks}")
            last = sidebar
        w, h = dev.dims
        if layers:
            # the refactored app (WP-E2): a SINGLE tap on the visible map drops a pin and opens its place (AZMAPS_PINS / AZMAPS_PLACE). The sheet sits over the window's centre at its half
            # detent after the chip step, so the map is tapped ABOVE it (x = width / 2, y 30 % of the height). There is NO double-tap zoom in AzMaps: a pin drops on a single tap, so the
            # first tap of a double tap drops a pin and opens its card and the second lands on the new pin's marker and closes the card again (WP-E2; a change of the tap model, the
            # user's call), so the script makes no double tap there.
            mark3 = dev.now_mark()
            dev.tap(int(w * 0.5), int(h * 0.30))
            dev.settle(3.0)
            pinned = device_shot(s, "maps-single-tap-place")
            log3 = dev.adb("logcat", "-d", "-v", "threadtime", timeout=60)
            pins3, place3 = q.marker_values(log3, "AZMAPS_PINS", since=mark3), q.marker_values(log3, "AZMAPS_PLACE", since=mark3)
            s.check("a single tap on the visible map drops a pin and opens its place (AZMAPS_PINS / AZMAPS_PLACE, and the picture)", bool(place3) or q.sig_diff(pinned, last) > q.SAME_BELOW,
                    f"pins printed {pins3}, place {place3}; the picture differs {q.sig_diff(pinned, last):.3f}", required=False)
            return
        # the app before the refactor: a double tap on the map drops a pin and opens its place
        tap_x, tap_y = int(w * 0.5), int(h * 0.62)
        mark2 = dev.now_mark()
        dev.tap(tap_x, tap_y)
        time.sleep(0.12)
        dev.tap(tap_x, tap_y)
        dev.settle(3.0)
        zoomed = device_shot(s, "maps-double-tap")
        log2 = dev.adb("logcat", "-d", "-v", "threadtime", timeout=60)
        pins, place = q.marker_values(log2, "AZMAPS_PINS", since=mark2), q.marker_values(log2, "AZMAPS_PLACE", since=mark2)
        s.note(f"what the app printed for the double tap: AZMAPS_PINS {pins}, AZMAPS_PLACE {place}")
        s.check("a double tap on the map drops a pin and opens its place (AZMAPS_PINS / AZMAPS_PLACE)", bool(pins) or bool(place) or q.sig_diff(zoomed, last) > q.SAME_BELOW,
                f"pins printed {pins}, place {place}; the picture differs {q.sig_diff(zoomed, last):.3f}", required=False)

    def s_script_meet(s):
        dev.settle(6.0)
        device_shot(s, "meet-lobby")
        engine_frame(s, "meet-engine-frame")
        dev.sh("uiautomator dump /sdcard/qa-ui.xml", timeout=60)
        xml = dev.sh("cat /sdcard/qa-ui.xml", timeout=60)
        dev.save_log("meet-ui.xml", xml)
        showing = [k for k in ("azmeet-loading-key", "Loading this device") if k in xml]       # the raw key, and its English text
        s.check("the lobby no longer shows the 'loading this device's key' line (the create callback ran load_identity)", not showing,
                f"still on the screen: {showing}" if showing else f"not in the {len(xml)} bytes of the accessibility tree")
        if showing:
            return
        # The camera in a call: the sample call's screen (its people are the sample's, nothing is dialled), the permission granted the way a
        # person grants it, the camera switch pressed. AzMeet opens the camera only then (the start screen opens no device). The emulator
        # has a virtual camera and no microphone (-no-audio): the microphone switch must say so and leave the app alive. Nothing is kept.
        dev.sh(f"pm grant {dev.package} android.permission.CAMERA", timeout=60)
        settle_steps = [{"op": "wait_frame"}, {"op": "wait_frame"}, {"op": "wait_settled"}]
        call_steps = [{"op": "azmeet_reset"}] + settle_steps + [{"op": "azmeet_load_sample"}] + settle_steps + [{"op": "azmeet_demo_call", "room": "release-night"}] + settle_steps
        srv.op("run_e2e_tests", timeout=120, timeout_secs=120, tests=[{"name": "azmeet_android_call_screen", "steps": call_steps}])
        dev.settle(2.0)
        call_before = device_shot(s, "meet-call-before-camera")
        srv.op("run_e2e_tests", timeout=120, timeout_secs=120, tests=[{"name": "azmeet_android_camera_on", "steps": [{"op": "click", "selector": "#__azmeet_cam"}] + settle_steps}])
        dev.settle(5.0)
        call_cam = device_shot(s, "meet-call-camera-on")
        s.check("the camera switch of the call changes the picture (the own tile shows the camera or says why not)", q.sig_diff(call_cam, call_before) > q.SAME_BELOW,
                f"differs {q.sig_diff(call_cam, call_before):.3f}", required=False)
        s.check("the process is alive with the camera open", dev.alive(), f"pid {dev.pid() or '-'}")
        srv.op("run_e2e_tests", timeout=120, timeout_secs=120, tests=[{"name": "azmeet_android_microphone_on", "steps": [{"op": "click", "selector": "#__azmeet_mic"}] + settle_steps}])
        dev.settle(3.0)
        device_shot(s, "meet-call-microphone-on")
        s.check("the process is alive after the microphone switch (the emulator has no microphone)", dev.alive(), f"pid {dev.pid() or '-'}")
        srv.op("run_e2e_tests", timeout=120, timeout_secs=120, tests=[{"name": "azmeet_android_back_to_start", "steps": [{"op": "azmeet_reset"}] + settle_steps}])
        # A link of a room, opened the way another app opens it: a VIEW intent for azlin://meet/<room> through the system. The manifest's
        # filter (scheme azlin, host meet) hands it to AzMeet, the engine's open handler starts the room's lookup (a meeting server is not
        # reachable here: the screen changes to the room's opening and ends in a notice), and a link of another host is left alone.
        lobby = device_shot(s, "meet-before-link")
        dev.sh(f"am start -W -a android.intent.action.VIEW -d azlin://meet/a2h859hyqkfaa11nhzxfh3gd7f {dev.package}", timeout=60)
        dev.settle(5.0)
        opened = device_shot(s, "meet-after-link")
        s.check("an azlin://meet link of the system reaches the app: the screen changes (the room's lookup started)", q.sig_diff(opened, lobby) > q.SAME_BELOW,
                f"differs {q.sig_diff(opened, lobby):.3f}")
        said = [l for l in dev.adb("logcat", "-d", "-v", "threadtime", timeout=60).splitlines() if "[azmeet] not opened" in l]
        s.check("the open handler did not refuse the link", not said, said[0][-160:] if said else "")
        s.check("the process is alive after the link", dev.alive(), f"pid {dev.pid() or '-'}")
        # the manifest names the host: a drive link of the same scheme is not offered to AzMeet at all
        other = dev.sh(f"am start -W -a android.intent.action.VIEW -d azlin://drive/abc-def-ghj {dev.package}", timeout=60)
        s.check("a link of another host (azlin://drive) is not offered to AzMeet by the system", "unable to resolve" in other.lower() or "error" in other.lower(), other.strip()[:160])

    def box_of(selector):
        """The window-space box (logical px) of the node the server names, or None."""
        answer = srv.op("get_node_layout", selector=selector, timeout=30)
        box = find_key(answer, "screen_rect") or find_key(answer, "rect")
        return box if isinstance(box, dict) else None

    def keyboard_over_field(s, selector, what, text="hello"):
        """A real tap into the text field `selector`: the soft keyboard comes up, the typed text reaches the field (the engine's tree), and the
        field is above where the keyboard is (its bottom edge in the top 62 % of the window: a field under the keyboard cannot be seen typed into)."""
        at = tap_node(s, selector)
        s.check(f"the server names {what} with a box", bool(at), str(at))
        if not at:
            return
        dev.settle(2.0)
        up = dev.ime_shown()
        s.check(f"a tap on {what} raises the soft keyboard", up, "the window system says " + ("shown" if up else "hidden"))
        dev.sh(f"input text {text}")
        dev.settle(1.5)
        device_shot(s, "keyboard-typed-" + what.replace(" ", "-"))
        s.check(f"the typed text reaches {what} (the engine's tree)", tree_says(text), "")
        box = box_of(selector)
        height = find_key(srv.op("get_state"), "logical_height") or 0
        if box and height:
            bottom = box["y"] + box["height"]
            s.check(f"{what} is above the keyboard (bottom edge {bottom:.0f} of {height:.0f} dp)", bottom < height * 0.62, "", required=False)
        if dev.ime_shown():
            dev.back()
            dev.settle(1.0)

    def s_script_clock(s):
        """AzClock with real touches: the floating + opens the alarm editor (a page, not a window), its label field takes the keyboard, the page's
        own Back leaves it; the bottom bar's places change the page; the alarm switches are heard from beyond their track; the first start
        shows no developer's line. The phone's own Back key comes LAST (it finishes the activity until the Android Back path lands)."""
        # The notification right is asked for when the first alarm is armed (the sample's alarms arm at once) and its system dialog is a modal over the
        # app: in the audit of run 46947688844 every touch of the hit-slop check landed on the dialog's scrim and the check failed for it. The script grants
        # the right first, so what it checks is the app's; the dialog is the system's.
        dev.sh(f"pm grant {dev.package} android.permission.POST_NOTIFICATIONS")
        dev.settle(4.0)
        before = device_shot(s, "clock-before")
        engine_frame(s, "clock-engine-frame")
        dev.sh("uiautomator dump /sdcard/qa-ui.xml", timeout=60)
        xml = dev.sh("cat /sdcard/qa-ui.xml", timeout=60)
        dev.save_log("clock-ui.xml", xml)
        leaked = tree_says("AzulNotifications") or "AzulNotifications" in xml or "android_main" in xml
        s.check("the first start shows no developer's line (the notification service's reason)", not leaked,
                "the alarm list shows the platform's reason for not scheduling" if leaked else "")
        at = tap_node(s, "#__azclock_new")
        s.check("the server names the floating + with a box", bool(at), str(at))
        dev.settle(2.0)
        editor = device_shot(s, "clock-editor")
        s.check("a tap on + opens the alarm editor (the picture changes)", q.sig_diff(editor, before) > q.SAME_BELOW, f"differs {q.sig_diff(editor, before):.3f}")
        keyboard_over_field(s, "#__azclock_editor-label", "the alarm label field", "Gym")
        # the page's own Back (the app bar of the shell), not the phone's key: that one is the Android shell's
        left = tap_node(s, ".__azul-native-mobile-shell-back")
        s.check("the editor's app bar names its Back with a box", bool(left), str(left))
        dev.settle(1.5)
        back = device_shot(s, "clock-after-back")
        s.check("the editor's Back shows the list again (the floating + is there)", box_of("#__azclock_new") is not None,
                f"differs from before {q.sig_diff(back, before):.3f}, from the editor {q.sig_diff(back, editor):.3f}")
        for place, shot in (("Stopwatch", "clock-stopwatch"), ("Timer", "clock-timer"), ("Clock", "clock-world"), ("Alarm", "clock-alarms")):
            found = find_named(place)
            s.check(f"the bottom bar's '{place}' is named in the engine's tree with a position", bool(found), str(found))
            if found:
                dev.tap(*found)
                dev.settle(1.5)
                device_shot(s, shot)
        hit_slop(s)
        system_back_from_the_editor(s)

    def system_back_from_the_editor(s):
        """The phone's own Back key on the alarm editor (an app page) shows the list and keeps the app in front. Until the Android Back path is in
        the build the key finishes the activity from any page: the check is informational, and it is the last of the script (the app is gone
        after it)."""
        if not tap_node(s, "#__azclock_new"):
            return
        dev.settle(1.5)
        dev.back()
        dev.settle(2.0)
        shown = False
        if dev.foreground():
            try:
                shown = box_of("#__azclock_new") is not None
            except Exception:  # noqa: BLE001 - a server that went away with the activity
                shown = False
        s.check("the phone's Back key leaves the editor page and keeps the app in front", shown,
                "the app is still in front" if shown else "the activity finished (the Android Back path is not in this build)", required=False)

    def hit_slop(s):
        """The engine's touch hit-slop with real touches: a finger that lands beside the 36 x 20 dp track of an alarm's switch (inside the 48 dp
        square round it, outside the track) presses it (the app prints AZCLOCK_ALARM_SWITCH); one far from it presses nothing. The sample has
        three alarms (the app's e2e op: a phone has no command line); the SECOND alarm's switch is the one touched (the first one lies at the list's top edge)."""
        srv.op("azclock_load_sample", timeout=60)
        dev.settle(2.0)
        # the picture of the effective boxes (the switch drawn 36 x 20 dp, published and heard from at 48 x 48): the screen and the two dumps it is drawn from
        device_shot(s, "clock-hit-slop-before")
        dev.save_log("clock-hit-slop-a11y-tree.json", json.dumps(srv.op("get_accessibility_tree", timeout=90)))
        layout = srv.op("get_all_nodes_layout", timeout=60)
        dev.save_log("clock-hit-slop-nodes-layout.json", json.dumps(layout))

        def switches_of(o):
            """The boxes (dp) of every alarm switch in the server's layout answer, in document order."""
            if isinstance(o, dict):
                found = [o["rect"]] if isinstance(o.get("rect"), dict) and "__azclock_alarm-switch" in (o.get("classes") or []) else []
                for v in o.values():
                    found += switches_of(v)
                return found
            if isinstance(o, list):
                return [r for v in o for r in switches_of(v)]
            return []

        boxes = switches_of(layout)
        # the SECOND alarm's switch: the first one's top edge lies within 10 dp of the list's own top edge, and a scroller's edge cuts the touch hit-slop
        # (a touch above the list is not the list's), so a touch 10 dp above that switch is above the list, not above the switch
        sw = boxes[1] if len(boxes) > 1 else (boxes[0] if boxes else box_of(".__azclock_alarm-switch"))
        s.check("the server names an alarm's switch with a box", bool(sw), str(sw))
        if not sw:
            return
        scale = state.get("scale") or 1.0
        cx = int((sw["x"] + sw["width"] / 2) * scale)
        top, bottom = sw["y"], sw["y"] + sw["height"]
        for what, y, pressed in (("10 dp above the track", top - 10, True), ("10 dp under the track", bottom + 10, True),
                                 ("30 dp above the track (outside the 48 dp square)", top - 30, False)):
            mark = dev.now_mark()
            dev.tap(cx, int(y * scale))
            dev.settle(1.0)
            switched = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZCLOCK_ALARM_SWITCH", since=mark)
            s.check(f"a touch {what} {'presses the switch (the touch hit-slop)' if pressed else 'presses nothing'}", bool(switched) == pressed,
                    f"printed {switched}", required=pressed)
            if pressed and switched:
                # put it back for the next touch
                dev.tap(cx, int((top + sw["height"] / 2) * scale))
                dev.settle(1.0)
        device_shot(s, "clock-hit-slop")

    def s_script_calculator(s):
        """AzCalculator with real touches: 7 x 6 = on the keypad (the app prints AZCALC_DISPLAY), the Convert tab and its value field with
        the soft keyboard."""
        dev.settle(4.0)
        before = device_shot(s, "calculator-before")
        engine_frame(s, "calculator-engine-frame")
        mark = dev.now_mark()
        for key in ("7", "multiply", "6", "equals"):
            at = tap_node(s, f"#__azcalc_key-{key}")
            if not at:
                s.check(f"the server names the key {key} with a box", False, "")
                return
            time.sleep(0.5)
        dev.settle(1.0)
        shown = device_shot(s, "calculator-7x6")
        lines = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZCALC_DISPLAY", since=mark)
        s.check("real taps on 7 x 6 = show 42 (the app prints AZCALC_DISPLAY)", any("42" in l for l in lines[-3:]), f"printed {lines[-3:]}")
        # the display is a few glyphs on a large picture: the printed value above is the oracle, the picture only a second opinion
        s.check("the picture shows it", q.sig_diff(shown, before) > q.SAME_BELOW, f"differs {q.sig_diff(shown, before):.3f}", required=False)
        found = find_named("Convert")
        s.check("the mode tab 'Convert' is named in the engine's tree with a position", bool(found), str(found))
        if found:
            dev.tap(*found)
            dev.settle(2.0)
            device_shot(s, "calculator-convert")
            keyboard_over_field(s, "#__azcalc_conv-from-value", "the unit converter's value field", "5")
        found = find_named("Standard")
        if found:
            dev.tap(*found)
            dev.settle(1.5)
            device_shot(s, "calculator-standard-again")

    def s_script_reader(s):
        """AzReader with real touches: the sample book opens (the app's e2e op: a phone has no command line), the page fills the screen, a tap in
        the middle shows the toolbar and the slider, a tap on the right side turns the page, the slider's button opens the sheet of pages,
        a tap beside the sheet closes it."""
        dev.settle(3.0)
        srv.op("azreader_open_sample", timeout=60)
        srv.op("azreader_wait", timeout=90, **{"for": "chapter"})
        dev.settle(2.0)
        w, h = dev.dims
        opened = device_shot(s, "reader-page")
        engine_frame(s, "reader-engine-frame")
        s.check("the page fills the screen: no toolbar before the tap", box_of("#__azreader_toolbar") is None, "")
        mark = dev.now_mark()
        dev.tap(int(w * 0.5), int(h * 0.5))
        dev.settle(1.5)
        chrome = device_shot(s, "reader-controls-shown")
        s.check("a tap in the middle shows the toolbar and the slider", box_of("#__azreader_toolbar") is not None and box_of("#__azreader_slider") is not None, "")
        s.check("the picture changed (the controls are on it)", q.sig_diff(chrome, opened) > q.SAME_BELOW, f"differs {q.sig_diff(chrome, opened):.3f}")
        dev.tap(int(w * 0.86), int(h * 0.5))
        dev.settle(2.5)
        turned = device_shot(s, "reader-next-page")
        pages = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZREADER_PAGE", since=mark)
        s.check("a tap on the right side turns the page (the app prints AZREADER_PAGE)", len(pages) >= 1, f"printed {pages[-3:]}")
        s.check("the page's picture changed", q.sig_diff(turned, chrome) > q.SAME_BELOW, f"differs {q.sig_diff(turned, chrome):.3f}")
        track = box_of("#__azreader_slider")
        if track:
            scale = state.get("scale") or 1.0
            y = int((track["y"] + track["height"] / 2) * scale)
            dev.swipe(int((track["x"] + track["width"] * 0.1) * scale), y, int((track["x"] + track["width"] * 0.9) * scale), y, 400)
            dev.settle(2.5)
            sought = device_shot(s, "reader-slider-dragged")
            moved = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZREADER_PAGE", since=mark)
            s.check("dragging the slider goes to another place in the book (AZREADER_PAGE again)", len(moved) > len(pages), f"printed {moved[-3:]}", required=False)
            # A finger 12 dp under the 16 dp track (inside the 48 dp square the engine's touch hit-slop grows it to) drags it too.
            mark = dev.now_mark()
            under = int((track["y"] + track["height"] + 12) * scale)
            dev.swipe(int((track["x"] + track["width"] * 0.85) * scale), under, int((track["x"] + track["width"] * 0.15) * scale), under, 400)
            dev.settle(2.0)
            slid = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZREADER_PAGE", since=mark)
            s.check("a drag that starts 12 dp under the slider's track moves it (the touch hit-slop)", len(slid) >= 1, f"printed {slid[-3:]}", required=False)
        at = tap_node(s, "#__azreader_slider-contents")
        s.check("the server names the button beside the slider with a box", bool(at), str(at))
        dev.settle(2.0)
        sheet = device_shot(s, "reader-sheet")
        s.check("the button opens the sheet of pages and contents (and a scrim beside it)",
                box_of("#__azreader_strip") is not None and box_of("#__azreader_strip-scrim") is not None, "")
        tap_node(s, "#__azreader_strip-scrim")
        dev.settle(1.5)
        s.check("a tap beside the sheet closes it", box_of("#__azreader_strip") is None, "")


    def s_script_code(s):
        """AzCode on a phone: the first start opened the sample's main.rs; a REAL tap into the code raises the keyboard and places the caret on
        the lift, a REAL swipe scrolls and selects nothing, the input method types into the editor, the key row's keys press, the drawer opens
        over the editor and takes the keyboard down, the status bar's Problems opens the sheet. The app prints AZCODE_* lines (its stdout)."""
        dev.settle(12.0)        # the sample is written, listed and src/main.rs read by the first start
        log0 = dev.adb("logcat", "-d", "-v", "threadtime", timeout=60)
        device_shot(s, "code-first-look")
        engine_frame(s, "code-engine-first-look")
        opened = q.marker_values(log0, "AZCODE_OPENED")
        s.check("the first start opened the sample's src/main.rs (AZCODE_OPENED)", any(o.startswith("src/main.rs") for o in opened), f"printed {opened[-3:]}")
        s.check("the keyboard is down at the first look", not dev.ime_shown(), "")
        mark = dev.now_mark()
        at = tap_node(s, "#__azcode_editor")
        s.check("the server names the editor with a box", bool(at), str(at))
        dev.settle(2.0)
        up = dev.ime_shown()
        device_shot(s, "code-keyboard-up")
        carets = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZCODE_CARET", since=mark)
        s.check("a real tap into the code raises the soft keyboard", up, "the window system says " + ("shown" if up else "hidden"))
        s.check("the tap placed the caret on its lift (AZCODE_CARET)", bool(carets), f"printed {carets}")
        # looked at, not tapped: the middle of the row is a key
        row_answer = srv.op("get_node_layout", selector="#__azcode_key-row", timeout=30)
        row_box = find_key(row_answer, "screen_rect") or find_key(row_answer, "rect")
        s.check("the key row stands over the keyboard (the server names it with a box)", isinstance(row_box, dict) and row_box.get("height", 0) > 0, str(row_box))
        # a real pan over the code: the view scrolls, nothing is selected, the caret stays
        w, h = dev.dims
        mark = dev.now_mark()
        dev.swipe(int(w * 0.5), int(h * 0.45), int(w * 0.5), int(h * 0.25), 300)
        dev.settle(1.5)
        log = dev.adb("logcat", "-d", "-v", "threadtime", timeout=60)
        scrolled, moved = q.marker_values(log, "AZCODE_SCROLLED", since=mark), q.marker_values(log, "AZCODE_CARET", since=mark)
        device_shot(s, "code-swiped")
        s.check("a swipe over the code scrolls it (AZCODE_SCROLLED)", bool(scrolled), f"printed {scrolled}")
        s.check("a swipe over the code selects nothing and leaves the caret (no AZCODE_CARET)", not moved, f"printed {moved}")
        # a one-finger pan LEFT pans the code sideways (AzCode: rows AND columns pan past a slop; the long lines are reached that way; the line-number gutter is part of the view's own row and stays);
        # the app's marker carries the first column since master 48e1448dae (`AZCODE_SCROLLED <first line> <first column>`): the column check is REQUIRED; the pictures stay as the second witness
        # (tools/qa/region_diff.py: the gutter equal, the code region changed)
        mark = dev.now_mark()
        before_pan = device_shot(s, "code-before-pan-left")
        dev.swipe(int(w * 0.85), int(h * 0.30), int(w * 0.25), int(h * 0.30), 300)
        dev.settle(1.5)
        panned = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZCODE_SCROLLED", since=mark)
        after_pan = device_shot(s, "code-after-pan-left")
        column = scrolled_column(panned)
        s.check("a swipe LEFT over the code pans it sideways (AZCODE_SCROLLED <line> <column>: the column is more than 0)", column is not None and column > 0,
                f"printed {panned}" + ("" if column is not None else " (the app printed no column: a build before master 48e1448dae prints only the line)"))
        s.check("the picture of the code changed after the sideways pan", q.sig_diff(after_pan, before_pan) > q.SAME_BELOW, f"differs {q.sig_diff(after_pan, before_pan):.3f}", required=False)
        dev.swipe(int(w * 0.25), int(h * 0.30), int(w * 0.85), int(h * 0.30), 300)         # and back: the pictures after this step show the view the other steps expect
        dev.settle(1.0)
        # the input method types into the editor
        # the keys `adb shell input text` injects reach the engine as IME commits (a letter at a time)
        mark = dev.now_mark()
        dev.sh("input text hello")
        dev.settle(2.0)
        device_shot(s, "code-typed")
        edited = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZCODE_EDITED", since=mark)
        s.check("text typed reaches the editor: five letters, five edits (AZCODE_EDITED)", len(edited) >= 5, f"printed {edited}")
        # a real tap on a key of the row
        mark = dev.now_mark()
        key = tap_node(s, "#__azcode_key-2")
        dev.settle(1.5)
        pressed = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZCODE_KEY", since=mark)
        device_shot(s, "code-key-row")
        s.check("a tap on the braces key of the row presses it (AZCODE_KEY azcode-key-braces)", bool(key) and "azcode-key-braces" in pressed, f"at {key}, printed {pressed}")
        # the drawer over the editor: the keyboard goes down
        mark = dev.now_mark()
        button = tap_node(s, "#__azcode_drawer-button")
        dev.settle(2.0)
        drawer = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZCODE_DRAWER", since=mark)
        device_shot(s, "code-drawer")
        s.check("the top bar's button opens the drawer (AZCODE_DRAWER open)", bool(button) and drawer[-1:] == ["open"], f"at {button}, printed {drawer}")
        s.check("the keyboard goes down under the drawer", not dev.ime_shown(), "")
        dev.tap(int(w * 0.96), int(h * 0.5))        # the scrim's strip beside the drawer: its middle is under the drawer
        dev.settle(1.5)
        # the status bar's Problems: the panel as a sheet
        mark = dev.now_mark()
        problems = tap_node(s, "#__azcode_status-problems")
        dev.settle(2.0)
        panel = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZCODE_PANEL_TAB", since=mark)
        device_shot(s, "code-sheet")
        s.check("the status bar's Problems opens the panel at Problems (AZCODE_PANEL_TAB problems)", bool(problems) and "problems" in panel, f"at {problems}, printed {panel}")

        # the system BACK closes the topmost thing, ONE per press and never the app while something is open (the phone UI of the app, 2 Dec 2026: palette, drawer, sheet, find / go-to bars).
        # Required since the first run on the phone UI showed it (46953070151 on 06052fe90a, 2 Dec 2026: one press each): the nodes are named by the app's ids, `#__azcode_sheet` (the panel on a phone) and `#__azcode_drawer`.
        def node_present(selector):
            try:
                answer = srv.op("get_node_layout", selector=selector, timeout=30)
            except Exception:  # noqa: BLE001
                return False
            return isinstance(find_key(answer, "screen_rect") or find_key(answer, "rect"), dict)

        sheet_up = node_present("#__azcode_sheet")
        dev.back()
        dev.settle(1.5)
        device_shot(s, "code-after-back-sheet")
        s.check("the system BACK closes the sheet: one press, its node is gone, the app is still in front", sheet_up and not node_present("#__azcode_sheet") and dev.alive(),
                f"the sheet stood: {sheet_up}")
        tap_node(s, "#__azcode_drawer-button")
        dev.settle(2.0)
        drawer_up = node_present("#__azcode_drawer")
        dev.back()
        dev.settle(1.5)
        device_shot(s, "code-after-back-drawer")
        s.check("the system BACK closes the drawer: one press, its node is gone, the app is still in front", drawer_up and not node_present("#__azcode_drawer") and dev.alive(),
                f"the drawer stood: {drawer_up}")

    def s_script_notes(s):
        """AzNotes on a phone (a WRITING app on the widget family, WP-B): the first start has no data; the app's own op loads the sample (a phone has no
        command line); the page is the whole main view; a REAL tap into the text raises the soft keyboard; the frame ends where the keyboard begins (the
        status line stays in sight); the input method types into the page; the rail's last button, New page, makes a page; the drawer opens beside the rail
        and pushes the page aside; a row of the pages section opens its page and the drawer closes."""
        dev.settle(8.0)
        device_shot(s, "notes-first-start")
        engine_frame(s, "notes-engine-first-start")
        s.check("the keyboard is down at the first start", not dev.ime_shown(), "")
        loaded = srv.op("aznotes_load_sample", timeout=60)
        s.note(f"the sample op answered {json.dumps(loaded)[:160]}")
        dev.settle(5.0)
        device_shot(s, "notes-sample")
        s.check("the sample library is read: its first page is in the accessibility tree", tree_says("Offsite agenda"), "")
        height0 = (find_key(srv.op("get_state"), "logical_height") or 0)
        at = tap_node(s, "#__aznotes_note-body")
        if not at:
            w, h = dev.dims
            dev.tap(int(w * 0.5), int(h * 0.4))
        dev.settle(2.0)
        up = dev.ime_shown()
        device_shot(s, "notes-keyboard-up")
        s.check("a real tap into the page raises the soft keyboard", up, "the window system says " + ("shown" if up else "hidden"))
        # a phone has no standing status line: the page's own box is what ends where the keyboard begins
        footer = srv.op("get_node_layout", selector=".__azul-native-app-frame-body", timeout=30)
        box = find_key(footer, "screen_rect") or find_key(footer, "rect")
        bottom = (box["y"] + box["height"]) if isinstance(box, dict) else None
        s.check("the page stands above the keyboard (the frame ends where the keyboard begins)",
                bottom is not None and bool(height0) and bottom < height0 * 0.75, f"its bottom is at {bottom} dp, the window is {height0} dp high")
        dev.sh("input text hello")
        dev.settle(2.0)
        device_shot(s, "notes-typed")
        engine_frame(s, "notes-engine-typed")
        s.check("the typed text 'hello' is in the accessibility tree", tree_says("hello"), "")
        dev.back()
        dev.settle(1.0)
        s.check("Back takes the keyboard down", not dev.ime_shown(), "")
        # the rail's last button is New page (nearest the thumb)
        last = tap_node(s, ".__azul-native-sidebar-quick-button:last-child")
        s.note(f"the rail's last quick-access button is at {last}")
        dev.settle(2.0)
        device_shot(s, "notes-new-page")
        s.check("the rail's last button made a page (the location names it Untitled)", tree_says("Untitled"), "", required=False)
        # the drawer
        toggle = tap_node(s, ".__azul-native-sidebar-toggle")
        s.check("the server names the sidebar's toggle with a box", bool(toggle), str(toggle))
        dev.settle(2.0)
        device_shot(s, "notes-drawer")
        s.check("the drawer shows the library", tree_says("All pages") and tree_says("Collapse the sidebar"), "")
        row = find_named("Packing list")
        s.check("the pages section names the page 'Packing list'", bool(row), str(row))
        if row:
            dev.tap(*row)
            dev.settle(2.0)
        device_shot(s, "notes-page-chosen")
        # the rail keeps its own label, so the drawer is the state that has the toggle's "Collapse the sidebar"
        s.check("choosing a page closes the drawer", not tree_says("Collapse the sidebar"), "")
        # the page leaves the app: File's "..." -> Export as Markdown writes it into the app's folder and hands it to the system's share sheet
        mark = dev.now_mark()
        srv.op("toggle_tab_content", hidden=False)         # a writing app's phone starts with the ribbon folded
        dev.settle(1.0)
        # File is shown by the app's op: where the strip puts the pills of a window with a camera is the strip's, and a pill under the chevron
        # cannot be tapped by a finger (the strip's own check says so)
        shown = srv.op("aznotes_show_tab", index=0, timeout=30)
        file_pill = "\"success\":true" in json.dumps(shown).replace(" ", "")
        dev.settle(2.0)
        more = tap_node(s, ".__azul-native-location-more")
        s.check("File, the first tab, shows the location with its ... button", bool(file_pill) and bool(more), f"shown {file_pill}, more {more}")
        dev.settle(1.5)
        device_shot(s, "notes-file-sheet")
        export = find_named("Export as Markdown", role="PushButton") or find_named("Export as Markdown")
        s.check("File's sheet has Export as Markdown", bool(export), str(export))
        if export:
            dev.tap(*export)
            dev.settle(4.0)
        device_shot(s, "notes-share-sheet")
        focus = (dev.focus() or "").lower()
        s.check("the system's share sheet (the chooser) is the focused window", any(w in focus for w in ("chooser", "resolver", "sharesheet")), focus[:160], required=False)
        shared = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZNOTES_SHARED", since=mark)
        s.check("the page was handed to the share sheet (the app prints AZNOTES_SHARED <path> shown)", any(v.endswith(" shown") for v in shared), f"printed {shared}")
        dev.back()
        dev.settle(1.0)

    def s_script_tasks(s):
        """AzTasks on a phone (WP-B): the planned month and the board for a finger. The sample is loaded by the app's op, the month is shown by the layout op (a phone's
        ribbon has icons and no words), a REAL tap picks a busy day (its tasks stand under the grid), a REAL swipe through Android's input steps the month; then the
        board: one column under a switch, a real swipe steps the column (the engine's SwipeLeft / SwipeRight on the board) and the picture changes."""
        dev.settle(8.0)
        device_shot(s, "tasks-first-start")
        loaded = srv.op("aztasks_load_sample", timeout=60)
        s.note(f"the sample op answered {json.dumps(loaded)[:160]}")
        dev.settle(5.0)
        shown = srv.op("aztasks_show_layout", layout="month", timeout=60)
        s.check("the layout op shows the planned month", "\"success\":true" in json.dumps(shown).replace(" ", ""), json.dumps(shown)[:160])
        dev.settle(3.0)
        month = device_shot(s, "tasks-month")
        busy = tap_node(s, ".__aztasks_month-busy")
        s.check("a busy day of the month has a box a finger can tap", bool(busy), str(busy))
        dev.settle(2.0)
        picked = device_shot(s, "tasks-month-day-picked")
        s.check("a real tap on a busy day changes the picture (the day is picked, its tasks are listed)", q.sig_diff(picked, month) > q.SAME_BELOW, f"differs {q.sig_diff(picked, month):.3f}", required=False)
        w, h = dev.dims
        dev.swipe(w * 0.8, h * 0.4, w * 0.2, h * 0.4, 300)
        dev.settle(2.0)
        swiped = device_shot(s, "tasks-month-swiped-left")
        s.check("a real swipe to the left steps the month (the grid changes)", q.sig_diff(swiped, picked) > q.SAME_BELOW, f"differs {q.sig_diff(swiped, picked):.3f}", required=False)
        shown = srv.op("aztasks_show_layout", layout="board", timeout=60)
        s.check("the layout op shows the first list's board", "\"success\":true" in json.dumps(shown).replace(" ", ""), json.dumps(shown)[:160])
        dev.settle(3.0)
        todo = device_shot(s, "tasks-board")
        dev.swipe(w * 0.8, h * 0.55, w * 0.2, h * 0.55, 300)
        dev.settle(2.0)
        doing = device_shot(s, "tasks-board-swiped-left")
        s.check("a real swipe to the left shows the next column (the picture changes)", q.sig_diff(doing, todo) > q.SAME_BELOW, f"differs {q.sig_diff(doing, todo):.3f}", required=False)
        dev.swipe(w * 0.2, h * 0.55, w * 0.8, h * 0.55, 300)
        dev.settle(2.0)
        back = device_shot(s, "tasks-board-swiped-right")
        s.check("a real swipe to the right comes back to the first column", q.sig_diff(back, todo) < q.sig_diff(doing, todo), f"differs {q.sig_diff(back, todo):.3f} from the first, the second column differed {q.sig_diff(doing, todo):.3f}", required=False)
        # the list leaves the app: File's "..." -> Export as iCalendar writes the file and, once it landed, hands it to the system's share sheet
        mark = dev.now_mark()
        # Export is greyed while the shown list has no task: Scheduled (the month) has some
        srv.op("aztasks_show_layout", layout="month", timeout=60)
        dev.settle(2.0)
        # File is shown by the app's op: where the strip puts the pills of a window with a camera is the strip's
        shown = srv.op("aztasks_show_tab", index=0, timeout=30)
        file_pill = "\"success\":true" in json.dumps(shown).replace(" ", "")
        dev.settle(2.0)
        more = tap_node(s, ".__azul-native-location-more")
        s.check("File, the first tab, shows the location with its ... button", bool(file_pill) and bool(more), f"shown {file_pill}, more {more}")
        dev.settle(1.5)
        device_shot(s, "tasks-file-sheet")
        export = find_named("Export as iCalendar", role="PushButton") or find_named("Export as iCalendar")
        s.check("File's sheet has Export as iCalendar", bool(export), str(export))
        if export:
            dev.tap(*export)
            dev.settle(5.0)
        device_shot(s, "tasks-share-sheet")
        focus = (dev.focus() or "").lower()
        s.check("the system's share sheet (the chooser) is the focused window", any(w in focus for w in ("chooser", "resolver", "sharesheet")), focus[:160], required=False)
        shared = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZTASKS_SHARED", since=mark)
        s.check("the export was handed to the share sheet (the app prints AZTASKS_SHARED <path> shown)", any(v.endswith(" shown") for v in shared), f"printed {shared}")
        dev.back()
        dev.settle(1.0)

    def s_script_contacts(s):
        """AzContacts on a phone (WP-B): the sample is loaded by the app's op; the A-Z strip is a finger wide: a REAL finger down on it, dragged along it and lifted (the
        engine's touch events through Android's `input motionevent`) - the list follows the letter and the picture changes; a contact's sheet (the app's op stands in for the
        long press) has a Share row, which writes the card as a .vcf file and hands it to the system's share sheet."""
        dev.settle(8.0)
        device_shot(s, "contacts-first-start")
        loaded = srv.op("azcontacts_load_sample", timeout=60)
        s.note(f"the sample op answered {json.dumps(loaded)[:160]}")
        dev.settle(5.0)
        first = device_shot(s, "contacts-sample")
        s.check("the sample address book is read: its first contact is in the accessibility tree", tree_says("Amelie Becker"), "")
        strip = srv.op("get_node_layout", selector="#__azcontacts_contacts-jump", timeout=30)
        box = find_key(strip, "screen_rect") or find_key(strip, "rect")
        s.check("the A-Z strip has a box a finger can touch, at least 44 dp wide", isinstance(box, dict) and box.get("width", 0) >= 44, str(box))
        if isinstance(box, dict):
            scale = state.get("scale") or 1.0
            x = int((box["x"] + box["width"] / 2) * scale)
            top, height = int(box["y"] * scale), int(box["height"] * scale)
            y_first, y_second = top + int(height * 0.30), top + int(height * 0.60)
            dev.touch_down(x, y_first)
            dev.settle(1.0)
            down = device_shot(s, "contacts-strip-finger-down")
            dev.touch_move(x, y_second)
            dev.settle(1.0)
            dragged = device_shot(s, "contacts-strip-dragged")
            dev.touch_up(x, y_second)
            dev.settle(1.5)
            device_shot(s, "contacts-strip-lifted")
            s.check("a real finger down on the strip changes the picture (the letter is lit, the bubble shows)", q.sig_diff(down, first) > q.SAME_BELOW, f"differs {q.sig_diff(down, first):.3f}", required=False)
            s.check("dragging along the strip moves the list (the picture changes again)", q.sig_diff(dragged, down) > q.SAME_BELOW, f"differs {q.sig_diff(dragged, down):.3f}", required=False)
        mark = dev.now_mark()
        opened = srv.op("azcontacts_open_sheet", index=0, timeout=60)
        s.note(f"the sheet op answered {json.dumps(opened)[:160]}")
        dev.settle(2.0)
        device_shot(s, "contacts-sheet")
        # the ribbon has a tab named Share too: the sheet's row is below the strip
        share = find_named("Share", role="PushButton", min_y=400) or find_named("Share", min_y=400)
        s.check("the contact's sheet has a Share row (the platform has a share sheet)", bool(share), str(share))
        if share:
            dev.tap(*share)
            dev.settle(4.0)
        device_shot(s, "contacts-share-sheet")
        focus = (dev.focus() or "").lower()
        s.check("the system's share sheet (the chooser) is the focused window", any(w in focus for w in ("chooser", "resolver", "sharesheet")), focus[:160], required=False)
        shared = q.marker_values(dev.adb("logcat", "-d", "-v", "threadtime", timeout=60), "AZCONTACTS_SHARED", since=mark)
        s.check("the card was handed to the share sheet (the app prints AZCONTACTS_SHARED <uid> <path> shown)", any(v.endswith(" shown") for v in shared), f"printed {shared}")
        dev.back()
        dev.settle(1.0)

    scripts = {"paint": s_script_paint, "writer": s_script_writer, "maps": s_script_maps, "meet": s_script_meet, "code": s_script_code, "clock": s_script_clock, "calculator": s_script_calculator, "reader": s_script_reader, "notes": s_script_notes, "tasks": s_script_tasks, "contacts": s_script_contacts}
    if args.script and args.platform == "android":
        run.step(f"e40-script-{args.script}", f"the scripted check of the {args.script} app", scripts[args.script])

    full_step = run.step if not args.audit_only else (lambda *_a, **_k: None)   # the rest of the session is for AzWidgets

    # ---- touch (BEFORE the scenarios: they scroll the page to its end, where a swipe up has nothing left to scroll)
    def s_touch(s):
        srv.op("scroll_into_view", text="Azul Widget Showcase", block="start", behavior="instant")
        srv.op("wait_frame")
        dev.settle(1.0)
        before = device_shot(s, "before-touch-swipe")
        w, h = dev.dims
        try:
            st0 = srv.op("get_scroll_states")
        except Exception as e:  # noqa: BLE001
            st0 = {"error": str(e)}
        (run.logs_dir / "scroll-before.json").write_text(json.dumps(st0), encoding="utf-8")
        # the server's coordinates are the window's logical pixels
        s.note("window: " + json.dumps(srv.op("get_state"))[:200])
        x, y0, y1 = w * 0.5, h * 0.7, h * 0.3
        scale = args.logical_scale or state.get("scale") or 1.0
        answers = []                       # what the server said to every touch op: kept, so that a swipe that does not scroll can be read afterwards
        answers.append(("touch_start", srv.op("touch_start", id=1, x=x / scale, y=y0 / scale)))
        answers.append(("wait_frame", srv.op("wait_frame")))
        for k in range(1, 9):
            answers.append(("touch_move", srv.op("touch_move", id=1, x=x / scale, y=(y0 + (y1 - y0) * k / 8) / scale)))
            answers.append(("wait_frame", srv.op("wait_frame")))           # one move per frame: the engine reads the touch STATE once a frame
        answers.append(("touch_end", srv.op("touch_end", id=1)))
        answers.append(("wait_frame", srv.op("wait_frame")))
        (run.logs_dir / "touch-answers.json").write_text(json.dumps({"scale": scale, "from": [x / scale, y0 / scale], "to": [x / scale, y1 / scale],
                                                                      "answers": [{"op": o, "answer": a} for o, a in answers]}), encoding="utf-8")
        dev.settle(1.5)
        after = device_shot(s, "after-touch-swipe")
        # The server's touch ops only rewrite the window's touch state: the engine turns that into touch CALLBACKS. The one-finger pan that scrolls a
        # page exists in the shells' real-finger paths (the Android shell's drain_input, the iOS touches), so an in-process swipe scrolls nothing on
        # any platform (found by the Android shell agent): informational. The real finger of this step is the adb swipe below.
        s.check("an in-process touch swipe scrolls the page (it does not by design: the pan lives in the shells' finger paths)", q.sig_diff(after, before) > q.SAME_BELOW,
                f"differs {q.sig_diff(after, before):.3f}", required=False)
        st1 = srv.op("get_scroll_states")
        (run.logs_dir / "scroll-after.json").write_text(json.dumps(st1), encoding="utf-8")
        s.check("the scroll states changed", st1 != st0, "", required=False)
        if st1 == st0:
            # the touch path did nothing: does the engine scroll at all? (the server's own scroll op on the page's scroller)
            try:
                states = la.scroll_states(st1)
                page = next((x for x in states if x.get("max_scroll_y", 0) > 100), None)
                if page:
                    srv.op("scroll_node_by", node_id=page["node_id"], delta_x=0.0, delta_y=300.0)
                    srv.op("wait_frame")
                    moved = la.scroll_states(srv.op("get_scroll_states")) != states
                    s.check("the server's own scroll op moves the page (the engine scrolls; only the touch path does not)", moved,
                            f"scroller node {page['node_id']}, scroll_y {page.get('scroll_y')}", required=False)
            except Exception as ex:  # noqa: BLE001
                s.note(f"scroll_node_by: {str(ex)[:120]}")
        if args.platform == "android":
            # a real finger through the OS: up (the page scrolls down), then down again (it comes back)
            # the finger goes down in the page's MARGIN (x 4 % of the width: left of the cards), not at the middle of the screen: the page changed on 2 Dec 2026 and a swipe that starts at
            # (50 %, 70 %) lands on the Inputs card's SLIDER, which takes the touch (its thumb moved, the page did not: e05 failed in runs 46926669367 and 46948032295)
            # AzCode (2 Dec 2026, its agent's note on run 46964421327): the sample is 23 lines, so a margin swipe moves it by a few lines (the picture differs 0.015 / 0.009, under SAME_BELOW); the app's own
            # swipe check (AZCODE_SCROLLED, and the sideways pan with its column) is the REQUIRED one there: this generic picture check is informational for it
            short_sample = args.script == "code" or str(getattr(args, "package", "") or "").endswith("AzCode")
            # a page that fits the screen has nothing to scroll (AzMeet's start page, AzCalendar's day): the swipe checks are for pages that scroll
            try:
                page_scrolls = any(x.get("max_scroll_y", 0) > 100 for x in la.scroll_states(st0))
            except Exception:  # noqa: BLE001
                page_scrolls = True
            if not page_scrolls:
                s.note("the page has nothing to scroll (no scroller with more than 100 px of range): the swipe checks are informational")
                short_sample = True
            # AzCalendar: the left 4 % of the width is the sidebar rail (it does not scroll); its day grid starts right of it, so the finger goes down on the grid
            on_calendar = str(getattr(args, "package", "") or "").endswith("AzCalendar")
            sx = w * (0.6 if on_calendar else 0.04)
            # The finger stays on the scroller for both swipes. AzCalendar's day grid fills the lower half of the window only (the
            # band, the notice and the navigation row are above it), so its swipes run between 85 % and 55 % of the height. A swipe
            # that starts above the grid scrolls nothing. The grid is nearly one color, so the picture hardly differs after a scroll:
            # the scroller's own offset counts as well.
            y_start, y_end = (0.85, 0.55) if on_calendar else (0.7, 0.3)

            def page_offset():
                try:
                    return max((x.get("scroll_y", 0) or 0) for x in la.scroll_states(srv.op("get_scroll_states")))
                except Exception:  # noqa: BLE001
                    return None

            def swipe_traced(label, x1, y1, x2, y2):
                """The adb swipe and the 1.5 s after it, with the scroll offsets of every scroller read every 100 ms (the server answers at the
                engine's frames): logs/swipe-<label>-trace.json says WHICH node moved, how far and when. Run 48023826638 (the tab strip's finger
                hit test, cc63119589): the page scrolled 74 dp of a 366 dp swipe, and the swipe back moved nothing; a final offset cannot tell
                a pan that stopped early from one that was sprung back."""
                samples, stop, t0 = [], threading.Event(), time.time()

                def poll():
                    while not stop.is_set():
                        try:
                            states = la.scroll_states(srv.op("get_scroll_states"))
                            moved = {str(x.get("node_id")): round(x.get("scroll_y", 0) or 0, 1) for x in states if (x.get("scroll_y", 0) or 0) or (x.get("max_scroll_y", 0) or 0) > 0}
                            samples.append([round(time.time() - t0, 2), moved])
                        except Exception as ex:  # noqa: BLE001
                            samples.append([round(time.time() - t0, 2), {"error": str(ex)[:80]}])
                        stop.wait(0.1)

                poller = threading.Thread(target=poll, daemon=True)
                poller.start()
                dev.swipe(x1, y1, x2, y2, 350)
                swiped = round(time.time() - t0, 2)
                dev.settle(1.5)
                stop.set()
                poller.join(timeout=5)
                (run.logs_dir / f"swipe-{label}-trace.json").write_text(json.dumps({"swipe_returned_at": swiped, "samples": samples}), encoding="utf-8")
                s.note(f"the adb swipe {label}: `input swipe` returned after {swiped} s (350 ms asked: it waits for the app after every event it injects)")
                return swiped

            offset0 = page_offset()
            swipe_traced("up", sx, h * y_start, sx, h * y_end)
            down = device_shot(s, "after-adb-swipe-up")
            offset1 = page_offset()
            moved_down = offset0 is not None and offset1 is not None and offset1 - offset0 > 20
            s.check("an adb swipe up (a real touch through Android's input) scrolls the page", q.sig_diff(down, after) > q.SAME_BELOW or moved_down,
                    f"differs {q.sig_diff(down, after):.3f}, offset {offset0} -> {offset1}", required=not short_sample)
            swipe_traced("back", sx, h * y_end, sx, h * y_start)
            back = device_shot(s, "after-adb-swipe-back")
            offset2 = page_offset()
            moved_back = offset1 is not None and offset2 is not None and offset1 - offset2 > 20
            s.check("an adb swipe down scrolls it back", q.sig_diff(back, down) > q.SAME_BELOW or moved_back,
                    f"differs {q.sig_diff(back, down):.3f}, offset {offset1} -> {offset2}", required=not short_sample)

            def page_room():
                """-> the largest range of any scroller (the page's) in dp, or None."""
                try:
                    return max((x.get("max_scroll_y", 0) or 0) for x in la.scroll_states(srv.op("get_scroll_states")))
                except Exception:  # noqa: BLE001
                    return None

            # the distance a finger that follows its whole path carries the page: the path less the touch slop (8 dp), or the room the page has
            path_dp = h * abs(y_start - y_end) / scale
            room = page_room()
            # required where the finger's scroller is known to be the page's (AzWidgets, AzCalendar); the other apps may scroll a box of their own under the finger
            path_required = not short_sample and str(getattr(args, "package", "") or "").endswith(("AzWidgets", "AzCalendar"))
            if offset0 is not None and offset1 is not None and offset2 is not None and room:
                s.check("the adb swipe up carries the page the whole path of the finger (the lift is the end of the path)", followed_the_path(offset1 - offset0, path_dp, room - offset0),
                        f"offset {offset0:.1f} -> {offset1:.1f}: {offset1 - offset0:.1f} dp of the {path_allowed(path_dp, room - offset0):.1f} dp the path allows", required=path_required)
                s.check("the adb swipe down carries it back the whole path", followed_the_path(offset1 - offset2, path_dp, offset1),
                        f"offset {offset1:.1f} -> {offset2:.1f}: {offset1 - offset2:.1f} dp of the {path_allowed(path_dp, offset1):.1f} dp the path allows", required=path_required)

            def paced_swipe(label, x1, y1, x2, y2, steps=12):
                """A finger the app cannot outrun: DOWN, `steps` MOVEs and UP, each its own `input motionevent` (one adb process per event; the
                OS hands an event on only when the app has handled the one before). `input swipe` injects its moves in a loop that ends at the
                swipe's 350 ms: on an emulator whose frames take a second it sends one move, or none, and the page moves as far as that one jump."""
                t0, stamps = time.time(), []
                dev.touch_down(x1, y1)
                stamps.append(["down", round(time.time() - t0, 2)])
                for k in range(1, steps + 1):
                    dev.touch_move(x1, y1 + (y2 - y1) * k / steps)
                    stamps.append([f"move{k}", round(time.time() - t0, 2)])
                dev.touch_up(x2, y2)
                stamps.append(["up", round(time.time() - t0, 2)])
                dev.settle(1.5)
                offset = page_offset()
                (run.logs_dir / f"paced-{label}-trace.json").write_text(json.dumps({"stamps": stamps, "offset_after": offset}), encoding="utf-8")
                return offset

            room = page_room() or room
            offset3 = paced_swipe("up", sx, h * y_start, sx, h * y_end)
            if offset2 is not None and offset3 is not None and room:
                s.check("a paced finger drag up (every move its own event) carries the page the whole path", followed_the_path(offset3 - offset2, path_dp, room - offset2),
                        f"offset {offset2:.1f} -> {offset3:.1f}: {offset3 - offset2:.1f} dp of the {path_allowed(path_dp, room - offset2):.1f} dp the path allows", required=path_required)
            offset4 = paced_swipe("back", sx, h * y_end, sx, h * y_start)
            if offset3 is not None and offset4 is not None:
                s.check("a paced finger drag down brings it back the whole path", followed_the_path(offset3 - offset4, path_dp, offset3),
                        f"offset {offset3:.1f} -> {offset4:.1f}: {offset3 - offset4:.1f} dp of the {path_allowed(path_dp, offset3):.1f} dp the path allows", required=path_required)

    full_step("e05-touch", "in-process touch events as a swipe (and on Android a real one through adb)", s_touch)

    # ---- the scenario files
    for i, path in enumerate(args.scenario or []):
        name = Path(path).stem

        def s_scenario(s, path=path, name=name, i=i):
            if i > 0 and fresh_app_per_scenario():
                # the file before left its state in the page (tab_touch_phone.json ends with Pixel 8 selected: the click of tab_label_frames.json on "Pixel 8" then changed nothing): a fresh process
                # per file, as the matrix harness gives every file
                if args.platform == "android":
                    dev.sh(f"am force-stop {args.package}")
                    dev.home()
                    time.sleep(2.0)
                launch_app()
                t_front = dev.wait_for_front(timeout=args.first_frame_timeout)
                s.check("a fresh start of the app for this scenario file shows a frame", t_front is not None, f"after {t_front:.1f} s" if t_front is not None else "no frame")
                took, answer0 = srv.ready(args.server_timeout)
                s.check("the debug server answers after the fresh start", took is not None, f"after {took:.1f} s" if took is not None else f"never: {answer0}")
                dev.settle(2.0)
            tests = json.loads(Path(path).read_text(encoding="utf-8"))
            if isinstance(tests, dict):
                tests = tests.get("tests", [tests])
            # `timeout` is OUR wait for the answer; `timeout_secs` is what the server waits for the window's thread (30 s unless the request says
            # otherwise: a 70-step scenario on a software-GL window or a slow emulator took longer and answered "Timeout waiting for response")
            answer = srv.op("run_e2e_tests", timeout=240, timeout_secs=240, tests=tests)
            (run.logs_dir / f"scenario-{name}.json").write_text(json.dumps(answer, indent=2), encoding="utf-8")
            # the pictures the take_screenshot steps answered with (base64 PNGs in the answer), as files in order
            for k, png in enumerate(scenario_pictures(answer)):
                (run.logs_dir / f"scenario-{name}-shot-{k:03d}.png").write_bytes(base64.b64decode(png))
            if qa_extra_env():
                # the knobs asked for (AZ_QA_EXTRA_ENV) print lines: the log of the run, filtered to the [reconcile] lines on Android (iOS: console-N.err.txt holds them all)
                if args.platform == "android":
                    text = dev.adb("logcat", "-d", "-v", "threadtime", timeout=120)
                    dev.save_log(f"reconcile-{name}.txt", "\n".join(l for l in text.splitlines() if "[reconcile]" in l))
                    # what the engine's keyring and the app say about the device key: the way back when an identity never loads
                    dev.save_log(f"keyring-{name}.txt", "\n".join(l for l in text.splitlines() if "[keyring]" in l or "[azmeet]" in l))
            data = answer.get("data") if isinstance(answer, dict) else None
            results = (data or {}).get("results") if isinstance(data, dict) else None
            if results is None and isinstance(data, dict) and isinstance(data.get("value"), dict):
                results = data["value"].get("results")
            s.check("the server ran the scenario", results is not None, json.dumps(answer)[:200] if results is None else f"{len(results)} test(s)")
            by_name = {t.get("name"): t for t in tests if isinstance(t, dict)}
            for r in results or []:
                steps = r.get("steps") or []
                bad = [st for st in steps if st.get("status") not in ("pass", "ok")]
                if not steps and not_applicable_here(by_name.get(r.get("name")), args.platform):
                    s.check(f"test {r.get('name', '?')[:70]}", True, f"not applicable on {args.platform}: only_on {by_name[r.get('name')].get('only_on')} (0 steps ran)")
                    continue
                s.check(f"test {r.get('name', '?')[:70]}", r.get("status") == "pass",
                        f"{len(steps)} steps" + (f"; first failing: {json.dumps(bad[0])[:240]}" if bad else ""))
            dev.settle(1.0)
            device_shot(s, f"after-{name}")

        full_step(f"e{10 + i}-scenario-{name}", f"the scenario file {path} through the server", s_scenario)

    # ---- AzCalendar's day grid after each action: the harness puts the offset at a known place ONCE, then only reads
    def s_grid_after_actions(s):
        x, y, how = dev.tap_label("Cancel")
        if x is not None:
            s.note(f"the event editor of the scenario before is left with Cancel ({how})")
            dev.settle(1.5)
        srv.op("azcal_reset")
        srv.op("wait_frame")
        dev.settle(1.0)
        st = grid_now()
        s.check("the day grid is among the scrollers", st is not None, "get_scroll_states names no scroller" if st is None else "")
        if st is None:
            return
        target = min(300.0, float(st.get("max_scroll_y", 0.0)) / 2.0)
        srv.op("scroll_node_to", node_id=st["node_id"], x=0.0, y=target, timeout=30)
        srv.op("wait_frame")
        dev.settle(0.5)
        base = grid_now()
        readings = [("set by the harness", float(base.get("scroll_y", 0.0)) if base else -1.0)]
        s.note(f"the harness set the offset to {target:.1f} dp and read {readings[0][1]:.1f} dp (node {base.get('node_id') if base else None})")
        s.check("the harness's own scroll arrives (the base of the readings below)", abs(readings[0][1] - target) < 2.0, f"set {target:.1f}, read {readings[0][1]:.1f}")

        def after_action(label, act, required):
            act()
            try:
                srv.op("wait_settled", timeout_ms=3000, timeout=15)
            except Exception as e:  # noqa: BLE001
                s.note(f"wait_settled: {str(e)[:100]}")
            srv.op("wait_frame")
            dev.settle(1.0)
            now = grid_now()
            value = float(now.get("scroll_y", 0.0)) if now else -1.0
            s.note(f"after {label}: offset {value:.1f} dp of {float(now.get('max_scroll_y', 0.0)) if now else 0.0:.1f} (node {now.get('node_id') if now else None})")
            moved = abs(value - readings[0][1]) > 1.5
            s.check(f"the grid keeps its offset after {label}", not moved, f"{readings[0][1]:.1f} dp before, {value:.1f} dp after", required=required)
            return value

        after_action("ten seconds without input", lambda: time.sleep(10.0), True)
        after_action("events are loaded (a rebuild with new data)", lambda: srv.op("azcal_load_many", count=3), True)
        after_action("the View tab and back to the Home tab", lambda: (srv.op("azcal_tab", index=2), srv.op("wait_frame"), srv.op("azcal_tab", index=1)), True)
        # a selected event opens the bottom pane: the grid gets shorter, and the app may reveal the event: informational
        after_action("an event is selected (the bottom pane opens)", lambda: srv.op("azcal_select_event", title="Team standup"), False)
        srv.op("azcal_reset")
        srv.op("wait_frame")

    if calendar_on_android:
        full_step("e19-day-grid-offset-after-each-action", "AzCalendar's day grid: the offset read after ten idle seconds, a data load, a tab change and a selection", s_grid_after_actions)

    # ---- AZ_QA_PROBES=hover: touch has no hover (Android: real taps through adb)
    def s_probe_hover(s):
        """TOUCH HAS NO HOVER (TABS' 4cd461bdf9, main's request 2026-11-28): after a FINGER's tap the tapped control must not keep its hover face, a MOUSE keeps it (Lift::is_a_finger_tap).
        The Reset button of AzWidgets' form (`#form-reset`: a plain button that does nothing visible but empty the form), three pictures of the device: at rest; after a finger tap (`input tap`) and 3 s; after
        a mouse click (`input mouse tap`, the tool type of a mouse) and 3 s. The button's box (device pixels, the element's own screen rect) and the taps go into logs/hover-probe.json;
        tools/qa/region_diff.py compares the pictures offline: finger == rest and mouse != rest is the pass (when mouse == rest too the hover face is not visible on this button and the probe says nothing)."""
        selector = "#form-reset"
        srv.op("scroll_into_view", selector=selector, block="center", behavior="instant")
        srv.op("wait_frame")
        dev.settle(1.5)
        answer = srv.op("get_node_layout", selector=selector, timeout=30)
        box = find_key(answer, "screen_rect")
        s.check("the server names the button with a screen box", isinstance(box, dict), f"{selector}: {json.dumps(answer)[:200]}")
        if not isinstance(box, dict):
            return
        scale = state.get("scale") or 1.0
        cx, cy = int((box["x"] + box["width"] / 2) * scale), int((box["y"] + box["height"] / 2) * scale)
        pad = int(6 * scale)                                # the button's shadow and border
        region = [int(box["x"] * scale) - pad, int(box["y"] * scale) - pad, int(box["width"] * scale) + 2 * pad, int(box["height"] * scale) + 2 * pad]
        rest = device_shot(s, "hover-rest")
        dev.tap(cx, cy)
        dev.settle(3.0)
        finger = device_shot(s, "hover-after-finger-tap")
        dev.sh(f"input mouse tap {cx} {cy}")
        dev.settle(3.0)
        mouse = device_shot(s, "hover-after-mouse-tap")
        dev.save_log("hover-probe.json", json.dumps({"selector": selector, "tap": [cx, cy], "region_x_y_w_h": region, "scale": scale,
                                                    "pictures": ["hover-rest", "hover-after-finger-tap", "hover-after-mouse-tap"]}, indent=2))
        s.note(f"tap at ({cx}, {cy}), the button's region (x, y, w, h) {region}; the whole pictures differ: finger from rest {q.sig_diff(finger, rest):.3f}, mouse from rest {q.sig_diff(mouse, rest):.3f}; "
               "the offline comparison is tools/qa/region_diff.py")

    if "hover" in qa_probes() and args.platform == "android":
        full_step("e20-probe-touch-has-no-hover", "a finger's tap and a mouse click on a plain button, three pictures (touch has no hover)", s_probe_hover)

    # ---- AZ_QA_PROBES=heldpull: a finger that pulls on a tab panel and HOLDS (Android: a real finger through `input motionevent`)
    def s_probe_heldpull(s):
        """TABS' FLIP CHIP (2 Dec 2026): a vertical pull on the tab panel of AzWidgets (`#touch-panel-text` inside the section captioned 'A vertical swipe on the panel flips to the next / previous tab')
        shows a chip with the next tab's name from 16.4 dp of travel and flips the tab at 64 dp (8 dp slop + 56): next = the finger UP. On a fresh start the page is on 'Home'. Two pulls with ONE finger each,
        held still for a moment before every picture (a fast lift flips early): A = 100 px (38 dp) held, then let go (the panel springs back, 'Home panel' stays); B = 200 px (76 dp) held (the tab has flipped,
        'Share panel') and let go (it stays). Pictures: heldpull-rest, -short-held, -short-released, -past-held, -past-released; the box, the way and the numbers go into logs/heldpull-probe.json."""
        caption, selector = "A vertical swipe on the panel flips to the next / previous tab", "#touch-panel-text"
        dev.sh(f"am force-stop {args.package}")                  # a fresh process: the page starts on its first tab
        dev.home()
        time.sleep(2.0)
        launch_app()
        t_front = dev.wait_for_front(timeout=args.first_frame_timeout)
        took, answer0 = srv.ready(args.server_timeout)
        s.check("a fresh start of the app shows a frame and the debug server answers", t_front is not None and took is not None, "" if took is not None else f"server: {answer0}")
        dev.settle(2.0)
        try:
            srv.op("scroll_into_view", text=caption, block="center", behavior="instant")
            srv.op("wait_frame")
        except Exception as e:  # noqa: BLE001
            s.note(f"scroll_into_view: {str(e)[:120]}")
        dev.settle(1.5)
        answer = srv.op("get_node_layout", selector=selector, timeout=30)
        box = find_key(answer, "screen_rect") or find_key(answer, "rect")
        s.check(f"the server names the panel's paragraph ({selector}) with a box", isinstance(box, dict), json.dumps(answer)[:200], required=False)
        if not isinstance(box, dict):
            return
        scale = state.get("scale") or 1.0
        plan = held_pull_plan(box, scale)
        s.check("the finger's whole way stays inside the panel", plan["inside"], f"box {box}, from {plan['down']} to {(plan['past'] or plan['short'])[-1]}", required=False)

        def shows(text):
            try:
                return bool(find_key(srv.op("find_node_by_text", text=text, timeout=30), "found"))
            except Exception:  # noqa: BLE001
                return False

        def pull(points, hold_shot=None):
            for x, y in points:
                dev.touch_move(x, y)
                time.sleep(0.25)
            dev.settle(0.5)                                   # held still: no fling
            return device_shot(s, hold_shot) if hold_shot else None

        rest = device_shot(s, "heldpull-rest")
        s.check("at rest the panel shows 'Home panel'", shows("Home panel"), "", required=False)
        dev.touch_down(*plan["down"])
        held_short = pull(plan["short"], "heldpull-short-held")
        home_held = shows("Home panel")
        dev.touch_up(*plan["short"][-1])
        dev.settle(1.5)
        released = device_shot(s, "heldpull-short-released")
        s.check("a pull of 100 px (38 dp), held and let go, leaves the tab as it was: 'Home panel'", home_held and shows("Home panel"), f"held: {home_held}", required=False)
        dev.touch_down(*plan["down"])
        held_past = pull(plan["short"] + plan["past"], "heldpull-past-held")
        flipped_held = shows("Share panel")
        dev.touch_up(*plan["past"][-1])
        dev.settle(1.5)
        after = device_shot(s, "heldpull-past-released")
        flipped = shows("Share panel")
        s.check("a pull past 64 dp flips the tab while the finger is still down: 'Share panel'", flipped_held, "", required=False)
        s.check("after the finger is lifted the panel stays on 'Share panel'", flipped, "", required=False)
        numbers = {"short_held_from_rest": q.sig_diff(held_short, rest), "short_released_from_rest": q.sig_diff(released, rest),
                   "past_held_from_rest": q.sig_diff(held_past, rest), "past_released_from_past_held": q.sig_diff(after, held_past)}
        dev.save_log("heldpull-probe.json", json.dumps({"selector": selector, "box": box, "scale": scale, "plan": plan, "numbers": numbers,
                                                       "pictures": ["heldpull-rest", "heldpull-short-held", "heldpull-short-released", "heldpull-past-held", "heldpull-past-released"]}, indent=2))
        s.note("the whole pictures differ: " + ", ".join(f"{k} {v:.3f}" for k, v in numbers.items()) + "; the chip is read from the pictures (a small label at the panel's bottom edge, an up arrow and the next tab's name)")

    if "heldpull" in qa_probes() and args.platform == "android":
        full_step("e21-probe-held-pull-on-the-tab-panel", "a finger that pulls on the tab panel and holds: the flip chip, the flip, the spring back (five pictures)", s_probe_heldpull)

    # ---- the server survives the lifecycle
    def s_lifecycle(s):
        if args.platform == "android":
            dev.rotate(1)
            dev.settle(3.0)
            device_shot(s, "landscape")
            try:
                s.note("state in landscape: " + json.dumps(srv.op("get_state"))[:240])
                s.check("the server answers in landscape", True)
            except Exception as e:  # noqa: BLE001
                s.check("the server answers in landscape", False, str(e)[:160])
            dev.rotate(0)
            dev.settle(3.0)
            dev.home()
            time.sleep(10)
            dev.resume()
            t = dev.wait_for_front(timeout=30)
            s.check("back in front after 10 s in the background", t is not None, f"after {t:.1f} s" if t is not None else "no")
        else:
            dev.open_other_app()
            time.sleep(10)
            dev.launch(cold=False)
            t = dev.wait_for_front(timeout=30)
            s.check("back in front after 10 s in the background", t is not None, f"after {t:.1f} s" if t is not None else "no")
        dev.settle(1.5)
        device_shot(s, "after-lifecycle")
        try:
            srv.op("get_state", timeout=15)
            s.check("the server still answers", True)
        except Exception as e:  # noqa: BLE001
            s.check("the server still answers", False, str(e)[:160])

    full_step("e50-lifecycle-with-the-server", "rotation and ten seconds in the background with the server running", s_lifecycle)

    # ---- keyboard
    FIELD_ROLES = ("MultilineTextInput", "TextInput", "TextField", "SearchField")

    def first_field_name():
        """The name of the first text FIELD (a field's role, not the label above it that carries the same name) of the engine's accessibility tree, or None."""
        for n in la.a11y_nodes(srv.op("get_accessibility_tree", timeout=90)):
            if n.get("role") in FIELD_ROLES and n.get("bounds") and n.get("name"):
                return n["name"]
        return None

    def s_keyboard(s):
        # AzCalendar and AzMeet have no field on a page of their own: the one of the search bar stands in the Home tab (tab 1), which the scenarios before may have left
        package = str(getattr(args, "package", "") or "")
        tab_op = "azcal_tab" if package.endswith("AzCalendar") else "azmeet_tab" if package.endswith("AzMeet") else None
        if package.endswith("AzCalendar") and args.platform == "android":
            # the last scenario leaves the event editor open (a pushed view of its own): Cancel leaves it, and the keyboard goes with it
            x, y, how = dev.tap_label("Cancel")
            if x is not None:
                s.note(f"the event editor of the scenario before is left with Cancel ({how})")
                dev.settle(1.5)
        if tab_op and not first_field_name():
            try:
                srv.op(tab_op, index=1)
                srv.op("wait_frame")
                dev.settle(1.0)
                s.note("no text field on the page: the Home tab, which holds the search bar, is brought forward")
            except Exception as e:  # noqa: BLE001
                s.note(f"{tab_op}: {e}")
        if package.endswith("AzWorkspace") and not first_field_name():
            # the install wizard has no text field on any page of its own that a phone shows first: its pages are buttons, choices and a path
            s.note("AzWorkspace: the wizard's welcome page has no text field, so there is no keyboard to raise")
            return
        # AzWidgets' field is named TextInput; any other app's own first field is used (AzMaps: 'Search places'): the step no longer fails for an app that has no field of that name
        field_name = "TextInput"
        if not (find_named("TextInput", "MultilineTextInput") or find_named("TextInput", "TextInput")):
            field_name = first_field_name() or "TextInput"
            if field_name != "TextInput":
                s.note(f"no field named TextInput: the app's first text field is '{field_name}'")
        # the scenarios before scrolled the page about: put the field on the screen first (an off-screen node has no position)
        try:
            srv.op("scroll_into_view", text=field_name, block="center", behavior="instant")
            srv.op("wait_frame")
            dev.settle(1.0)
        except Exception as e:  # noqa: BLE001
            s.note(f"scroll_into_view: {e}")
        if args.platform == "android":
            # a real touch through Android's input, at the node's place: from the ENGINE's accessibility tree first (uiautomator's dump waits for an
            # idle app and found nothing after the scenarios), uiautomator's as the second source
            # the FIELD (role MultilineTextInput), not the label above it that carries the same name: a tap on a label focuses nothing
            # uiautomator first: its snapshot follows the scrolls (the engine's tree gave y = -9973 after the scenarios scrolled the page); the
            # engine's tree only when its box lies on the screen
            x, y, how = dev.tap_label(field_name)
            if x is None:
                found = find_named(field_name, "MultilineTextInput") or find_named(field_name, "TextInput")
                if found and 0 < found[1] < dev.dims[1]:
                    x, y, how = found[0], found[1], "the engine's accessibility tree"
                    dev.tap(x, y)
            if x is None:
                s.check(f"the accessibility tree names the '{field_name}' field with a position", False, "not found")
                return
            s.note(f"the '{field_name}' field is at ({x}, {y}) in the accessibility tree")
            dev.settle(2.5)
            shown = dev.ime_shown()
            s.check("a touch on a text field raises the soft keyboard", shown, "the window system says " + ("shown" if shown else "hidden"))
            device_shot(s, "text-field-touched")
        srv.op("text_input", text="hello azul")      # in process: into the focused node
        srv.op("wait_frame")
        dev.settle(1.0)
        device_shot(s, "text-typed")
        if args.platform == "android" and dev.ime_shown():
            dev.back()
            dev.settle(1.5)
            s.check("the keyboard hides again", not dev.ime_shown(), "")
        s.check("the process is alive after the keyboard", dev.alive(), f"pid {dev.pid() or '-'}")

    full_step("e60-keyboard", "click a text field, type, hide the keyboard", s_keyboard)

    def s_logs(s):
        if args.platform == "android":
            full = dev.adb("logcat", "-d", "-v", "threadtime", timeout=120)
            dev.save_log("logcat.txt", full)
            if "ANR in" in full:
                # an ANR: the system's own stack of the app's threads (the emulator's image is userdebug: /data/anr is readable), so the
                # next one says what the main thread was doing for the five seconds
                dev.save_log("anr.txt", dev.sh("ls -la /data/anr 2>&1; for f in /data/anr/*; do echo \"==== $f\"; head -c 80000 \"$f\" 2>&1; done"))
            present = [l for l in full.splitlines() if "present" in l and "rows" in l]
            s.note(f"{len(present)} present lines (AZ_DUMP_PRESENT): first: {present[0].split('RustStdoutStderr:')[-1].strip()[:100] if present else '-'}")
            bad = q.fatal_lines(full, args.package)
            s.check("no fatal line of the app in the log", not bad, bad[0][:200] if bad else "")
        else:
            consoles = sorted(run.logs_dir.glob("console-*.txt"))
            text = "\n".join(c.read_text(errors="replace") for c in consoles)
            bad = [l for l in text.splitlines() if "panicked" in l or "unexpected panic" in l]
            s.check("no panic on the console", not bad, bad[0][:200] if bad else "")

    run.step("e70-logs", "the log of the whole session", s_logs)
    run.write()
    return run


# Android 14 scales LARGE text non-linearly: the font scale 2.0 of Settings gives about 1.75 for a 16 sp text (the WP-A11Y branch reports 1.75 at 2.0: its Android reader takes the system's own sp ratio, run
# 46897782961). The check asks for at least this much, not for 2.0.
TEXT_SCALE_AT_FONT_SCALE_2 = 1.5


def qa_probes():
    """AZ_QA_PROBES="hover,heldpull,...": the extra probes of the e2e session (Android; scripts/ci/e2e_job.sh passes the variable on): `hover` = touch has no hover (e20),
    `heldpull` = a finger that pulls on the tab panel and holds (e21, TABS' flip chip). -> a set of names."""
    return {p.strip() for p in os.environ.get("AZ_QA_PROBES", "").split(",") if p.strip()}


def fresh_app_per_scenario():
    """AZ_QA_FRESH_APP=1: every scenario file after the first runs in a FRESH process of the app (the files of a run share one page otherwise and see what the file before left behind).
    scripts/ci/e2e_job.sh sets it."""
    return os.environ.get("AZ_QA_FRESH_APP", "") not in ("", "0")


TOUCH_SLOP_DP = 8.0     # the engine's touch slop (android_core::slop::TOUCH_SLOP_DP): the first 8 dp of a finger's path are no scroll
PATH_SHARE = 0.85       # the share of the path a page must follow


def path_allowed(path_dp, travel_dp):
    """The distance a finger that follows its whole path of `path_dp` carries a page that has `travel_dp` of room in that direction:
    the path less the slop, or the room, whichever is less (never negative)."""
    return max(0.0, min(path_dp - TOUCH_SLOP_DP, travel_dp))


def followed_the_path(moved_dp, path_dp, travel_dp):
    """Did the page move as far as the finger's path allows (`PATH_SHARE` of it)? A path that allows nothing (a page at its end) is followed by any move."""
    return moved_dp >= PATH_SHARE * path_allowed(path_dp, travel_dp)


def qa_extra_env(text=None):
    """AZ_QA_EXTRA_ENV="KEY=VALUE;KEY=VALUE": more knobs for the app under test, handed to it at its start (TABS: AZ_RECONCILE_DEBUG=1 for the [reconcile] lines). -> a dict."""
    text = os.environ.get("AZ_QA_EXTRA_ENV", "") if text is None else text
    out = {}
    for part in text.split(";"):
        key, sep, value = part.partition("=")
        if sep and key.strip():
            out[key.strip()] = value.strip()
    return out


def android_env_property(port, extra=None):
    """The value of the system property `debug.az.env` the engine reads its AZ_* knobs from: the debug server's port, the info log, the present dump and the extra knobs. A system property holds 91
    characters at most: more raises ValueError (a silently cut property would drop a knob and the run would look fine)."""
    value = f"AZ_DEBUG={port};AZ_LOG=info;AZ_DUMP_PRESENT=1" + "".join(f";{k}={v}" for k, v in (extra or {}).items())
    if len(value) > 91:
        raise ValueError(f"debug.az.env would be {len(value)} characters, a property holds 91: {value}")
    return value


def png_strings(obj, found=None):
    """The base64 PNGs inside a JSON answer, in the order they occur: a string that starts with iVBORw0KGgo, or a data URI `data:image/png;base64,iVBORw0KGgo...` (what the engine answers a
    take_screenshot with). -> the base64 text without the data URI's prefix."""
    found = [] if found is None else found
    if isinstance(obj, str):
        text = obj.split(",", 1)[1] if obj.startswith("data:image/png;base64,") and "," in obj else obj
        if text.startswith("iVBORw0KGgo"):
            found.append(text)
    elif isinstance(obj, dict):
        for v in obj.values():
            png_strings(v, found)
    elif isinstance(obj, list):
        for v in obj:
            png_strings(v, found)
    return found


def scenario_pictures(answer):
    """The pictures of a `run_e2e_tests` answer, one per step that has one, in step order: the step's own `screenshot`, else the first PNG inside its `response` (a step that carries
    the same picture twice counts once). Without the answer's usual shape: every PNG inside it, in order."""
    data = answer.get("data") if isinstance(answer, dict) else None
    results = (data or {}).get("results") if isinstance(data, dict) else None
    if results is None and isinstance(data, dict) and isinstance(data.get("value"), dict):
        results = data["value"].get("results")
    if not isinstance(results, list):
        return png_strings(answer)
    out = []
    for r in results:
        for st in (r.get("steps") or []) if isinstance(r, dict) else []:
            if not isinstance(st, dict):
                continue
            found = png_strings(st.get("screenshot")) or png_strings(st.get("response"))
            if found:
                out.append(found[0])
    return out


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("platform", choices=["android", "ios"])
    ap.add_argument("--out", required=True)
    ap.add_argument("--port", type=int, default=8795)
    ap.add_argument("--package", default="com.azul.AzWidgets")
    ap.add_argument("--activity", default="")
    ap.add_argument("--serial", default="")
    ap.add_argument("--udid", default="")
    ap.add_argument("--bundle", default="com.azul.AzWidgets")
    ap.add_argument("--exe", default="")
    ap.add_argument("--label", default="AzWidgets e2e")
    ap.add_argument("--apk", default="", help="the APK (Android) or .app directory (iOS) to install first")
    ap.add_argument("--scenario", action="append", default=[])
    ap.add_argument("--first-frame-timeout", type=int, default=60)
    ap.add_argument("--server-timeout", type=int, default=60)
    ap.add_argument("--logical-scale", type=float, default=0.0, help="device pixels per logical pixel of the window (the touch ops take logical pixels)")
    ap.add_argument("--audit-only", action="store_true", help="the phone-fit session of any app: frames, the layout audit in both orientations, the dark mode, --script")
    ap.add_argument("--script", choices=["", "paint", "writer", "maps", "meet", "code", "clock", "calculator", "reader", "notes", "tasks", "contacts"], default="", help="the scripted check of one app (Android)")
    args = ap.parse_args(argv)
    run = e2e_session(args)
    failed = [s.name for s in run.steps if not s.ok]
    print(f"\nE2E {'PASS' if not failed else 'FAIL'}: {len(run.steps) - len(failed)}/{len(run.steps)} steps"
          + (f"; failed: {', '.join(failed)}" if failed else ""))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
