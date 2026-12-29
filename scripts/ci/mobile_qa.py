#!/usr/bin/env python3
"""mobile_qa.py: drive ONE phone app through the lifecycle on a running emulator or simulator and say, per step,
whether it is alive, in the foreground and showing something (standard library only).

    mobile_qa.py android --out DIR --apk app.apk [--package P] [--activity A] [--label L] [--gpu MODE]
    mobile_qa.py ios     --out DIR --udid UDID --bundle B [--label L] [--landscape-app app.app]

It runs after the device booted (scripts/ci/android_qa.sh / ios_qa.sh start it) and writes
    DIR/qa.json      every step: {name, ok, seconds, checks:[{what, ok, detail}], notes, shots}
    DIR/qa.md        the same as a table a person reads
    DIR/shots/*.png  one picture per step (written from the device's raw bitmap: no lossy step)
    DIR/logs/*       logcat / crash buffer / dumpsys (Android), console + simulator log (iOS)

WHAT A PASS MEANS (the first boot tests said "alive" about an app that had never drawn; a launcher screen is not
blank): a step passes when the app's process is alive AND the app is the foreground app (Android:
mCurrentFocus names the package; iOS: the screen differs from the home screen taken before the launch) AND the
screenshot is not one flat colour AND it is not the launcher (its signature differs from the home screen's by
more than a threshold) AND the crash log holds nothing of the app since the step began. A step that is SUPPOSED
to leave the app (home) is judged by the app still being alive afterwards, a step that resumes it by the app
being back with the same checks.

Screenshots are compared as SIGNATURES: a grid of 40 x 80 sampled pixels (RGB) taken from the raw bitmap, so no
image library is needed. flat = one colour in 99.9 % of the samples; same = the mean channel difference of two
signatures under 1.5 %.
"""
import argparse
import json
import os
import re
import statistics
import struct
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import zlib
from pathlib import Path

sys.path.append(str(Path(__file__).resolve().parents[1]))
import debug_key  # noqa: E402

COLS, ROWS = 40, 80
FLAT_FRACTION = 0.999
SAME_BELOW = 0.015          # mean |difference| / 255 under which two screens count as the same picture
LAUNCHER_BELOW = 0.02       # an app screen this close to the home screen is the home screen


# ---------------------------------------------------------------------------------------------
# pictures: signatures from raw bitmaps, a PNG writer (no image library on a runner)
# ---------------------------------------------------------------------------------------------
def sample_grid(width, height):
    xs = [min(width - 1, int((i + 0.5) * width / COLS)) for i in range(COLS)]
    ys = [min(height - 1, int((j + 0.5) * height / ROWS)) for j in range(ROWS)]
    return xs, ys


def signature_rgba(pixels, width, height, offset=0, stride=None, order="rgba", bottom_up=False):
    """RGB samples (bytes, 3 per sample) of a 32-bit bitmap. `order` is the byte order of a pixel ('rgba' or
    'bgra'); `bottom_up` is a BMP's row order."""
    stride = stride or width * 4
    xs, ys = sample_grid(width, height)
    out = bytearray()
    for y in ys:
        row = (height - 1 - y) if bottom_up else y
        base = offset + row * stride
        for x in xs:
            p = base + x * 4
            if order == "bgra":
                out += bytes((pixels[p + 2], pixels[p + 1], pixels[p]))
            else:
                out += pixels[p:p + 3]
    return bytes(out)


def signature_android_raw(raw):
    """`adb exec-out screencap` (no -p): u32 width, height, format (+ a u32 colour space on Android 10+), then the
    pixels. -> (signature, width, height, rgba bytes) or raises ValueError."""
    if len(raw) < 16:
        raise ValueError("screencap output too short")
    width, height, fmt = struct.unpack_from("<III", raw, 0)
    body = width * height * 4
    header = len(raw) - body
    if header not in (12, 16) or fmt not in (1, 2):
        raise ValueError(f"unexpected screencap layout: {width}x{height} format {fmt}, header {header} bytes")
    pixels = raw[header:]
    return signature_rgba(pixels, width, height), width, height, pixels


def parse_bmp(data):
    """A 24- or 32-bit BMP (`sips -s format bmp` writes a 32-bit V5 one, top-down, with channel masks).
    -> (signature, width, height, rgba bytes)."""
    if data[:2] != b"BM":
        raise ValueError("not a BMP")
    offset = struct.unpack_from("<I", data, 10)[0]
    dib = struct.unpack_from("<I", data, 14)[0]
    width, height, _planes, bpp = struct.unpack_from("<iihh", data, 18)
    compression = struct.unpack_from("<I", data, 30)[0] if dib >= 40 else 0
    bottom_up = height > 0
    height = abs(height)
    if bpp not in (24, 32):
        raise ValueError(f"BMP with {bpp} bits per pixel")
    # where each channel sits in a pixel's bytes (little endian): from the masks when there are any
    index = {"r": 2, "g": 1, "b": 0, "a": 3}
    if bpp == 32 and compression == 3 and dib >= 52:
        masks = struct.unpack_from("<IIII", data, 54) if dib >= 56 else struct.unpack_from("<III", data, 54) + (0,)
        for name, mask in zip("rgba", masks):
            if mask and mask.bit_length() % 8 == 0 and (mask & (mask - 1) == 0 or mask in (0xFF, 0xFF00, 0xFF0000, 0xFF000000)):
                index[name] = (mask.bit_length() - 1) // 8
    step = bpp // 8
    stride = (width * step + 3) // 4 * 4
    xs, ys = sample_grid(width, height)
    sig = bytearray()
    for y in ys:
        row = offset + ((height - 1 - y) if bottom_up else y) * stride
        for x in xs:
            p = row + x * step
            sig += bytes((data[p + index["r"]], data[p + index["g"]], data[p + index["b"]]))
    rgba = bytearray(width * height * 4)
    for y in range(height):
        src = offset + ((height - 1 - y) if bottom_up else y) * stride
        row = data[src:src + width * step]
        dst = y * width * 4
        rgba[dst + 0:dst + width * 4:4] = row[index["r"]::step]
        rgba[dst + 1:dst + width * 4:4] = row[index["g"]::step]
        rgba[dst + 2:dst + width * 4:4] = row[index["b"]::step]
        rgba[dst + 3:dst + width * 4:4] = (row[index["a"]::step] if bpp == 32 else b"\xff" * width)
    return bytes(sig), width, height, bytes(rgba)


def png_size(path):
    """(width, height) of a PNG file from its IHDR."""
    with open(path, "rb") as fh:
        head = fh.read(24)
    if head[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG")
    return struct.unpack(">II", head[16:24])


def write_png(path, width, height, rgba):
    def chunk(kind, body):
        crc = zlib.crc32(kind + body) & 0xFFFFFFFF
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", crc)
    stride = width * 4
    rows = b"".join(b"\x00" + rgba[y * stride:(y + 1) * stride] for y in range(height))
    png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
           + chunk(b"IDAT", zlib.compress(rows, 6)) + chunk(b"IEND", b""))
    Path(path).write_bytes(png)


SYSTEM_BAR_ROWS = (7, 5)    # of the 80 sample rows: the status bar on top and the navigation bar / home indicator below are the SYSTEM's picture


def flat_fraction(sig):
    """The share of the samples that has the most common colour (channels quantised to 16 levels). Counted over the rows between the
    system bars: a window that drew nothing is black with a clock on it (the iOS Simulator's first picture of an app that never laid
    out passed the 99.9 % test on its status bar's glyphs alone)."""
    if len(sig) == COLS * ROWS * 3:
        sig = sig[SYSTEM_BAR_ROWS[0] * COLS * 3:(ROWS - SYSTEM_BAR_ROWS[1]) * COLS * 3]
    counts = {}
    for i in range(0, len(sig), 3):
        key = (sig[i] >> 4, sig[i + 1] >> 4, sig[i + 2] >> 4)
        counts[key] = counts.get(key, 0) + 1
    return max(counts.values()) / (len(sig) // 3) if sig else 1.0


def is_flat(sig):
    return flat_fraction(sig) >= FLAT_FRACTION


def sig_diff(a, b):
    """Mean |difference| of two signatures as a share of 255 (0 = identical, 1 = black against white)."""
    if not a or not b or len(a) != len(b):
        return 1.0
    return sum(abs(x - y) for x, y in zip(a, b)) / (255.0 * len(a))


# the stated thresholds of the CPU-against-GPU picture comparison (renderers may differ in anti-aliasing, not in layout)
PIXEL_TOLERANCE = 24          # a pixel DIFFERS when any of its channels differs by more than this (of 255)
MAX_DIFFERING_SHARE = 0.03    # the comparison passes below this share of differing pixels ...
MAX_MEAN_DIFF = 2.0           # ... and below this mean |channel difference| (of 255)


def diff_pixels(a, b, width, height, tolerance=PIXEL_TOLERANCE):
    """Compare two RGBA bitmaps of the same size pixel by pixel.
    -> {differing, share, mean_abs, max_abs, bbox: (x0, y0, x1, y1) | None, image: RGBA bytes}; the image is the first
    picture dimmed to a third with every differing pixel red, so a person sees WHERE the renderers disagree."""
    stride = width * 4
    differing = 0
    total_abs = 0
    max_abs = 0
    x0, y0, x1, y1 = width, height, -1, -1
    out = bytearray(len(a))
    for y in range(height):
        ra, rb = a[y * stride:(y + 1) * stride], b[y * stride:(y + 1) * stride]
        base = y * stride
        if ra == rb:
            row = bytearray(ra)
            row[0::4] = bytes(v // 3 for v in ra[0::4])
            row[1::4] = bytes(v // 3 for v in ra[1::4])
            row[2::4] = bytes(v // 3 for v in ra[2::4])
            out[base:base + stride] = row
            continue
        row = bytearray(ra)
        for x in range(width):
            i = x * 4
            d0, d1, d2 = abs(ra[i] - rb[i]), abs(ra[i + 1] - rb[i + 1]), abs(ra[i + 2] - rb[i + 2])
            total_abs += d0 + d1 + d2
            m = max(d0, d1, d2)
            if m > max_abs:
                max_abs = m
            if m > tolerance:
                differing += 1
                row[i], row[i + 1], row[i + 2] = 255, 0, 0
                if x < x0:
                    x0 = x
                if x > x1:
                    x1 = x
                if y < y0:
                    y0 = y
                y1 = y
            else:
                row[i], row[i + 1], row[i + 2] = ra[i] // 3, ra[i + 1] // 3, ra[i + 2] // 3
        out[base:base + stride] = row
    return {"differing": differing, "share": differing / float(width * height), "mean_abs": total_abs / float(width * height * 3),
            "max_abs": max_abs, "bbox": (x0, y0, x1, y1) if differing else None, "image": bytes(out)}


# The one line a phone shell writes when its window gets a renderer (the contract the GPU work is held to):
#     [render] backend=<cpu|gpu> requested=<cpu|gpu|auto> device=<free text>
# `AZ_LOG=info` shows it in logcat (RustStdoutStderr) / on the console. A build that has no such line is "unknown".
BACKEND_LINE = re.compile(r"\[render\][^\n]*?\bbackend=(\w+)(?:[^\n]*?\brequested=(\w+))?(?:[^\n]*?\bdevice=([^\n]*))?")


def backend_ran(text):
    """-> (ran, requested, device) from the engine's `[render] backend=` line (the LAST one), or ("unknown", None, None)."""
    found = None
    for line in text.splitlines():
        m = BACKEND_LINE.search(line)
        if m:
            found = (m.group(1).lower(), (m.group(2) or "").lower() or None, (m.group(3) or "").strip() or None)
    return found or ("unknown", None, None)


ENGINE_LINE_KEYS = ("[render]", "panicked", "FATAL", "libEGL", "EGL_", "WebRender", "webrender", "GLES", "RustStdoutStderr", "AndroidRuntime",
                    "DEBUG", "tombstone", "signal ")


def engine_lines(text, limit=400):
    """The lines of a `logcat -v threadtime` dump that tell what the engine's renderer did (its `[render]` lines, the driver's, WebRender's, a
    panic, a native crash): the last `limit` of them, each cut at 300 characters, to keep beside the verdict of the step."""
    keep = [line[:300] for line in text.splitlines() if any(key in line for key in ENGINE_LINE_KEYS)]
    return "\n".join(keep[-limit:]) + "\n"


# The one diagnostic of a request for the GPU that fell back (the engine writes it BEFORE the contract line, once):
#     [render] gpu unavailable at <stage>: <cause>; drawing on the CPU
FALLBACK_LINE = re.compile(r"\[render\] gpu unavailable at (\w+): (.*?); drawing on the CPU")


# The GPU path's first picture: iOS says `[iOS GPU] first frame 1206x2622: ...`, and every phone writes `[render] frames n=..` lines while
# frames follow one another. On a software GL the first GL frame comes 9-10 s after the start (every WebRender shader is compiled at first
# use) and the window is BLACK until then: a screenshot before that line is not a picture of the GPU path.
GPU_FIRST_FRAME = re.compile(r"\[(?:iOS|Android) GPU\] first frame \d+x\d+|\[render\] first GPU frame: [\d.]+ ms|\[render\] frames n=\d+")


def gpu_frame_presented(text):
    """Does the engine's log say that the GPU path presented a frame?"""
    return bool(GPU_FIRST_FRAME.search(text or ""))


def gpu_fallbacks(text):
    """-> [(stage, cause)]: every fallback line of the engine's log, in order."""
    found = []
    for line in text.splitlines():
        m = FALLBACK_LINE.search(line)
        if m:
            found.append((m.group(1), m.group(2).strip()))
    return found


def parse_meminfo(text):
    """`dumpsys meminfo <pid>` -> {"pss_kb", "rss_kb", "graphics_kb"}: the TOTAL PSS / TOTAL RSS of the process and its
    Graphics row (GPU memory the process holds: the buffers and textures of its GL context). None for what the dump lacks."""
    def first(pattern):
        m = re.search(pattern, text, re.M)
        return int(m.group(1)) if m else None
    return {"pss_kb": first(r"TOTAL PSS:\s+(\d+)"), "rss_kb": first(r"TOTAL RSS:\s+(\d+)"),
            "graphics_kb": first(r"^\s*Graphics:?\s+(\d+)")}


def render_env(extra=""):
    """The value of the system property the engine reads its AZ_* knobs from (`debug.az.env`: KEY=VALUE;KEY=VALUE, ONE property
    that setprop replaces whole): the log level and the present dump every step wants, and `extra` (`AZ_BACKEND=gpu`)."""
    extra = extra.strip().strip(";").strip()
    # AZ_QA_ENGINE_ENV: more KEY=VALUE pairs for the engine of EVERY start of the run (a diagnostic switch, e.g. AZ_LOG=debug)
    more = os.environ.get("AZ_QA_ENGINE_ENV", "").strip().strip(";").strip()
    return "AZ_LOG=info;AZ_DUMP_PRESENT=1" + (";" + more if more else "") + (";" + extra if extra else "")


def gpu_fail_stage(spec):
    """The stage the engine's fallback line names when `AZ_GPU_FAIL=<spec>` is set (`<stage>` or `<stage>:<n>`): the stage itself,
    except `frame` (a frame that cannot go out is a lost context, and a second one with no good frame between ends the GPU
    path at `lost`) and `lost`."""
    word = spec.split(":", 1)[0].strip().lower().replace("-", "_")
    return "lost" if word in ("frame", "lost") else word


# The frame times the engine measures of its own presents (shell2/common/frame_stats.rs): while frames come one after another,
# one line a second, and one for a burst that ends:
#     [render] frames n=62 over_ms=1003 interval_ms median=16.7 p95=17.9 max=33.4 draw_ms median=4.1 p95=7.9
FRAMES_LINE = re.compile(r"\[render\] frames n=(\d+) over_ms=(\d+) interval_ms median=([\d.]+) p95=([\d.]+) max=([\d.]+)"
                         r"(?: draw_ms median=([\d.]+) p95=([\d.]+))?")


def engine_frames(text):
    """-> [{n, over_ms, median, p95, max, draw_median, draw_p95}] for every frames line of the engine's log, in order
    (`draw_*` are None for the CPU path, which does not time its draw)."""
    found = []
    for line in text.splitlines():
        m = FRAMES_LINE.search(line)
        if m:
            found.append({"n": int(m.group(1)), "over_ms": int(m.group(2)), "median": float(m.group(3)), "p95": float(m.group(4)),
                          "max": float(m.group(5)), "draw_median": float(m.group(6)) if m.group(6) else None,
                          "draw_p95": float(m.group(7)) if m.group(7) else None})
    return found


def swipe_windows(text):
    """The frames lines of a scripted swipe that report a FULL window (the engine writes one when a burst has run for a second:
    `over_ms` >= 1000). The line that closes a burst on the next frame after an idle gap is the tail of a burst BEFORE the swipe
    (under a second, since a burst that long was reported already): it is not the swipe's. -> [the dicts of `engine_frames`]"""
    return [l for l in engine_frames(text) if l["over_ms"] >= 1000]


def summarize_frames(lines):
    """The frame times of a whole scripted swipe from the engine's frames lines (`engine_frames`): the MEDIAN OF THE MEDIANS of the
    lines inside it, the WORST p95 and the number of frames: {"median", "p95", "n"} (the three keys `report_modes` and the
    "Render backends" table read), plus `draw_median` / `draw_p95` when the lines carry the draw times (the GPU path). None for no line."""
    if not lines:
        return None
    out = {"median": round(statistics.median(l["median"] for l in lines), 1), "p95": max(l["p95"] for l in lines),
           "n": sum(l["n"] for l in lines)}
    draws = [l for l in lines if l.get("draw_median") is not None]
    if draws:
        out["draw_median"] = round(statistics.median(l["draw_median"] for l in draws), 1)
        out["draw_p95"] = max(l["draw_p95"] for l in draws)
    return out


# The engine says when the first frame of its GPU path is out (shell2/ios/gpu.rs):
#     [iOS GPU] first frame 1206x2622: 21 draw calls, drawn in 1285 ms, 9653 ms after the GPU path began
FIRST_GPU_FRAME_LINE = re.compile(r"\[iOS GPU\] first frame (\d+)x(\d+): (\d+) draw calls, drawn in (\d+) ms, (\d+) ms after the GPU path began")


def first_gpu_frame(text):
    """The engine's first GPU frame line -> {"w", "h", "draw_calls", "draw_ms", "since_ms"}, or None when there is none (yet)."""
    for line in text.splitlines():
        m = FIRST_GPU_FRAME_LINE.search(line)
        if m:
            return {"w": int(m.group(1)), "h": int(m.group(2)), "draw_calls": int(m.group(3)), "draw_ms": int(m.group(4)),
                    "since_ms": int(m.group(5))}
    return None


# What proves that no GL command went out while the app was in the background: the GPU window writes a line when its GL commands
# stop (after the last command of the answer to `didEnterBackground`) and one when they are allowed again (before the first command
# of the answer to the return). A frame or a failed action between the two lines is a command in the background.
GL_STOPPED = re.compile(r"\[iOS GPU\] GL commands stopped")
GL_ALLOWED = re.compile(r"\[iOS GPU\] GL commands allowed again")
GL_WORK = re.compile(r"\[render\] frames n=|\[iOS GPU\] frame \d+x\d+|\[iOS GPU\] .* failed at ")
MEMORY_RELEASED = re.compile(r"\[iOS GPU\] memory pressure: the renderer's caches are released")


def gl_in_background(lines):
    """The console lines of ONE stay in the background -> {"stopped": n, "allowed": n, "inside": [the lines of GL work between a
    `stopped` and the next `allowed again`, or the end of the lines]}. `inside` must be empty."""
    stopped = allowed = 0
    off = False
    inside = []
    for line in lines:
        if GL_STOPPED.search(line):
            stopped += 1
            off = True
        elif GL_ALLOWED.search(line):
            allowed += 1
            off = False
        elif off and GL_WORK.search(line):
            inside.append(line.strip()[:200])
    return {"stopped": stopped, "allowed": allowed, "inside": inside}


def find_key(obj, key):
    """The first value under `key` anywhere in a decoded JSON answer (the debug server nests what it says), or None."""
    if isinstance(obj, dict):
        if key in obj:
            return obj[key]
        for v in obj.values():
            found = find_key(v, key)
            if found is not None:
                return found
    elif isinstance(obj, list):
        for v in obj:
            found = find_key(v, key)
            if found is not None:
                return found
    return None


def percentile(values, p):
    v = sorted(values)
    if not v:
        return None
    k = max(0, min(len(v) - 1, int(round(p / 100.0 * (len(v) - 1)))))
    return v[k]


def frame_intervals_ms(present_times_ns):
    """Frame times (ms) from the sorted present timestamps (ns) of SurfaceFlinger's --latency: zero and the
    9223372036854775807 'pending' marker are skipped."""
    ts = sorted(t for t in present_times_ns if 0 < t < 9223372036854775807)
    return [(b - a) / 1e6 for a, b in zip(ts, ts[1:])]


def parse_sf_latency(text):
    """`dumpsys SurfaceFlinger --latency <layer>`: line 1 the refresh period (ns), then rows `desired actual ready`.
    -> (refresh_ms, [actual present timestamps in ns])"""
    lines = [l.split() for l in text.strip().splitlines() if l.strip()]
    if not lines or len(lines[0]) != 1:
        return None, []
    refresh = int(lines[0][0]) / 1e6
    return refresh, [int(l[1]) for l in lines[1:] if len(l) == 3]


# ---------------------------------------------------------------------------------------------
# parsing what the platforms say
# ---------------------------------------------------------------------------------------------
def parse_focus(text):
    """The first `mCurrentFocus=Window{... u0 pkg/activity}` line of `dumpsys window`: the window's name, or ''."""
    for line in text.splitlines():
        m = re.search(r"mCurrentFocus=Window\{[0-9a-f]+ u\d+ ([^}]+)\}", line)
        if m:
            return m.group(1).strip()
    return ""


def parse_ime_shown(text):
    """True when the soft keyboard is up (`mInputShown=true` / `isInputViewShown=true` in `dumpsys input_method`)."""
    return bool(re.search(r"(mInputShown|isInputViewShown|mIsInputViewShown)=true", text))


def parse_ime_inset(text):
    """The IME's inset source in `dumpsys window` (API 30+): `InsetsSource type=ime frame=[0,1360][1080,2400] visible=true`
    (older: `mType=ITYPE_IME ... mVisible=true`). -> True / False, None when no such line is there. The inset is the
    window system's own account of the keyboard, which `dumpsys input_method` stopped giving a stable field for (API 34:
    the keyboard was on the screen while `mInputShown` said nothing)."""
    seen = None
    for line in text.splitlines():
        if re.search(r"type=ime\b|ITYPE_IME", line):
            m = re.search(r"\b(?:visible|mVisible)=(true|false)", line)
            if m:
                seen = (m.group(1) == "true") or bool(seen)
    return seen


def node_checked(xml_text, label):
    """Is the checkable node named `label` (content-desc or text) of a `uiautomator dump` checked? True / False, None when no such node.
    (The segmented 'Dark' item of AzWidgets is a RadioButton: a click flips its `checked`.)"""
    for m in re.finditer(r"<node\b([^>]*)>", xml_text):
        attrs = dict(re.findall(r'([\w-]+)="([^"]*)"', m.group(1)))
        if attrs.get("checkable") == "true" and label in (attrs.get("content-desc"), attrs.get("text")):
            return attrs.get("checked") == "true"
    return None


PERMISSION_PACKAGES = ("permissioncontroller", "packageinstaller", "com.android.systemui:id/permission")
PERMISSION_BUTTON_IDS = re.compile(r"permission_(allow|deny)[a-z_]*button|permission_message|grant_dialog|one_time_button", re.I)
PERMISSION_TEXTS = ("allow", "don't allow", "dont allow", "while using the app", "only this time", "deny")


def detect_permission_dialog(focus, ui_xml, package=""):
    """Is a SYSTEM permission dialog on the screen of an app that was just started? `focus` = the window `dumpsys window` names as the focus,
    `ui_xml` = a `uiautomator dump`. -> a short description of what shows, or None. A dialog is: the focused window belongs to the permission
    controller (or the package installer), or the dump holds the controller's buttons (`permission_allow_button`, `permission_deny_button`, ...)
    or a button of another package that says Allow / Don't allow / While using the app."""
    focus = focus or ""
    if any(w in focus.lower() for w in PERMISSION_PACKAGES) and package not in focus:
        return f"the focused window is the system's: {focus.strip()[:100]}"
    for m in re.finditer(r"<node\b([^>]*)>", ui_xml or ""):
        attrs = dict(re.findall(r'([\w-]+)="([^"]*)"', m.group(1)))
        pkg, rid, text = attrs.get("package", ""), attrs.get("resource-id", ""), (attrs.get("text") or attrs.get("content-desc") or "").strip().lower()
        if "permissioncontroller" in pkg or PERMISSION_BUTTON_IDS.search(rid):
            return f"the dump holds the permission controller's node {rid or pkg!r} {text!r}"
        if package and pkg and pkg != package and attrs.get("class", "").endswith("Button") and text in PERMISSION_TEXTS:
            return f"a button {text!r} of {pkg}"
    return None


def ios_permission_prompts(log_text, bundle=""):
    """The lines of the Simulator's log (tccd, SpringBoard) that say a permission prompt was put up for `bundle` (or any app when it is empty):
    tccd writes `AUTHREQ_PROMPTING` for a prompt it shows."""
    found = []
    for line in (log_text or "").splitlines():
        if "AUTHREQ_PROMPTING" in line and (not bundle or bundle in line):
            found.append(line.strip()[:200])
    return found


def ios_permission_prompts_of(simctl_result, bundle=""):
    """`ios_permission_prompts` of what `IOS.simctl` returns: the THREE values (return code, stdout, stderr) of the command that read tccd's
    log (the first version of this unpacked two and every cold-start step of an iOS run ended in a ValueError after its seven checks)."""
    rc, out, _err = simctl_result
    return ios_permission_prompts(out if rc == 0 else "", bundle)


def pick_target(xml_text, label):
    """The centre (x, y) of the node of a `uiautomator dump` a person would TOUCH for `label`: of the nodes named `label` (text or
    content-desc) that have a box, the editable field (`EditText`) first, then a focusable or clickable one, then the first. A field and
    the label above it carry the same name in AzWidgets ('TextInput' is a span and an EditText): the first match is the label, and a
    tap on a label focuses nothing. -> (x, y) or None."""
    found = []
    for order, m in enumerate(re.finditer(r"<node\b([^>]*)>", xml_text)):
        attrs = dict(re.findall(r'([\w-]+)="([^"]*)"', m.group(1)))
        if label not in (attrs.get("content-desc"), attrs.get("text")):
            continue
        b = re.match(r"\[(\d+),(\d+)\]\[(\d+),(\d+)\]", attrs.get("bounds", ""))
        if not b:
            continue
        l, t, r, bt = (int(v) for v in b.groups())
        if r <= l or bt <= t:
            continue
        editable = attrs.get("class", "").endswith("EditText")
        interactive = attrs.get("focusable") == "true" or attrs.get("clickable") == "true"
        found.append((0 if editable else 1 if interactive else 2, order, ((l + r) // 2, (t + bt) // 2)))
    return min(found)[2] if found else None


def parse_bounds(xml_text):
    """[(label, cx, cy)] for the nodes of a `uiautomator dump` that carry a text or a content description."""
    found = []
    for m in re.finditer(r"<node\b([^>]*)>", xml_text):
        attrs = dict(re.findall(r'([\w-]+)="([^"]*)"', m.group(1)))
        label = attrs.get("text") or attrs.get("content-desc") or ""
        b = re.match(r"\[(\d+),(\d+)\]\[(\d+),(\d+)\]", attrs.get("bounds", ""))
        if label and b:
            l, t, r, bt = (int(v) for v in b.groups())
            found.append((label, (l + r) // 2, (t + bt) // 2))
    return found


# "has died" is NOT here: the Android shell ends its own process after BACK on purpose (libazul is not re-entrant), and the
# system logs that as `Process ... has died`. A real crash says FATAL EXCEPTION / Fatal signal / a panic, and the exit
# reasons (parse_exit_reasons) name it: APP CRASH, CRASH_NATIVE, ANR.
FATAL_PATTERNS = ("FATAL EXCEPTION", "Fatal signal", "SIGSEGV", "SIGABRT", "SIGBUS", "UnsatisfiedLinkError",
                  "dlopen failed", "panicked at", "An unexpected panic", "ANR in")
CRASH_EXIT_REASONS = (4, 5, 6, 7)       # ApplicationExitInfo: CRASH, CRASH_NATIVE, ANR, INITIALIZATION_FAILURE


def parse_exit_reasons(text):
    """The entries of `dumpsys activity exit-info <package>` -> [(timestamp, pid, reason code, reason name)], newest first."""
    out = []
    for m in re.finditer(r"timestamp=(\S+ \S+) pid=(\d+)[^\n]*\n\s*process=\S+ reason=(\d+) \((.*?)\) subreason=", text):
        out.append((m.group(1), int(m.group(2)), int(m.group(3)), m.group(4)))
    return out


def create_activity_lines(events_text, package):
    """The `am_create_activity` / `wm_create_activity` events of the package in the events buffer."""
    return [l for l in events_text.splitlines() if ("am_create_activity" in l or "wm_create_activity" in l) and package in l]


def fatal_lines(text, package):
    """Lines of a log that say the app died (a crash of another package is not this app's verdict)."""
    out = []
    for line in text.splitlines():
        if any(p in line for p in FATAL_PATTERNS) and (package in line or "azul" in line.lower()
                                                         or "RustStdoutStderr" in line or "libazul" in line
                                                         or "DEBUG" in line):
            out.append(line.strip())
    return out


# ---------------------------------------------------------------------------------------------
# the record of a run
# ---------------------------------------------------------------------------------------------
class Step:
    def __init__(self, run, name, what):
        self.run, self.name, self.what = run, name, what
        self.checks, self.notes, self.shots = [], [], []
        self.started = time.time()
        self.seconds = 0.0
        self.error = ""

    def check(self, what, ok, detail="", required=True):
        self.checks.append({"what": what, "ok": bool(ok), "detail": str(detail), "required": required})
        return bool(ok)

    def note(self, text):
        self.notes.append(str(text))

    @property
    def ok(self):
        return not self.error and all(c["ok"] or not c["required"] for c in self.checks)

    def as_json(self):
        return {"name": self.name, "what": self.what, "ok": self.ok, "seconds": round(self.seconds, 1),
                "error": self.error, "checks": self.checks, "notes": self.notes, "shots": self.shots}


class Run:
    def __init__(self, out, platform, meta):
        # ABSOLUTE: the Simulator's launchd opens `simctl launch --stdout=<path>` itself, in its own root (`//demo-out/qa/...` of a
        # run folder given as `demo-out/qa`: "Read-only file system", the app never started, exit(78) in 100 ms)
        self.out = Path(out).resolve()
        self.shots_dir = self.out / "shots"
        self.logs_dir = self.out / "logs"
        for d in (self.out, self.shots_dir, self.logs_dir):
            d.mkdir(parents=True, exist_ok=True)
        self.platform, self.meta, self.steps = platform, dict(meta), []
        self.t0 = time.time()
        self.recover = None
        self.after = None            # called after a step that needs the app, with the step: checks that hold for EVERY such step
        self.extra_md = []           # further sections of qa.md (the startup timeline), lines
        self.render_table = []       # rows of the "Render backends" section of qa.md (filled by report_modes)
        self.render_diff = None
        self.only = None             # {"03", "08", ...}: run only these steps (00-02, the device and the install, always run)
        self.extra_shots = 100       # diff images are numbered from 100 so they never collide with a step's own pictures

    def next_shot_number(self):
        self.extra_shots += 1
        return self.extra_shots

    def step(self, name, what, fn, needs_app=False):
        """Run `fn(step)`; an exception is the step's failure, never the run's. A step that `needs_app` is
        preceded by `self.recover(step)` (when one is set): a step is judged on a live app, so the crash of an
        earlier step is reported once, by that step, and does not fail every step after it."""
        if self.only is not None:
            prefix = name.split("-")[0]
            if prefix not in ("00", "01", "02", "e00", "e01") and prefix not in self.only and prefix.rstrip("abcdefghijklmnopqrstuvwxyz") not in self.only:
                return None
        s = Step(self, name, what)
        self.steps.append(s)
        print(f"--- {name}: {what}", flush=True)
        try:
            if needs_app and self.recover is not None:
                self.recover(s)
            fn(s)
            if needs_app and self.after is not None:
                self.after(s)
        except Exception as e:  # noqa: BLE001
            s.error = f"{type(e).__name__}: {e}"
            print(f"    EXCEPTION {s.error}", flush=True)
        s.seconds = time.time() - s.started
        for c in s.checks:
            print(f"    [{'ok' if c['ok'] else ('FAIL' if c['required'] else 'info')}] {c['what']}"
                  f"{': ' + c['detail'] if c['detail'] else ''}", flush=True)
        self.write()
        return s

    def write(self):
        doc = {"platform": self.platform, "meta": self.meta, "ok": all(s.ok for s in self.steps),
               "render": {"table": self.render_table, "cpu_against_gpu": self.render_diff},
               "steps": [s.as_json() for s in self.steps]}
        (self.out / "qa.json").write_text(json.dumps(doc, indent=2), encoding="utf-8")
        lines = [f"# {self.platform} QA: {self.meta.get('label', '')}", "",
                 "  ".join(f"{k}={v}" for k, v in sorted(self.meta.items()) if k != "label"), "",
                 "| step | result | seconds | what it checked | notes |", "|---|---|---|---|---|"]
        for s in self.steps:
            bad = [c for c in s.checks if not c["ok"] and c["required"]]
            res = "PASS" if s.ok else "FAIL"
            why = "; ".join(f"{c['what']} ({c['detail']})" if c["detail"] else c["what"] for c in bad) or s.error
            shown = "; ".join(s.notes)
            # an informational check that FAILED must not hide behind PASS (the page that ignored the system text size did, from the first run on)
            info_bad = [c for c in s.checks if not c["ok"] and not c["required"]]
            if s.ok and info_bad:
                shown = "INFO FAILED: " + "; ".join(f"{c['what']} ({c['detail']})" if c["detail"] else c["what"] for c in info_bad)[:170] + (f"; {shown}" if shown else "")
            lines.append(f"| {s.name} | {res} | {s.seconds:.0f} | {s.what} | {(why if not s.ok else shown)[:300]} |")
        # The standing section every run fills the same way (the GPU work reads and writes the same columns):
        # one row per AZ_BACKEND request, which renderer RAN, and the numbers per backend
        if self.render_table:
            lines += ["", "## Render backends: requested against ran", "",
                      "| requested | ran | device | Displayed ms | first frame seen s | scroll frame ms median | p95 | frames |",
                      "|---|---|---|---|---|---|---|---|"]
            for r in self.render_table:
                lines.append("| {requested} | {ran} | {device} | {displayed} | {first} | {median} | {p95} | {n} |".format(**r))
            if self.render_diff:
                d = self.render_diff
                lines += ["", f"cpu against gpu, pixel by pixel (a pixel differs above {PIXEL_TOLERANCE}/255; pass below {MAX_DIFFERING_SHARE * 100:.0f} % "
                          f"of the pixels and a mean difference below {MAX_MEAN_DIFF}/255): {d['share'] * 100:.2f} % of the pixels differ, "
                          f"mean {d['mean_abs']:.2f}/255, max {d['max_abs']}" + (f", box {d['bbox']}" if d.get("bbox") else "")
                          + f" - {'PASS' if d['ok'] else 'FAIL'}; the diff image is shots/{d['image']}"]
            lines += ["", STARTUP_METRIC_NOTE]
        if self.extra_md:
            lines += [""] + self.extra_md
        (self.out / "qa.md").write_text("\n".join(lines) + "\n", encoding="utf-8")


def displayed_ms(text, package=""):
    """The system's own first-frame time: `ActivityTaskManager: Displayed pkg/act: +1s304ms` -> 1304 (the last one)."""
    found = None
    for line in text.splitlines():
        m = re.search(r"Displayed \S*" + re.escape(package) + r"\S*(?: for user \d+)?: \+(?:(\d+)s)?(\d+)ms", line)
        if m:
            found = int(m.group(1) or 0) * 1000 + int(m.group(2))
    return found


# WP-S's startup fix (2026-11-28: the activity holds the window's first draw until the engine's first present) moves the SYSTEM's launch metric from the blank
# starting window to the first Azul picture. The note stands under every table that shows it, and both metrics stay in the table, so old and new runs compare.
# The system text size: no phone shell reads it (css/src/system.rs AccessibilitySettings.text_scale_factor is filled by none and read by no layout code), so the picture does
# not change with it. The step passes (its check is informational) and says so in its note, where qa.md shows it: it hid behind PASS until 2026-11-28.
TEXT_SIZE_IGNORED = "THE PAGE DID NOT CHANGE with {what} (the picture differs {diff:.3f}): the engine ignores the system text size"


def text_size_hard():
    """The engine MUST follow the system's settings live (the text size, the language): the checks are REQUIRED, a failure fails the step. ON by default since WP-A11Y's typed accessibility
    preferences are on master (733264a967, 2 Dec 2026: the text scale is applied once in layout, E11 live language); AZ_QA_TEXT_SIZE_HARD=0 turns it off for a tree that does not have them
    (before it the engine ignored the system text size on every platform: 0.046 % of the pixels differ at font scale 1.5, 0 at the largest iOS size)."""
    return os.environ.get("AZ_QA_TEXT_SIZE_HARD", "1") not in ("", "0")


STARTUP_METRIC_NOTE = ("Displayed and TotalTime are the system's metric: with the startup fix (the activity holds the window's first draw until the engine's first "
                       "present) it means 'the first Azul picture' and no longer 'the blank window at about 0.4 s', so it jumps by the first-layout time on every app "
                       "(not a regression); compare the engine timeline's first_present and the black frames after the starting window; both metrics stay in the table.")


def marker_values(text, name, since=None):
    """The values of the app's own stdout lines `NAME <value>` in a `logcat -v threadtime` dump, in order (the apps print them for
    scripts: `AZPAINT_STROKES 1`, `AZMAPS_VIEW 48.52 9.05 14`, `AZMAPS_SIDEBAR open`); `since` = 'MM-DD HH:MM:SS' keeps the lines
    at or after that device time. A line without a value gives ''."""
    found = []
    pattern = re.compile(r"RustStdoutStderr:\s*" + re.escape(name) + r"(?: (.*?))?\s*$")
    for line in text.splitlines():
        if since and line[:18] < since:
            continue
        m = pattern.search(line)
        if m:
            found.append(m.group(1) or "")
    return found


LOGCAT_LINE = re.compile(r"^(\d\d)-(\d\d) (\d\d):(\d\d):(\d\d)\.(\d{3})\s+(\d+)\s+(\d+)\s+\w\s+(\S.*?):\s(.*)$")


def _logcat_ms(m):
    """Milliseconds since the start of the month of a `logcat -v threadtime` line (a start never spans a month)."""
    day, hour, minute, second, milli = (int(m.group(i)) for i in (2, 3, 4, 5, 6))
    return (((day * 24 + hour) * 60 + minute) * 60 + second) * 1000 + milli


def start_timelines(text, package):
    """One record per start of `package` in a `logcat -v threadtime` dump, in milliseconds after the system's `START u0 {cmp=<package>/..}`:
    `proc` (the fork was asked for), `main` (the engine's `android_main entered`, its first line), `displayed` (the system's
    own `Displayed ... +NNNms`: the window's first frame, which can be a blank one) and `present` (the first `present full`
    of the engine, AZ_DUMP_PRESENT=1: the first picture of the app). Keys are missing for what the log does not show."""
    records, by_pid = [], {}
    for line in text.splitlines():
        m = LOGCAT_LINE.match(line)
        if not m:
            continue
        pid, tag, msg, now = m.group(7), m.group(9), m.group(10), _logcat_ms(m)
        if tag == "ActivityTaskManager" and msg.startswith("START u0 ") and f"cmp={package}/" in msg:
            records.append({"t0": now})
        elif tag == "ActivityManager" and records and (forked := re.match(r"Start proc (\d+):" + re.escape(package) + "/", msg)):
            rec = next((r for r in reversed(records) if "proc" not in r), None)
            if rec is not None:
                rec["proc"] = now - rec["t0"]
                by_pid[forked.group(1)] = rec
        elif tag == "ActivityTaskManager" and msg.startswith(f"Displayed {package}/"):
            shown = re.search(r": \+(?:(\d+)s)?(\d+)ms", msg)
            rec = next((r for r in reversed(records) if "displayed" not in r), None)
            if shown and rec is not None:
                rec["displayed"] = int(shown.group(1) or 0) * 1000 + int(shown.group(2))
        elif tag == "RustStdoutStderr" and pid in by_pid:
            rec = by_pid[pid]
            if "android_main entered" in msg and "main" not in rec:
                rec["main"] = now - rec["t0"]
            elif "present full" in msg and "present" not in rec and "main" in rec:
                rec["present"] = now - rec["t0"]
    return [{k: v for k, v in r.items() if k != "t0"} for r in records]


def startup_lines(text):
    """The engine's own startup timeline in a logcat dump (AZ_STARTUP, `adb shell setprop debug.az.startup 1`), at the first present of a
    start: -> (table, headline, marks): the `[startup] ...` lines as printed, the object of `[startup-json] {...}` (first_present_ms,
    before_library_ms, layout_passes, render_backend) and the array of `[startup-marks] [...]`; None for what is not there."""
    table, headline, marks = [], None, None
    for line in text.splitlines():
        m = re.search(r"RustStdoutStderr:\s*(\[startup(?:-json|-marks)?\].*?)\s*$", line)
        if not m:
            continue
        body = m.group(1)
        try:
            if body.startswith("[startup-json] "):
                headline = json.loads(body[len("[startup-json] "):])
            elif body.startswith("[startup-marks] "):
                marks = json.loads(body[len("[startup-marks] "):])
            else:
                table.append(body)
        except ValueError:
            continue
    return table, headline, marks


def cpu_profile_lines(text):
    """The `[CPU] ...` lines of the engine's layout profile (`setprop debug.az.profile cpu`) and the `[startup]` ones, in order."""
    found = []
    for line in text.splitlines():
        m = re.search(r"RustStdoutStderr:\s*(\[(?:CPU|startup)\].*?)\s*$", line)
        if m:
            found.append(m.group(1))
    return found


def median_start(per_start_texts):
    """Of the logcat dumps of N cold starts, the index of the one whose `first_present_ms` is the median (None when none printed one)."""
    firsts = []
    for i, text in enumerate(per_start_texts):
        _t, headline, _m = startup_lines(text)
        if headline and isinstance(headline.get("first_present_ms"), (int, float)):
            firsts.append((headline["first_present_ms"], i))
    if not firsts:
        return None
    firsts.sort()
    return firsts[len(firsts) // 2][1]


def summarize_timelines(records):
    """The median of each mark over the records that have it: {mark: {"median", "min", "max", "n"}}."""
    out = {}
    for key in ("proc", "main", "displayed", "present"):
        values = sorted(r[key] for r in records if key in r)
        if values:
            out[key] = {"median": values[len(values) // 2], "min": values[0], "max": values[-1], "n": len(values)}
    gaps = sorted(r["present"] - r["main"] for r in records if "present" in r and "main" in r)
    if gaps:
        out["main_to_present"] = {"median": gaps[len(gaps) // 2], "min": gaps[0], "max": gaps[-1], "n": len(gaps)}
    return out


SOFTWARE_DEVICE = re.compile(r"swiftshader|llvmpipe|softpipe|swrast|software renderer|android emulator|apple software|angle.*(swiftshader|software)", re.I)


def device_is_software(device):
    """Does the contract line's `device=` text name a software GL renderer (SwiftShader, llvmpipe, 'Apple Software Renderer', ...)?"""
    return bool(device and SOFTWARE_DEVICE.search(device))


GPU_FIRST_FRAME_SECONDS = 240       # the emulator's software GL takes a minute or two for the first GL frame (every shader compiles at first use)
GPU_SILENCE_SECONDS = 20       # an app asked for the GPU that says nothing of its renderer in this time has no GPU path to wait for
GPU_FALLBACK_SECONDS = 150     # a fallback that comes after a first frame (a context lost twice) needs two first frames of a software GL
IDLE_SECONDS = 5.0         # an idle window is watched this long for frames lines (a window that draws while nothing moves) ...
IDLE_SETTLE_SECONDS = 3.0  # ... after the frames of its start have followed one another and stopped
SWIPE_SECONDS = 4.0        # the scripted swipe of the render-mode step: at least three full seconds of frames lines


def wait_for_gpu_frame(read_log, seconds, sleep=time.sleep, clock=time.time, silence=20.0):
    """After a `gpu` launch: wait until the engine's log (`read_log()` -> text) says the GPU path presented a frame, up to `seconds`.
    -> seconds waited when it did, 0.0 when there is nothing to wait for (the log says the request fell back to the CPU, the CPU present
    path is writing its frames, or the engine has said nothing about a renderer and nothing at all for `silence` seconds: a build without a
    GPU path), None when the time ran out first."""
    t0 = clock()
    last_len, last_change = -1, t0
    while True:
        text = read_log()
        ran, _requested, _device = backend_ran(text)
        if gpu_frame_presented(text):
            return clock() - t0
        if ran == "cpu" or (ran == "unknown" and "[Android] present" in text):
            return 0.0
        now = clock()
        if len(text) != last_len:
            last_len, last_change = len(text), now
        elif ran == "unknown" and now - last_change >= silence:
            return 0.0
        if now - t0 >= seconds:
            return None
        sleep(1.0)


def first_frame_timeout_for(mode, base):
    """How long to wait for the first frame of an AZ_BACKEND run. A `gpu` request on a software GL (every CI emulator and Simulator)
    compiles each WebRender shader at its first use (an LLVM JIT) and can take about two minutes to the first frame; waiting
    less would call a slow start a missing picture. The other modes keep the normal wait."""
    return max(base, GPU_FIRST_FRAME_SECONDS) if mode == "gpu" else base


def report_modes(run, step, results, expect_gpu, platform, hardware=False):
    """The verdict of the AZ_BACKEND runs. `results[mode]` = {ran, requested, device, rgba, dims, first_frame_s,
    displayed_ms, frames: {median, p95, n} | None}. Says, per mode, WHICH backend ran: a request for the GPU that ran
    the CPU renderer is a FINDING (informational while the build has no GPU path, a FAILURE once `--expect-gpu` says it
    has), and compares the cpu and gpu pictures pixel by pixel with the stated thresholds, keeping the diff image."""
    summary = []
    for mode in ("cpu", "gpu", "auto"):
        r = results.get(mode)
        if not r:
            continue
        ran = r["ran"]
        bits = [f"ran {ran}" + (f" on {r['device']}" if r.get("device") else "")]
        if r.get("displayed_ms") is not None:
            bits.append(f"Displayed {r['displayed_ms']} ms")
        if r.get("first_frame_s") is not None:
            bits.append(f"first frame seen after {r['first_frame_s']:.1f} s")
        f = r.get("frames")
        if f:
            bits.append(f"scroll frame time median {f['median']:.1f} / p95 {f['p95']:.1f} ms (n={f['n']})")
        mem = r.get("mem") or {}
        if mem.get("pss_kb"):
            bits.append(f"PSS {mem['pss_kb'] / 1024:.0f} MB" + (f", graphics {mem['graphics_kb'] / 1024:.0f} MB" if mem.get("graphics_kb") else ""))
        summary.append(f"{mode}: " + ", ".join(bits))
        step.note(f"AZ_BACKEND={mode}: " + ", ".join(bits))
        software = (not hardware) or device_is_software(r.get("device"))
        if mode == "cpu":
            step.check("requested cpu: the CPU renderer ran", ran in ("cpu", "unknown"), f"ran {ran}", required=True)
        elif mode == "gpu":
            # `gpu` FORCES the GL path on any renderer that works, a software GL included (SwiftShader, 'Apple Software Renderer')
            if ran == "gpu":
                step.check("requested gpu: the GL renderer ran", True, r.get("device") or "")
            elif ran == "cpu":
                step.check("requested gpu: the GL renderer ran", False,
                           "requested gpu, ran cpu: the CPU renderer drew the page (finding while the build has no GL path; a failure with --expect-gpu)",
                           required=expect_gpu)
            else:
                step.check("requested gpu: the engine says which renderer ran", False,
                           "no `[render] backend=` line in the engine's log: it cannot be told which renderer drew", required=expect_gpu)
        else:
            # `auto` takes the GL path ONLY on a hardware renderer with ES >= 3.0; on a software GL (every CI emulator and
            # Simulator) it runs the CPU renderer with one diagnostic line: 'requested auto, ran cpu' is then the DESIGN
            if ran == "unknown":
                step.check("requested auto: the engine says which renderer ran", False,
                           "no `[render] backend=` line in the engine's log: it cannot be told which renderer drew", required=False)
            elif software:
                step.check("requested auto on a software GL: the CPU renderer runs (by design)", ran == "cpu",
                           f"ran {ran}" + ("" if ran == "cpu" else ": auto took the GL path on a software renderer, it must wait for hardware"),
                           required=True)
            else:
                step.check("requested auto on a hardware GPU: the GL renderer runs", ran == "gpu",
                           f"ran {ran} on {r.get('device') or '?'}", required=expect_gpu)
    run.meta["render_modes"] = " | ".join(summary)
    run.render_table = []
    for mode in ("cpu", "gpu", "auto"):
        r = results.get(mode)
        if not r:
            continue
        f = r.get("frames") or {}
        run.render_table.append({
            "requested": mode, "ran": r["ran"], "device": (r.get("device") or "-")[:60],
            "displayed": r["displayed_ms"] if r.get("displayed_ms") is not None else "n/a",
            "first": f"{r['first_frame_s']:.1f}" if r.get("first_frame_s") is not None else "n/a",
            "median": f"{f['median']:.1f}" if f else "n/a", "p95": f"{f['p95']:.1f}" if f else "n/a", "n": f["n"] if f else "n/a"})
    cpu, gpu = results.get("cpu"), results.get("gpu")
    if cpu and gpu and cpu.get("rgba") and gpu.get("rgba") and cpu["dims"] == gpu["dims"]:
        w, h = cpu["dims"]
        d = diff_pixels(cpu["rgba"], gpu["rgba"], w, h)
        fname = f"{run.next_shot_number():02d}-diff-cpu-vs-gpu.png"
        write_png(run.shots_dir / fname, w, h, d["image"])
        step.shots.append(fname)
        verdict = d["share"] < MAX_DIFFERING_SHARE and d["mean_abs"] < MAX_MEAN_DIFF
        run.render_diff = {"share": d["share"], "mean_abs": d["mean_abs"], "max_abs": d["max_abs"], "bbox": d["bbox"], "ok": verdict, "image": fname}
        same_renderer = cpu["ran"] == gpu["ran"]
        step.check("the cpu and gpu pictures agree" if not same_renderer else "the two pictures agree (both ran the same renderer: live content may differ)", verdict,
                   f"{d['share'] * 100:.2f} % of the pixels differ by more than {PIXEL_TOLERANCE}/255 (limit {MAX_DIFFERING_SHARE * 100:.0f} %), "
                   f"mean |diff| {d['mean_abs']:.2f}/255 (limit {MAX_MEAN_DIFF}), max {d['max_abs']}"
                   + (f", box {d['bbox']}" if d["bbox"] else ""), required=not same_renderer)
        step.note("the cpu-vs-gpu comparison runs on " + (f"{ran_pair(cpu, gpu)}" ))
    elif cpu and gpu:
        step.check("the cpu and gpu pictures could be compared", False, "no pixels or different sizes", required=False)


def ran_pair(cpu, gpu):
    same = cpu["ran"] == gpu["ran"]
    return (f"two runs of the SAME renderer ({cpu['ran']}): it proves nothing about a GPU path until the backends differ" if same
            else f"the {cpu['ran']} and the {gpu['ran']} renderer")


# ---------------------------------------------------------------------------------------------
# Android
# ---------------------------------------------------------------------------------------------
class Android:
    def __init__(self, run, package, activity="", serial=""):
        self.run, self.package, self.activity, self.serial = run, package, activity, serial
        self.home_sig = None
        self.last_sig = None
        self.last_rgba = None
        self.dims = (0, 0)
        self.shot_count = 0
        self.ime_dumps = 0

    # -- plumbing
    def adb_command(self):
        """`adb` for this phone, before its subcommand."""
        return ["adb"] + (["-s", self.serial] if self.serial else [])

    def adb(self, *args, timeout=90, binary=False):
        cmd = self.adb_command() + list(args)
        try:
            p = subprocess.run(cmd, capture_output=True, timeout=timeout)
        except subprocess.TimeoutExpired:
            return (b"" if binary else "")
        return p.stdout if binary else p.stdout.decode("utf-8", "replace").replace("\r", "")

    def sh(self, command, timeout=90):
        return self.adb("shell", command, timeout=timeout)

    def open_debug_port(self, port):
        """The debug server of the next start answers this computer on `port`, and asks for the key of this run."""
        self.adb("forward", f"tcp:{port}", f"tcp:{port}")
        debug_key.give_to_phone(self.adb_command())

    # -- state
    def pid(self):
        return self.sh(f"pidof {self.package}").strip().split(" ")[0]

    def alive(self):
        return bool(self.pid())

    def focus(self):
        return parse_focus(self.sh("dumpsys window | grep -E 'mCurrentFocus'"))

    def foreground(self):
        return self.package in self.focus()

    def ime_shown(self):
        """Is the soft keyboard up? The window system's IME inset first, the input method service's own fields as a
        fallback; the raw dumps of the first calls go to logs/ime-*.txt so the detection can be checked against them."""
        inset = parse_ime_inset(self.sh("dumpsys window | grep -iE 'type=ime|ITYPE_IME'"))
        if self.ime_dumps < 3:
            self.ime_dumps += 1
            self.save_log(f"ime-{self.ime_dumps}.txt", "== dumpsys window (ime lines)\n" + self.sh("dumpsys window | grep -iE 'type=ime|ITYPE_IME|InputMethod'")
                          + "\n== dumpsys input_method\n" + self.sh("dumpsys input_method | head -n 120"))
        if inset is not None:
            return inset
        return parse_ime_shown(self.sh("dumpsys input_method | grep -E 'mInputShown|isInputViewShown'"))

    def find_label(self, label):
        """The centre of the first on-screen accessibility node named `label` (uiautomator dump of the window), or None."""
        self.sh("uiautomator dump /sdcard/qa-ui.xml", timeout=40)
        at = pick_target(self.sh("cat /sdcard/qa-ui.xml"), label)
        return at if at and at[0] > 0 and at[1] > 0 else None

    def tap_label(self, label, fallback=None):
        """Tap the node named `label`; when the tree does not show it, tap `fallback` (x, y) instead. -> (x, y, how)"""
        found = self.find_label(label)
        if found:
            self.tap(*found)
            return found[0], found[1], "accessibility tree"
        if fallback:
            self.tap(*fallback)
            return fallback[0], fallback[1], "fixed position"
        return None, None, "not found"

    def hide_ime(self):
        """BACK closes the keyboard when it is up (and only then: BACK on a closed keyboard leaves the app)."""
        if self.ime_shown():
            self.back()
            time.sleep(1.5)

    def resolve_activity(self):
        if self.activity:
            return self.activity
        out = self.sh(f"cmd package resolve-activity --brief -c android.intent.category.LAUNCHER {self.package}")
        last = [l for l in out.splitlines() if "/" in l]
        if last:
            comp = last[-1].strip()
            self.activity = comp.split("/", 1)[1]
            if self.activity.startswith("."):
                self.activity = self.package + self.activity
        return self.activity

    # -- the picture
    def capture(self, name):
        """One raw capture -> PNG file + signature. -> (signature, width, height)."""
        raw = self.adb("exec-out", "screencap", binary=True, timeout=60)
        sig, w, h, rgba = signature_android_raw(raw)
        self.shot_count += 1
        fname = f"{self.shot_count:02d}-{name}.png"
        write_png(self.run.shots_dir / fname, w, h, rgba)
        self.last_sig = sig
        self.last_rgba = rgba
        self.dims = (w, h)
        return sig, w, h, fname

    def look(self, step, name, expect_changed_from=None, allow_launcher=False):
        """Take a screenshot as part of `step` and judge it. -> the signature."""
        sig, w, h, fname = self.capture(name)
        step.shots.append(fname)
        flat = flat_fraction(sig)
        step.check("the screen is not one flat colour", flat < FLAT_FRACTION, f"{flat:.4f} of the samples share one colour ({w}x{h})")
        if self.home_sig is not None and not allow_launcher:
            d = sig_diff(sig, self.home_sig)
            step.check("the screen is not the launcher", d > LAUNCHER_BELOW, f"differs {d:.3f} from the home screen")
        if expect_changed_from is not None:
            d = sig_diff(sig, expect_changed_from)
            step.check("the picture changed", d > SAME_BELOW, f"differs {d:.3f} from the earlier one")
        return sig

    def alive_and_front(self, step, label=""):
        step.check(f"the process is alive{label}", self.alive(), f"pid {self.pid() or '-'}")
        step.check(f"the app has the focus{label}", self.foreground(), self.focus() or "no focused window")

    def no_crash_since(self, step, mark):
        crash = self.adb("logcat", "-d", "-b", "crash", "-v", "threadtime", timeout=60)
        mine = [l for l in crash.splitlines() if self.package in l or "libazul" in l or "azul" in l.lower()]
        new = [l for l in mine if l[:18] >= mark]
        step.check("the crash log holds nothing of the app", not new, new[0][:200] if new else "")

    def no_recreation_since(self, step, mark):
        """A configuration change the manifest handles does not recreate the activity: no new create_activity event."""
        ev = self.adb("logcat", "-b", "events", "-d", "-v", "threadtime", timeout=60)
        new = [l for l in create_activity_lines(ev, self.package) if l[:18] >= mark]
        step.check("the activity was not recreated by this change (the manifest lists it)", not new, new[0].split(":", 3)[-1].strip()[:120] if new else "")

    def now_mark(self):
        t = self.sh("date '+%m-%d %H:%M:%S'").strip()
        return t

    # -- actions
    def launch(self, cold=False):
        act = self.resolve_activity()
        flags = "-S " if cold else ""
        return self.sh(f"am start -W {flags}-n {self.package}/{act}", timeout=120)

    def resume(self):
        """What a tap on the launcher icon does: the same task comes to the front."""
        return self.sh(f"monkey -p {self.package} -c android.intent.category.LAUNCHER 1", timeout=60)

    def home(self):
        self.sh("input keyevent KEYCODE_HOME")

    def back(self):
        self.sh("input keyevent KEYCODE_BACK")

    def tap(self, x, y):
        self.sh(f"input tap {int(x)} {int(y)}")

    def swipe(self, x1, y1, x2, y2, ms=350):
        self.sh(f"input swipe {int(x1)} {int(y1)} {int(x2)} {int(y2)} {ms}")

    # a finger that STAYS down (a held pull): DOWN, MOVE ..., UP through `input motionevent` (API 29 and later; one adb process per event, so the pauses between them are the caller's)
    def touch_down(self, x, y):
        self.sh(f"input motionevent DOWN {int(x)} {int(y)}")

    def touch_move(self, x, y):
        self.sh(f"input motionevent MOVE {int(x)} {int(y)}")

    def touch_up(self, x, y):
        self.sh(f"input motionevent UP {int(x)} {int(y)}")

    def rotate(self, quarter_turns):
        self.sh("settings put system accelerometer_rotation 0")
        self.sh(f"settings put system user_rotation {quarter_turns}")

    def wait_for_front(self, timeout=40):
        """Seconds until the app is alive, has the focus and its screen is neither flat nor the launcher; None on timeout."""
        t0 = time.time()
        seen_alive = False
        while time.time() - t0 < timeout:
            alive = self.alive()
            if alive and self.foreground():
                seen_alive = True
                try:
                    sig, _w, _h, _rgba = signature_android_raw(self.adb("exec-out", "screencap", binary=True, timeout=60))
                except ValueError:
                    sig = None
                if sig and not is_flat(sig) and (self.home_sig is None or sig_diff(sig, self.home_sig) > LAUNCHER_BELOW):
                    self.last_sig = sig
                    return time.time() - t0
            elif alive:
                seen_alive = True
            elif seen_alive:
                return None           # it was running and is gone: it died, waiting longer shows nothing
            time.sleep(1.0)
        return None

    def sf_layers(self):
        """The SurfaceFlinger layers of this app's window (`dumpsys SurfaceFlinger --list`)."""
        out = self.sh("dumpsys SurfaceFlinger --list")
        return [l.strip() for l in out.splitlines() if self.package in l and "Surface(" not in l and "Task=" not in l
                and "Splash" not in l and "Background" not in l]

    def scroll_frame_stats(self, seconds=3.0):
        """Frame times while a finger scrolls for `seconds`: SurfaceFlinger keeps the present timestamps of the last 128
        frames of every layer (`--latency`), whichever renderer drew them. -> {median, p95, max, n, refresh_ms, layer} | None"""
        layers = self.sf_layers()
        if not layers:
            return None
        for layer in layers:
            self.sh(f"dumpsys SurfaceFlinger --latency-clear '{layer}'")
        w, h = self.dims
        self.swipe(w * 0.5, h * 0.72, w * 0.5, h * 0.28, int(seconds * 1000))
        best = None
        for layer in layers:
            refresh, times = parse_sf_latency(self.sh(f"dumpsys SurfaceFlinger --latency '{layer}'"))
            iv = frame_intervals_ms(times)
            if iv and (best is None or len(iv) > best[0]):
                best = (len(iv), layer, refresh, iv)
        if not best:
            return None
        n, layer, refresh, iv = best
        return {"median": percentile(iv, 50), "p95": percentile(iv, 95), "max": max(iv), "n": n, "refresh_ms": refresh, "layer": layer}

    def settle(self, seconds=2.0):
        time.sleep(seconds)

    def save_log(self, name, text):
        (self.run.logs_dir / name).write_text(text, encoding="utf-8", errors="replace")


def android_scenarios(args):
    run = Run(args.out, "android", {"label": args.label, "package": args.package, "gpu": args.gpu, "apk": os.path.basename(args.apk or "")})
    run.only = set(args.only.split(",")) if args.only else None
    dev = Android(run, args.package, args.activity, args.serial)
    if args.backend == "gpu":
        args.first_frame_timeout = max(args.first_frame_timeout, GPU_FIRST_FRAME_SECONDS)
    pts = json.loads(args.points) if args.points else {}
    P = {  # fractions of the screen, from the Widget Showcase in portrait (AzWidgets)
        "dark": (0.511, 0.113), "system": (0.234, 0.113), "text_input": (0.50, 0.332), "switch": (0.15, 0.68),
        "checkbox": (0.126, 0.844), "scroll_from": (0.5, 0.75), "scroll_to": (0.5, 0.25),
    }
    P.update({k: tuple(v) for k, v in pts.items()})
    size = {"w": 1080, "h": 2400}
    state = {"portrait": None}
    base_backend = f"AZ_BACKEND={args.backend}" if args.backend else ""

    def at(key):
        fx, fy = P[key]
        return fx * size["w"], fy * size["h"]

    # ---- 0. the device
    def s_device(s):
        info = {k: dev.sh(f"getprop {p}").strip() for k, p in
                (("model", "ro.product.model"), ("abi", "ro.product.cpu.abi"), ("api", "ro.build.version.sdk"),
                 ("release", "ro.build.version.release"), ("gles", "ro.opengles.version"),
                 ("renderer", "ro.hardware.egl"), ("qemu_gles", "ro.kernel.qemu.gles"))}
        run.meta.update({f"device_{k}": v for k, v in info.items()})
        s.note(", ".join(f"{k}={v}" for k, v in info.items()))
        dev.sh("settings put global window_animation_scale 0")
        dev.sh("settings put global transition_animation_scale 0")
        dev.sh("settings put global animator_duration_scale 0")
        dev.sh("settings put secure show_ime_with_hard_keyboard 1")
        dev.sh("settings put system accelerometer_rotation 0")
        dev.sh("settings put system user_rotation 0")
        dev.sh("input keyevent KEYCODE_WAKEUP")
        dev.sh("input keyevent 82")
        dev.sh("am broadcast -a android.intent.action.CLOSE_SYSTEM_DIALOGS")
        s.check("the device answers", bool(info["api"]), info["api"])

    run.step("00-device", "the emulator is up and quiet (animations off, rotation locked to portrait)", s_device)

    def recover(s):
        """Before a step: the device settings back to normal, and the app running in front (started again when an
        earlier step left it dead or away: that earlier step has already said so)."""
        dev.sh("settings put system user_rotation 0")
        dev.sh("settings put system font_scale 1.0")
        dev.sh("wm density reset")
        dev.sh("cmd uimode night no")
        if dev.alive() and dev.foreground():
            dev.hide_ime()           # a keyboard an earlier step left up covers half of every later picture
            return
        s.note(f"recovered: the app was {'not in front' if dev.alive() else 'dead'} before this step; started it again")
        dev.launch(cold=True)
        t = dev.wait_for_front(timeout=args.first_frame_timeout)
        s.check("the app could be started again before this step", t is not None, f"first frame after {t:.1f} s" if t is not None else "no frame")
        dev.settle(2.0)
        state["portrait"] = dev.last_sig or state["portrait"]

    run.recover = recover

    # ---- 1. the launcher baseline (what 'not the app' looks like)
    def s_home(s):
        dev.home()
        dev.settle(2.5)
        sig, w, h, fname = dev.capture("home-baseline")
        size["w"], size["h"] = w, h
        s.shots.append(fname)
        dev.home_sig = sig
        s.check("the home screen is a picture", not is_flat(sig), f"{flat_fraction(sig):.3f}")
        s.note(f"screen {w}x{h}")

    run.step("01-home-baseline", "the launcher screen before the app starts: the picture an app must differ from", s_home)

    # ---- 2. install + cold start
    def s_install(s):
        if args.apk:
            out = dev.adb("install", "-r", "-t", args.apk, timeout=240)
            s.check("adb install succeeds", "Success" in out, out.strip()[-160:])
        dev.adb("logcat", "-c")
        # the engine reads debug.az.env (KEY=VALUE;KEY=VALUE) at its start: AZ_LOG=info for its own lines, AZ_DUMP_PRESENT=1
        # for one line per presented frame ("[Android] present partial - N of M rows")
        # --backend cpu|gpu|auto: every step of this run starts the app with that renderer (the lifecycle of each backend)
        dev.sh(f"setprop debug.az.env '{render_env(base_backend)}'")
        dev.sh(f"pm grant {args.package} android.permission.POST_NOTIFICATIONS")  # harmless when not requested
        info = dev.sh(f"dumpsys package {args.package} | grep -E 'versionName|versionCode|targetSdk|requested permissions' -A0")
        dev.save_log("package.txt", dev.sh(f"dumpsys package {args.package}"))
        s.note(" ".join(info.split())[:200])

    run.step("02-install", "install the APK, clear the log", s_install)

    def s_cold(s):
        mark = dev.now_mark()
        start = dev.launch(cold=True)
        total = re.search(r"TotalTime: (\d+)", start)
        s.note(f"am start -W: TotalTime {total.group(1) if total else '?'} ms")
        if total:
            run.meta["cold_start_ms"] = int(total.group(1))      # the number that has a history across re-runs
        t = dev.wait_for_front(timeout=args.first_frame_timeout)
        s.check("a first frame appears (alive, focus, not flat, not the launcher)", t is not None,
                f"after {t:.1f} s" if t is not None else f"nothing after {args.first_frame_timeout} s")
        dev.settle(3.0)
        state["portrait"] = dev.look(s, "portrait")
        dev.alive_and_front(s)
        dev.no_crash_since(s, mark)
        # a fresh install, nothing granted: no system permission dialog may stand over the app 5 s after its first frame
        dev.settle(2.0)
        dev.sh("uiautomator dump /sdcard/qa-perm.xml", timeout=40)
        dialog = detect_permission_dialog(dev.sh("dumpsys window | grep -E 'mCurrentFocus'"), dev.sh("cat /sdcard/qa-perm.xml"), args.package)
        s.check("no system permission dialog stands over the app 5 s after its first frame (a fresh install, nothing granted)", dialog is None, dialog or "")
        # what the app costs when nothing happens
        pid = dev.pid()
        if pid:
            top = dev.sh(f"top -b -n 2 -d 2 -p {pid}", timeout=60)
            row = [l for l in top.splitlines() if l.strip().startswith(pid)]
            if row:
                s.note("idle top: " + " ".join(row[-1].split()))
            mem = dev.sh(f"dumpsys meminfo {pid} | grep -E 'TOTAL PSS|TOTAL:|Native Heap|Graphics' | head -4")
            s.note("meminfo: " + " | ".join(l.strip() for l in mem.splitlines()))

    run.step("03-cold-start", "start the app from nothing: first frame, portrait picture, cost at rest", s_cold)

    def s_modes(s):
        """AZ_BACKEND=cpu / gpu / auto through the system property the engine reads, one cold start each. Per mode: which
        renderer RAN (the engine's `[render] backend=` line), the first-frame time (the system's `Displayed`), the frame
        times of a 3 s scroll (SurfaceFlinger), the picture; then the cpu and gpu pictures compared pixel by pixel."""
        results = {}
        for mode in ("cpu", "gpu", "auto"):
            dev.sh(f"setprop debug.az.env '{render_env(f'AZ_BACKEND={mode}')}'")
            dev.adb("logcat", "-c")
            dev.launch(cold=True)
            if mode == "gpu":
                # the window while WebRender compiles its programs (the engine shows the window's own colour then) and after its first
                # frame: pictures without a verdict, to see what the window holds at each point of the GPU start
                for waited, label in ((3.0, "3s"), (5.0, "8s"), (5.0, "13s")):
                    time.sleep(waited)
                    s.shots.append(dev.capture(f"AZ_BACKEND-gpu-early-{label}")[3])
            t = dev.wait_for_front(timeout=first_frame_timeout_for(mode, args.first_frame_timeout))
            if mode == "gpu" and t is not None:
                g = wait_for_gpu_frame(lambda: dev.adb("logcat", "-d", "-v", "threadtime", timeout=120), first_frame_timeout_for(mode, args.first_frame_timeout))
                s.note("AZ_BACKEND=gpu: " + ("the engine says the GPU path presented a frame after " + f"{g:.1f} s more" if g else
                       ("the request fell back to the CPU (or names no GPU path): nothing to wait for" if g == 0.0 else "no GPU frame line within the wait: the picture may be black")))
            dev.settle(2.5)
            sig = dev.look(s, f"AZ_BACKEND-{mode}")
            rgba, dims = dev.last_rgba, dev.dims
            text = dev.adb("logcat", "-d", "-v", "threadtime", timeout=120)
            dev.save_log(f"engine-AZ_BACKEND-{mode}.txt", engine_lines(text))
            ran, requested, device = backend_ran(text)
            if ran == "unknown" and any("[Android] present" in l for l in text.splitlines()):
                ran, device = "cpu", "inferred: the CPU present path (ANativeWindow_lock) logged its frames"
            s.check(f"AZ_BACKEND={mode}: the app draws", t is not None and not is_flat(sig), f"first frame after {t:.1f} s" if t is not None else "no frame")
            # a request for the GPU that fell back says so (the one diagnostic line): the QA keeps it with the verdict
            for stage, cause in gpu_fallbacks(text):
                s.note(f"AZ_BACKEND={mode}: the engine fell back at {stage}: {cause}")
            frames = dev.scroll_frame_stats(3.0)
            mem = parse_meminfo(dev.sh(f"dumpsys meminfo {dev.pid() or '0'}", timeout=60))
            dev.settle(1.0)
            results[mode] = {"ran": ran, "requested": requested, "device": device, "rgba": rgba, "dims": dims, "first_frame_s": t,
                             "displayed_ms": displayed_ms(text, args.package), "frames": frames, "mem": mem}
        report_modes(run, s, results, args.expect_gpu, "android", hardware=args.hardware)
        dev.sh(f"setprop debug.az.env '{render_env(base_backend)}'")
        dev.launch(cold=True)       # the default start again: what the later steps compare with
        dev.wait_for_front(timeout=args.first_frame_timeout)
        dev.settle(2.5)
        state["portrait"] = dev.look(s, "default-again")

    run.step("03b-render-modes", "AZ_BACKEND=cpu, gpu, auto: which renderer ran, first frame, scroll frame times, cpu against gpu pixel by pixel", s_modes, needs_app=True)

    # ---- 3c. the GPU path's fallbacks, made to happen. AZ_GPU_FAIL=<stage> exists only in a libazul built with the cargo feature
    # `test-hooks` (the mobile-e2e variant): with `--expect-hooks` a request that does not fall back is a failure, without it
    # the step says "hook not built in" and fails nothing.
    GPU_FAIL_STAGES = ("library", "context", "surface", "make_current", "functions", "probe", "renderer", "document", "shaders",
                       "frame", "lost:2")

    def s_gpu_fail(s):
        for spec in GPU_FAIL_STAGES:
            want = gpu_fail_stage(spec)
            dev.sh(f"setprop debug.az.env '{render_env(f'AZ_BACKEND=gpu;AZ_GPU_FAIL={spec}')}'")
            dev.adb("logcat", "-c")
            mark = dev.now_mark()
            dev.launch(cold=True)
            t = dev.wait_for_front(timeout=args.first_frame_timeout)
            dev.settle(2.5)
            sig = dev.look(s, f"AZ_GPU_FAIL-{spec.replace(':', '-')}")
            text = dev.adb("logcat", "-d", "-v", "threadtime", timeout=120)
            ran, requested, device = backend_ran(text)
            falls = gpu_fallbacks(text)
            s.check(f"AZ_GPU_FAIL={spec}: the app draws (a fallback is never a blank window)", t is not None and not is_flat(sig),
                    f"first frame after {t:.1f} s" if t is not None else "no frame")
            dev.no_crash_since(s, mark)
            if ran == "gpu" and not falls:
                s.note(f"AZ_GPU_FAIL={spec}: the engine ran the GPU path to the end: this libazul has no failure hook (hook not built in)")
                s.check(f"AZ_GPU_FAIL={spec}: the failure was injected", False, "hook not built in", required=args.expect_hooks)
                continue
            stage_ok = bool(falls) and falls[-1][0] == want
            s.check(f"AZ_GPU_FAIL={spec}: the fallback names the stage {want}", stage_ok,
                    f"fallback lines: {falls or 'none'}", required=args.expect_hooks)
            s.check(f"AZ_GPU_FAIL={spec}: the CPU renderer runs after it", ran == "cpu", f"the engine's last [render] line says {ran} on {device}",
                    required=args.expect_hooks)
        dev.sh(f"setprop debug.az.env '{render_env(base_backend)}'")
        dev.launch(cold=True)
        dev.wait_for_front(timeout=args.first_frame_timeout)
        dev.settle(2.5)
        state["portrait"] = dev.look(s, "default-again-after-fail")

    run.step("03c-gpu-failure-injection", "AZ_BACKEND=gpu with AZ_GPU_FAIL=<stage> for every stage: the app still draws, on the CPU, and the log names the stage",
             s_gpu_fail, needs_app=True)

    def backend_still(s):
        """Run with --backend gpu: after every step that needs the app, the engine's LAST `[render]` line still says gpu. A surface
        that was lost and made again, a context that was rebuilt, must not have put the window on the CPU renderer without a word."""
        if args.backend != "gpu":
            return
        text = dev.adb("logcat", "-d", "-v", "threadtime", timeout=120)
        dev.save_log(f"engine-{s.name}.txt", engine_lines(text))
        ran, requested, device = backend_ran(text)
        s.check("the renderer after this step is still the GPU one", ran == "gpu", f"the engine's last [render] line says {ran} ({requested})",
                required=args.expect_gpu)

    run.after = backend_still
    def startup_section(s, texts):
        """The engine's own startup timeline (`setprop debug.az.startup 1`, master from d35a2a4b6f on): the logcat of the whole series in one
        file, the `[startup]` table of the start whose first present is the median, scripts/ci/startup_measure.py on the logcat when it
        can read one, and one more cold start with `debug.az.profile cpu` for the layout passes' own tables."""
        dev.save_log("logcat-series.txt", "\n".join(texts))
        idx = median_start(texts)
        s.check("the engine printed its startup timeline at the first present of a start (debug.az.startup 1)", idx is not None,
                f"{sum(1 for t in texts if startup_lines(t)[1])} of {len(texts)} starts have a [startup-json] line", required=False)
        if idx is not None:
            table, headline, _marks = startup_lines(texts[idx])
            dev.save_log("startup-median.txt", "\n".join(table))
            run.meta["startup_first_present_ms"] = f"{headline.get('first_present_ms')} (median start of {len(texts)}; before_library {headline.get('before_library_ms')}, layout passes {headline.get('layout_passes')})"
            run.extra_md += ["## Startup timeline of the median cold start (the engine's own `[startup]` lines)", "", "```"] + table[:60] + ["```", ""]
        measure = Path(__file__).resolve().parent / "startup_measure.py"
        if measure.exists() and "--from-log" in subprocess.run([sys.executable, str(measure), "--help"], capture_output=True, text=True).stdout:
            done = subprocess.run([sys.executable, str(measure), "--from-log", str(run.logs_dir / "logcat-series.txt"), "--label", f"{args.label} android emulator"],
                                  capture_output=True, text=True, timeout=120)
            dev.save_log("startup-measure.txt", done.stdout + done.stderr)
            run.extra_md += ["## scripts/ci/startup_measure.py on the series' logcat", "", "```"] + (done.stdout + done.stderr).splitlines()[:80] + ["```", ""]
        else:
            s.note("startup_measure.py has no --from-log here: the series' logcat is in logs/logcat-series.txt for it")
        # one more cold start with the layout profile on
        dev.sh("setprop debug.az.profile cpu")
        dev.sh(f"am force-stop {args.package}")
        dev.home()
        time.sleep(2.5)
        mark = dev.now_mark()
        dev.launch(cold=True)
        dev.wait_for_front(timeout=args.first_frame_timeout)
        dev.settle(4.0)
        text = dev.adb("logcat", "-d", "-v", "threadtime", timeout=120)
        lines = cpu_profile_lines("\n".join(l for l in text.splitlines() if l[:18] >= mark))
        dev.save_log("startup-cpu-profile.txt", "\n".join(lines))
        s.check("the layout profile printed its tables (debug.az.profile cpu)", any(l.startswith("[CPU]") for l in lines), f"{len(lines)} lines", required=False)
        if lines:
            run.extra_md += ["## The layout passes' own tables of one cold start (`debug.az.profile cpu`, the `[CPU]` and `[startup]` lines)", "", "```"] + lines[:120] + ["```", ""]
        dev.sh("setprop debug.az.profile ''")
        dev.sh("setprop debug.az.startup ''")

    def s_series(s):
        """N cold starts of the app (and of the floor APK, an empty Java Activity, when one is given), each from the
        launcher with the process gone: `am start -W` TotalTime / ThisTime / WaitTime, and the system's own events
        (am_proc_start, am_create_activity, wm_activity_launch_time) kept for the startup timeline work."""
        def stats(values):
            v = sorted(values)
            return {"min": v[0], "median": v[len(v) // 2], "max": v[-1], "n": len(v)}

        def series(pkg, act, label):
            times, timelines, texts = [], [], []
            dev.adb("logcat", "-b", "events", "-c")
            for i in range(args.series + 1):            # the first run only warms the page cache: not counted
                dev.sh(f"am force-stop {pkg}")
                dev.home()
                time.sleep(2.5)
                mark = dev.now_mark()
                out = dev.sh(f"am start -W -n {pkg}/{act}", timeout=120)
                total = re.search(r"TotalTime: (\d+)", out)
                this = re.search(r"ThisTime: (\d+)", out)
                wait = re.search(r"WaitTime: (\d+)", out)
                if i > 0 and total:
                    times.append({"total": int(total.group(1)), "this": int(this.group(1)) if this else None,
                                  "wait": int(wait.group(1)) if wait else None})
                time.sleep(3.0)
                if i > 0:
                    # what the user waits for: the system's START of the activity -> the engine's first line -> the first picture
                    # (the logcat of this start only; the engine logs at AZ_LOG=info with AZ_DUMP_PRESENT=1 on the QA's default env)
                    text = dev.adb("logcat", "-d", "-v", "threadtime", timeout=120)
                    fresh = "\n".join(l for l in text.splitlines() if l[:18] >= mark)
                    texts.append(fresh)
                    timelines += start_timelines(fresh, pkg)[-1:]
            events = dev.adb("logcat", "-b", "events", "-d", "-v", "threadtime", timeout=60)
            dev.save_log(f"events-{label}.txt", "\n".join(l for l in events.splitlines() if pkg in l))
            dev.save_log(f"start-timeline-{label}.json", json.dumps({"records": timelines, "summary": summarize_timelines(timelines)}, indent=1))
            dev.sh(f"am force-stop {pkg}")
            return times, timelines, texts

        run.extra_md += ["## How to read the startup numbers", "", STARTUP_METRIC_NOTE, ""]    # (not a step note: the notes column is cut at 300 characters)
        if args.startup:
            dev.sh("setprop debug.az.startup 1")       # the engine's startup timeline (AZ_STARTUP has no environment on Android)
        mine, mine_timelines, mine_texts = series(args.package, dev.resolve_activity(), "app")
        tl = summarize_timelines(mine_timelines)
        if tl:
            def at(key):
                return f"{tl[key]['median']} ms" if key in tl else "n/a"
            run.meta["start_timeline_ms"] = (f"from the system's START: fork {at('proc')}, android_main {at('main')}, system Displayed {at('displayed')}, "
                                             f"first full present of the engine {at('present')}; the engine's share (android_main to first present) {at('main_to_present')} "
                                             f"(medians of n={tl.get('present', {}).get('n', 0)})")
            s.note(run.meta["start_timeline_ms"])
        if mine:
            st = stats([t["total"] for t in mine])
            run.meta["cold_start_series_ms"] = f"median {st['median']} min {st['min']} max {st['max']} (n={st['n']})"
            s.note(f"{args.package}: TotalTime ms {[t['total'] for t in mine]}; median {st['median']}")
        s.check(f"{args.series} cold starts of the app were measured", len(mine) == args.series, f"{len(mine)} measured")
        if args.floor_apk:
            out = dev.adb("install", "-r", "-t", args.floor_apk, timeout=120)
            s.check("the floor APK installs", "Success" in out, out.strip()[-120:], required=False)
            floor, _floor_timelines, _floor_texts = series("com.azul.floor", ".FloorActivity", "floor")
            if floor:
                fs = stats([t["total"] for t in floor])
                run.meta["floor_start_series_ms"] = f"median {fs['median']} min {fs['min']} max {fs['max']} (n={fs['n']})"
                s.note(f"floor (an empty Java Activity): TotalTime ms {[t['total'] for t in floor]}; median {fs['median']}")
                if mine:
                    s.note(f"the app costs {st['median'] - fs['median']} ms more than the floor at the median")
            dev.sh("pm uninstall com.azul.floor")
        if args.startup:
            startup_section(s, mine_texts)
        dev.launch(cold=True)
        dev.wait_for_front(timeout=args.first_frame_timeout)
        dev.settle(2.5)
        state["portrait"] = dev.look(s, "after-series")

    if args.series:
        run.step("03d-cold-start-series", "N cold starts from the launcher: the app against the floor (an empty Java Activity)", s_series, needs_app=True)

    def s_tap_label(s):
        """Press the button the accessibility tree names `--tap-label`: a tap, then a long press, then a tap 40 px higher, each
        followed by 3 s and a picture; the step passes when ANY of them changes the screen, and says which did. (AzCompanion's
        'Try without Mac' changed nothing on a tap: is it the touch path or the button?)"""
        mark = dev.now_mark()
        before = dev.look(s, "before-label-tap")
        found = dev.find_label(args.tap_label)
        s.check(f"the accessibility tree names {args.tap_label!r} with a position", bool(found), str(found))
        if not found:
            return
        x, y = found
        run.meta["tap_label_at"] = f"{args.tap_label!r} ({x}, {y})"
        s.note(f"{args.tap_label!r} is at ({x}, {y}) in the accessibility tree")
        outcomes = []
        for how, action in (("tap", lambda: dev.tap(x, y)),
                            ("long press 800 ms", lambda: dev.swipe(x, y, x, y, 800)),
                            ("tap 40 px higher", lambda: dev.tap(x, y - 40))):
            action()
            dev.settle(3.0)
            sig = dev.look(s, "after-" + how.split(" ")[0] + ("-" + how.split(" ")[1] if how.startswith("tap 40") else ""))
            d = sig_diff(sig, before)
            outcomes.append((how, d))
            if d > SAME_BELOW:
                break
        s.check("pressing the button changes the screen", any(d > SAME_BELOW for _h, d in outcomes),
                "; ".join(f"{h}: differs {d:.3f}" for h, d in outcomes))
        dev.alive_and_front(s)
        dev.no_crash_since(s, mark)

    if args.tap_label:
        run.step("03e-tap-label", f"press the button {args.tap_label!r} (a tap, a long press, a tap 40 px higher): the screen must change", s_tap_label, needs_app=True)

    def s_ui_dump(s):
        dev.sh("uiautomator dump /sdcard/qa-ui.xml", timeout=40)
        xml = dev.sh("cat /sdcard/qa-ui.xml")
        dev.save_log("uiautomator.xml", xml)
        nodes = parse_bounds(xml)
        s.note(f"{len(nodes)} labelled accessibility nodes; first: " + ", ".join(repr(n[0]) for n in nodes[:8]))
        s.check("the app exposes labelled nodes to the accessibility service (TalkBack / uiautomator)", len(nodes) > 0,
                f"{len(nodes)} nodes", required=False)

    run.step("04-accessibility-tree", "what uiautomator sees of the window", s_ui_dump, needs_app=True)

    # ---- 3. touch
    def s_scroll(s):
        mark = dev.now_mark()
        x1, y1 = at("scroll_from")
        x2, y2 = at("scroll_to")
        dev.swipe(x1, y1, x2, y2, 400)
        dev.settle(1.5)
        after = dev.look(s, "scrolled-down", expect_changed_from=state["portrait"])
        dev.swipe(x2, y2, x1, y1, 400)
        dev.swipe(x2, y2, x1, y1, 400)
        dev.settle(1.5)
        back = dev.look(s, "scrolled-back-up")
        s.check("scrolling back returns to the first picture", sig_diff(back, state["portrait"]) < 0.05,
                f"differs {sig_diff(back, state['portrait']):.3f}", required=False)
        dev.alive_and_front(s)
        dev.no_crash_since(s, mark)

    run.step("05-swipe-scroll", "a finger swipe scrolls the page and back", s_scroll, needs_app=True)

    def s_tap_dark(s):
        mark = dev.now_mark()
        before = dev.look(s, "before-tap")
        x, y, how = dev.tap_label("Dark", fallback=at("dark"))
        s.note(f"tapped Dark at ({x:.0f}, {y:.0f}) from the {how}")
        dev.settle(1.5)
        after = dev.look(s, "after-tap-dark", expect_changed_from=before)
        dev.tap_label("System", fallback=at("system"))   # back to the system scheme
        dev.settle(1.0)
        dev.alive_and_front(s)
        dev.no_crash_since(s, mark)

    run.step("06-tap-mode-button", "a tap on the Mode switch (Dark) changes the page", s_tap_dark, needs_app=True)

    def s_slop(s):
        """The Android shell's touch slop (a finger pans only after 8 dp): a tap that wobbles 3 px is still a click, and a swipe that
        starts on a button does not click it when the finger lifts. Read from the accessibility tree's `checked` of the Dark item."""
        mark = dev.now_mark()

        def checked(label):
            dev.sh("uiautomator dump /sdcard/qa-ui.xml", timeout=40)
            return node_checked(dev.sh("cat /sdcard/qa-ui.xml"), label)

        found = dev.find_label("Dark")
        if not found or checked("Dark") is None:
            s.note("no checkable node named Dark: these checks are AzWidgets' (the segmented Mode control); skipped")
            return
        x, y = found
        dev.sh(f"input touchscreen swipe {x} {y} {x + 3} {y + 3} 60")
        dev.settle(1.5)
        wobble = checked("Dark")
        dev.look(s, "slop-after-wobbling-tap")
        s.check("a tap that moves 3 px is still a click (touch slop)", wobble is True, f"Dark checked: {wobble}")
        dev.tap_label("System", fallback=at("system"))
        dev.settle(1.0)
        s.check("back to System by a plain tap", checked("Dark") is False, f"Dark checked: {checked('Dark')}")
        dev.swipe(x, y, x, y + 300, 250)             # starts on the button, moves far past the slop, lifts
        dev.settle(1.5)
        swiped = checked("Dark")
        dev.look(s, "slop-after-swipe-from-button")
        s.check("a swipe that starts on a button does not click it when the finger lifts", swiped is False, f"Dark checked: {swiped}")
        dev.tap_label("System", fallback=at("system"))
        dev.settle(1.0)
        dev.alive_and_front(s)
        dev.no_crash_since(s, mark)

    run.step("06b-touch-slop", "a tap that wobbles 3 px clicks; a swipe from a button does not click it", s_slop, needs_app=True)

    def s_keyboard(s):
        mark = dev.now_mark()
        s.check("the keyboard is hidden before the tap", not dev.ime_shown(), "", required=False)
        x, y, how = dev.tap_label("TextInput", fallback=at("text_input"))
        s.note(f"tapped the TextInput field at ({x:.0f}, {y:.0f}) from the {how}")
        dev.settle(2.5)
        shown = dev.ime_shown()
        s.check("tapping a text field shows the soft keyboard", shown, "the window system says " + ("shown" if shown else "hidden"))
        dev.sh("input text hello%sazul")
        dev.settle(1.0)
        typed = dev.look(s, "keyboard-and-text")
        if shown:
            dev.back()
            dev.settle(1.5)
            s.check("the keyboard hides again", not dev.ime_shown(), "")
        dev.look(s, "keyboard-hidden")
        dev.alive_and_front(s)
        dev.no_crash_since(s, mark)

    run.step("07-keyboard", "tap a text field, type, hide the keyboard", s_keyboard, needs_app=True)

    # ---- 4. rotation
    def s_landscape(s):
        mark = dev.now_mark()
        dev.rotate(1)
        dev.settle(3.0)
        sig = dev.look(s, "landscape")
        w, h = dev.dims
        s.check("the screen is wider than tall", w > h, f"{w}x{h}")
        dev.alive_and_front(s)
        s.check("the layout changed with the rotation", sig_diff(sig, state["portrait"]) > SAME_BELOW, f"{sig_diff(sig, state['portrait']):.3f}")
        dev.tap(w * 0.5, h * 0.5)   # a tap in landscape lands somewhere sensible
        dev.settle(1.0)
        dev.look(s, "landscape-after-tap")
        dev.rotate(0)
        dev.settle(3.0)
        again = dev.look(s, "portrait-again")
        w2, h2 = dev.dims
        s.check("back in portrait the screen is taller than wide", h2 > w2, f"{w2}x{h2}")
        s.check("portrait looks like portrait did", sig_diff(again, state["portrait"]) < 0.10, f"differs {sig_diff(again, state['portrait']):.3f}", required=False)
        dev.alive_and_front(s)
        dev.no_crash_since(s, mark)

    run.step("08-rotate", "landscape, a tap, portrait again", s_landscape, needs_app=True)

    # ---- 5. leaving and coming back
    def s_home_resume(s):
        mark = dev.now_mark()
        before = dev.look(s, "before-home")
        dev.home()
        dev.settle(2.5)
        away, *_ = dev.capture("home-pressed")
        s.shots.append(f"{dev.shot_count:02d}-home-pressed.png")
        s.check("the launcher is showing", sig_diff(away, dev.home_sig) < 0.05, f"differs {sig_diff(away, dev.home_sig):.3f} from the baseline")
        s.check("the process survives going home", dev.alive(), f"pid {dev.pid() or '-'}")
        dev.resume()
        t = dev.wait_for_front(timeout=30)
        s.check("the app is back in front", t is not None, f"after {t:.1f} s" if t is not None else "not back after 30 s")
        dev.settle(1.5)
        after = dev.look(s, "resumed")
        # REQUIRED: a window that came back black (the surface was recreated and nothing asked for a repaint) is a failure
        s.check("the window shows the picture it had before (it was repainted after the return)", sig_diff(after, before) < 0.08, f"differs {sig_diff(after, before):.3f}")
        dev.alive_and_front(s)
        dev.no_crash_since(s, mark)

    run.step("09-home-and-resume", "home, then the launcher icon: same process, same picture", s_home_resume, needs_app=True)

    def s_background(s):
        mark = dev.now_mark()
        pid0 = dev.pid()
        before = dev.look(s, "before-background")
        dev.home()
        time.sleep(6)
        # an app in the background draws nothing and costs nothing: CPU over 3 s at 6 s in (a battery question, a finding when high)
        pid_bg = dev.pid()
        if pid_bg:
            top = dev.sh(f"top -b -n 2 -d 3 -p {pid_bg}", timeout=60)
            rows = [l for l in top.splitlines() if l.strip().startswith(pid_bg)]
            if rows:
                cols = rows[-1].split()
                cpu = next((c for c in cols if re.fullmatch(r"\d+(\.\d+)?", c) and "." in c), None)
                if cpu is not None:
                    s.check("the app is quiet in the background (CPU under 5 %)", float(cpu) < 5.0, f"{cpu} % of one core over 3 s", required=False)
                s.note("background top: " + " ".join(cols))
        time.sleep(1)
        s.check("alive after 10 s in the background", dev.alive(), f"pid {dev.pid() or '-'}")
        dev.resume()
        t = dev.wait_for_front(timeout=30)
        s.check("the app is back in front", t is not None, f"after {t:.1f} s" if t is not None else "not back after 30 s")
        dev.settle(1.5)
        after = dev.look(s, "after-10s-background")
        s.check("same process as before", dev.pid() == pid0, f"{pid0} -> {dev.pid()}", required=False)
        s.check("the window shows the picture it had before (it was repainted after the return)", sig_diff(after, before) < 0.08, f"differs {sig_diff(after, before):.3f}")
        dev.no_crash_since(s, mark)

    run.step("10-background-10s", "ten seconds in the background, then back", s_background, needs_app=True)

    def s_memory(s):
        mark = dev.now_mark()
        before = dev.look(s, "before-trim")
        out = dev.sh(f"am send-trim-memory {dev.pid()} RUNNING_CRITICAL")
        s.note(f"am send-trim-memory RUNNING_CRITICAL: {out.strip()[:100] or 'ok'}")
        dev.settle(2.0)
        after = dev.look(s, "after-trim")
        dev.alive_and_front(s)
        dev.no_crash_since(s, mark)

    run.step("11-memory-pressure", "onTrimMemory(RUNNING_CRITICAL) while in the foreground", s_memory, needs_app=True)

    # ---- 6. configuration changes
    def s_dark(s):
        mark = dev.now_mark()
        base = dev.look(s, "light-system")
        dev.sh("cmd uimode night yes")
        # SLOW or MISSING? the picture after 3 s and again after 6 s: a change by 3 s is fine, a change only by 6 s says the
        # theme arrives late, no change at 6 s says the app never took the system's night mode
        dev.settle(3.0)
        sig3, *_r = dev.capture("system-dark-3s")
        d3 = sig_diff(sig3, base)
        dev.settle(3.0)
        dark = dev.look(s, "system-dark", expect_changed_from=base)
        d6 = sig_diff(dark, base)
        verdict = "changed by 3 s" if d3 > SAME_BELOW else ("changed only by 6 s: SLOW" if d6 > SAME_BELOW else "did not change in 6 s: MISSING")
        s.note(f"the app's picture against the light one: {d3:.3f} at 3 s, {d6:.3f} at 6 s: {verdict}")
        dev.alive_and_front(s)
        dev.sh("cmd uimode night no")
        dev.settle(2.5)
        dev.look(s, "system-light-again")
        dev.no_recreation_since(s, mark)
        dev.no_crash_since(s, mark)

    run.step("12-system-dark-mode", "the system switches to dark mode and back (a configuration change)", s_dark, needs_app=True)

    def s_font(s):
        mark = dev.now_mark()
        base = dev.look(s, "font-1.0")
        dev.sh("settings put system font_scale 1.5")
        dev.settle(3.0)
        big = dev.look(s, "font-1.5")
        s.check("the page reacts to the font scale", sig_diff(big, base) > SAME_BELOW, f"differs {sig_diff(big, base):.3f}", required=text_size_hard())
        if not sig_diff(big, base) > SAME_BELOW:
            s.note(TEXT_SIZE_IGNORED.format(what="font scale 1.5", diff=sig_diff(big, base)))      # an informational check that fails must not hide behind PASS
        dev.alive_and_front(s)
        dev.sh("settings put system font_scale 1.0")
        dev.settle(2.5)
        dev.no_recreation_since(s, mark)
        dev.no_crash_since(s, mark)

    run.step("13-font-scale", "the system font scale goes to 1.5 and back", s_font, needs_app=True)

    def s_density(s):
        mark = dev.now_mark()
        dev.sh("wm density 480")
        dev.settle(3.0)
        dense = dev.look(s, "density-480")
        dev.alive_and_front(s)
        dev.sh("wm density reset")
        dev.settle(3.0)
        dev.look(s, "density-reset")
        dev.alive_and_front(s, " after the reset")
        dev.no_recreation_since(s, mark)
        dev.no_crash_since(s, mark)

    run.step("14-display-density", "the display density changes under the running app and back", s_density, needs_app=True)

    # ---- 7. leaving for good and coming back
    def s_back(s):
        mark = dev.now_mark()
        pid0 = dev.pid()
        dev.back()
        dev.settle(3.0)
        s.note(f"after BACK: alive={dev.alive()} focus={dev.focus() or '-'}")
        dev.look(s, "after-back", allow_launcher=True)
        dev.resume()
        t = dev.wait_for_front(timeout=40)
        s.check("a launch after BACK shows the app again (frame in time)", t is not None,
                f"after {t:.1f} s" if t is not None else "no frame after 40 s")
        dev.settle(2.0)
        dev.look(s, "relaunch-after-back")
        dev.alive_and_front(s)
        s.note(f"pid {pid0} -> {dev.pid() or '-'}")
        dev.no_crash_since(s, mark)

    run.step("15-back-then-relaunch", "BACK ends the app (its process too, on purpose); starting it again is a cold start that shows it", s_back, needs_app=True)

    def s_cold2(s):
        mark = dev.now_mark()
        dev.sh(f"am force-stop {args.package}")
        dev.settle(1.0)
        s.check("the process is gone after force-stop", not dev.alive(), "")
        dev.launch(cold=False)
        t = dev.wait_for_front(timeout=40)
        s.check("a cold start after force-stop shows a frame", t is not None, f"after {t:.1f} s" if t is not None else "no frame after 40 s")
        dev.settle(2.0)
        dev.look(s, "cold-start-2")
        dev.alive_and_front(s)
        dev.no_crash_since(s, mark)

    run.step("16-force-stop-cold-start", "kill the process, start again", s_cold2, needs_app=True)

    def s_kill_bg(s):
        mark = dev.now_mark()
        dev.home()
        dev.settle(2.0)
        out = dev.sh(f"am kill {args.package}")
        dev.settle(1.5)
        s.note(f"am kill (what the system does to a background app under memory pressure): alive afterwards = {dev.alive()}")
        dev.resume()
        t = dev.wait_for_front(timeout=40)
        s.check("coming back after the system killed it shows a frame", t is not None, f"after {t:.1f} s" if t is not None else "no frame after 40 s")
        dev.settle(2.0)
        dev.look(s, "after-system-kill")
        dev.alive_and_front(s)
        dev.no_crash_since(s, mark)

    run.step("17-killed-in-background", "the system kills the app while it is in the background; the user returns", s_kill_bg, needs_app=True)

    def s_monkey(s):
        mark = dev.now_mark()
        out = dev.sh(f"monkey -p {args.package} --pct-touch 90 --pct-motion 10 --pct-nav 0 --pct-majornav 0 --pct-syskeys 0 "
                     f"--pct-appswitch 0 --throttle 40 -s 42 300", timeout=240)
        s.note("monkey: " + " ".join(out.strip().splitlines()[-2:])[:200])
        dev.settle(2.0)
        dev.look(s, "after-monkey")
        dev.alive_and_front(s)
        dev.no_crash_since(s, mark)

    run.step("18-monkey", "300 random touches and drags (fixed seed)", s_monkey, needs_app=True)

    def pss_kb(pid):
        text = dev.sh(f"dumpsys meminfo {pid} | grep -E 'TOTAL PSS|TOTAL:' | head -n 2")
        m = re.search(r"TOTAL PSS:\s+(\d+)", text) or re.search(r"TOTAL:?\s+(\d+)", text)
        return int(m.group(1)) if m else None

    def s_soak(s):
        """Rotate eight times (portrait, landscape, portrait ...) and look at what the process holds: a leak per rotation (a
        pixmap, a layout, a window never dropped) shows as growth. Required: alive, in front, growth under 100 MB; the number is
        in the notes."""
        mark = dev.now_mark()
        pid = dev.pid()
        before = pss_kb(pid) if pid else None
        for _ in range(8):
            dev.rotate(1)
            dev.settle(1.5)
            dev.rotate(0)
            dev.settle(1.5)
        dev.look(s, "after-rotation-soak")
        after = pss_kb(dev.pid() or pid)
        if before and after:
            s.note(f"PSS {before // 1024} MB before, {after // 1024} MB after eight rotation pairs ({(after - before) // 1024:+d} MB)")
            s.check("eight rotation pairs leave the process's memory within 100 MB", after - before < 100 * 1024, f"{(after - before) // 1024:+d} MB")
        dev.alive_and_front(s)
        dev.no_crash_since(s, mark)

    run.step("18b-rotation-soak", "eight rotations there and back: alive, in front, memory growth", s_soak, needs_app=True)

    # ---- the logs
    def s_logs(s):
        full = dev.adb("logcat", "-d", "-v", "threadtime", timeout=120)
        dev.save_log("logcat.txt", full)
        dev.save_log("logcat-crash.txt", dev.adb("logcat", "-d", "-b", "crash", "-v", "threadtime"))
        dev.save_log("exit-info.txt", dev.sh(f"dumpsys activity exit-info {args.package}"))
        dev.save_log("meminfo.txt", dev.sh(f"dumpsys meminfo {args.package}"))
        dev.save_log("window.txt", dev.sh("dumpsys window | grep -E 'mCurrentFocus|mFocusedApp|Rotation|mDisplayRotation' | head -20"))
        bad = fatal_lines(full, args.package)
        s.check("no fatal line of the app in the whole log", not bad, bad[0][:240] if bad else "")
        exits = parse_exit_reasons(dev.sh(f"dumpsys activity exit-info {args.package}"))
        crashes = [e for e in exits if e[2] in CRASH_EXIT_REASONS]
        s.check("no exit of the app was a crash or an ANR (the system's own exit reasons)", not crashes,
                "; ".join(f"{e[0]} pid {e[1]}: {e[3]}" for e in crashes[:3]))
        s.note("exit reasons, newest first: " + ", ".join(f"{e[3]}" for e in exits[:8]))
        shown = [l.split("ActivityTaskManager:")[-1].strip() for l in full.splitlines() if "Displayed" in l and run.meta.get("package", "") in l]
        if shown:
            s.note("Displayed: " + " | ".join(x[:110] for x in shown[:6]))
        present = [l for l in full.splitlines() if "present" in l and "rows" in l and "[Android]" in l]
        partial = sum(1 for l in present if "present partial" in l)
        s.note(f"{len(present)} present lines: {partial} partial, {len(present) - partial} full" + (f"; first: {present[0].split('RustStdoutStderr:')[-1].strip()[:100]}" if present else ""))
        rust = [l for l in full.splitlines() if "RustStdoutStderr" in l]
        s.note(f"{len(rust)} lines from the app's stdout/stderr; {len(full.splitlines())} log lines in all")
        warn = [l for l in rust if " W " in l or "WARN" in l or "ERROR" in l]
        s.note(f"{len(warn)} warning/error lines from the engine (first: {(warn[0].split('RustStdoutStderr:')[-1].strip()[:140] if warn else '-')})")

    run.step("19-logs", "the whole log: nothing fatal, what the engine said", s_logs)
    run.write()
    return run



# ---------------------------------------------------------------------------------------------
# iOS Simulator
# ---------------------------------------------------------------------------------------------
class IOS:
    """One app on a booted simulator, driven with `xcrun simctl` (no idb: nothing to install on the runner)."""

    def __init__(self, run, udid, bundle, exe, app_dir=None):
        self.run, self.udid, self.bundle, self.exe, self.app_dir = run, udid, bundle, exe, app_dir
        self.home_sig = None
        self.last_sig = None
        self.dims = (0, 0)
        self.shot_count = 0
        self.launch_count = 0
        # the launch that STARTED the running process: its console is the process's (a warm launch of a running app writes none)
        self.process_launch = 0
        # the renderer the running process asked for (AZ_BACKEND of its cold launch; the e2e session sets it in the environment)
        self.process_backend = ""
        self.started = time.strftime("%Y-%m-%dT%H:%M:%S")
        self.gui = False
        # what EVERY launch of this run sets in the app's environment (`--backend gpu`: AZ_BACKEND=gpu), under the extra_env of a launch
        self.base_env = {}

    def x(self, *cmd, timeout=120, env=None):
        try:
            p = subprocess.run(list(cmd), capture_output=True, timeout=timeout, env=env)
        except subprocess.TimeoutExpired:
            return 124, "", "timeout"
        return p.returncode, p.stdout.decode("utf-8", "replace"), p.stderr.decode("utf-8", "replace")

    def simctl(self, *args, timeout=120, env=None):
        return self.x("xcrun", "simctl", *args, timeout=timeout, env=env)

    def to_file(self, log_name, *cmd, timeout=600):
        """Run a command with its output going straight into logs/<log_name> (a FILE, not a pipe: the first trial run of this
        harness hung for an hour in `log show` because a killed command's children kept a pipe open). -> (rc, the file's text)"""
        path = self.run.logs_dir / log_name
        with open(path, "wb") as fh:
            try:
                rc = subprocess.run(list(cmd), stdout=fh, stderr=subprocess.STDOUT, timeout=timeout).returncode
            except subprocess.TimeoutExpired:
                rc = 124
        return rc, path.read_text(encoding="utf-8", errors="replace")

    def fire(self, *args, wait=25):
        """`simctl <args>` that is allowed to run on in the background: waits `wait` seconds for it, never kills it, never
        blocks longer (launches and the like). -> its output so far"""
        proc = subprocess.Popen(["xcrun", "simctl"] + list(args), stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        try:
            out, _e = proc.communicate(timeout=wait)
        except subprocess.TimeoutExpired:
            return "(still running after %d s)" % wait
        return out.decode("utf-8", "replace")

    # -- state
    def pid(self):
        _rc, out, _err = self.simctl("spawn", self.udid, "launchctl", "list")
        for line in out.splitlines():
            if f"UIKitApplication:{self.bundle}" in line:
                first = line.split()[0] if line.split() else "-"
                return "" if first in ("-", "0") else first
        return ""

    def alive(self):
        return bool(self.pid())

    def rss_mb(self):
        """The resident memory of the app's process in MB (a Simulator app is a process of the host: `ps` reads it), or None."""
        pid = self.pid()
        if not pid:
            return None
        rc, out, _e = self.x("ps", "-o", "rss=", "-p", str(pid), timeout=20)
        try:
            return int(out.strip()) / 1024.0 if rc == 0 else None
        except ValueError:
            return None

    # -- the picture
    def capture(self, name, keep=True):
        """PNG from simctl; the signature from a small BMP made of it with sips. -> (signature, w, h, filename).
        `keep=False` (the polls of wait_for_front) writes into the system temp folder and counts no picture: nothing of
        this script deletes a file, temp files stay in the runner's temp folder."""
        if keep:
            self.shot_count += 1
            fname = f"{self.shot_count:02d}-{name}.png"
            path = self.run.shots_dir / fname
        else:
            fname = ""
            path = Path(tempfile.gettempdir()) / f"azqa-{os.getpid()}-poll.png"
        rc, _o, err = self.simctl("io", self.udid, "screenshot", "--type=png", str(path), timeout=90)
        if rc != 0 or not path.exists():
            raise RuntimeError(f"simctl io screenshot failed: {err.strip()[:200]}")
        w, h = png_size(path)
        small = Path(tempfile.gettempdir()) / f"azqa-{os.getpid()}-sig-{time.time_ns()}.bmp"
        rc, _o, err = self.x("sips", "-z", "240", "120", "--setProperty", "format", "bmp", str(path), "--out", str(small), timeout=60)
        if rc != 0 or not small.exists():
            raise RuntimeError(f"sips could not reduce the picture: {err.strip()[:200]}")
        sig, _sw, _sh, _px = parse_bmp(small.read_bytes())
        self.dims = (w, h)
        if keep:
            self.last_png = path
        return sig, w, h, fname

    def last_rgba_full(self):
        """The full-resolution pixels of the last picture (sips makes a BMP of the PNG). -> (rgba, w, h) | None"""
        if not getattr(self, "last_png", None):
            return None
        big = Path(tempfile.gettempdir()) / f"azqa-{os.getpid()}-full-{time.time_ns()}.bmp"
        rc, _o, _e = self.x("sips", "--setProperty", "format", "bmp", str(self.last_png), "--out", str(big), timeout=120)
        if rc != 0 or not big.exists():
            return None
        _sig, w, h, rgba = parse_bmp(big.read_bytes())
        return rgba, w, h

    def console_text(self, launch_no=None):
        """What the app wrote to stdout and stderr in launch number `launch_no` (default: the last)."""
        n = launch_no or self.launch_count
        out = ""
        for suffix in ("out", "err"):
            f = self.run.logs_dir / f"console-{n}.{suffix}.txt"
            if f.exists():
                out += f.read_text(errors="replace") + "\n"
        return out

    def process_console(self):
        """What the RUNNING process wrote since it started: the console of the cold launch that started it."""
        return self.console_text(self.process_launch or None)

    def process_marker(self):
        """How much the running process has written so far: the line counts of its two console files. `process_since` gives what it
        wrote after. (Not `len(process_console().splitlines())`: that text has a blank line where the two files are joined, which
        moves by one every time the file grows, and the first new line would be lost.)"""
        counts = []
        for suffix in ("out", "err"):
            f = self.run.logs_dir / f"console-{self.process_launch or self.launch_count}.{suffix}.txt"
            counts.append(len(f.read_text(errors="replace").splitlines()) if f.exists() else 0)
        return tuple(counts)

    def process_since(self, marker):
        """The lines the running process wrote after `marker` (from `process_marker`): stdout's, then stderr's."""
        lines = []
        for suffix, seen in zip(("out", "err"), marker):
            f = self.run.logs_dir / f"console-{self.process_launch or self.launch_count}.{suffix}.txt"
            if f.exists():
                lines += f.read_text(errors="replace").splitlines()[seen:]
        return lines

    # -- the engine's debug server (a `mobile-e2e` app; the Simulator shares the host's loopback)
    def server_op(self, port, op, timeout=30, **params):
        """One request to the debug server. -> the decoded answer; raises OSError / URLError when nothing answers."""
        body = json.dumps(dict(params, op=op)).encode("utf-8")
        req = urllib.request.Request(f"http://127.0.0.1:{port}/", data=body, method="POST")
        with debug_key.urlopen(req, timeout=timeout) as response:
            text = response.read().decode("utf-8") or "{}"
        try:
            return json.loads(text)
        except ValueError:
            return {"status": "error", "raw": text[:200]}

    def server_up(self, port, seconds=8):
        """Does a debug server answer `get_state` on `port` within `seconds`? -> its answer, or None (a build without the server)."""
        t0 = time.time()
        while True:
            try:
                answer = self.server_op(port, "get_state", timeout=3)
                if isinstance(answer, dict) and answer.get("status") != "error":
                    return answer
            except (urllib.error.URLError, OSError, TimeoutError, ValueError):
                pass
            if time.time() - t0 >= seconds:
                return None
            time.sleep(1.0)

    def swipe_frame_stats(self, port, state, seconds=4.0):
        """A finger drags the page up and down for `seconds` through the server's in-process touch events (one move per frame: the
        engine reads the touch once a frame), and the engine's own `[render] frames` lines written during it say how the frames came
        (`swipe_windows`: the full seconds of the swipe, not the tail of a burst before it). The page scrolls both ways, so the swipe
        never runs out of page. -> (summarize_frames of those lines | None, the touch moves made, the seconds they took)"""
        scale = (find_key(state, "dpi") or 288.0) / 96.0          # an iPhone: 3 device pixels per logical one
        width = find_key(state, "logical_width") or self.dims[0] / scale
        height = find_key(state, "logical_height") or self.dims[1] / scale
        x, top, bottom = width * 0.5, height * 0.3, height * 0.7
        before = self.process_marker()
        self.server_op(port, "touch_start", id=1, x=x, y=bottom)
        self.server_op(port, "wait_frame")
        t0 = time.time()
        made, pos, direction = 0, 0.0, 1.0
        while time.time() - t0 < seconds:
            self.server_op(port, "touch_move", id=1, x=x, y=bottom + (top - bottom) * pos)
            self.server_op(port, "wait_frame")
            made += 1
            pos += 0.04 * direction
            if pos >= 1.0 or pos <= 0.0:                          # the finger turns round at the ends
                direction = -direction
                pos = max(0.0, min(1.0, pos))
        took = time.time() - t0
        self.server_op(port, "touch_end", id=1)
        self.server_op(port, "wait_frame")
        self.settle(1.5)
        lines = self.process_since(before)
        return summarize_frames(swipe_windows("\n".join(lines))), made, took

    def idle_windows(self, seconds=4.0):
        """Nothing touches the app for `seconds`: the engine's frames lines of full seconds written meanwhile. A window that is not
        animating presents nothing, so there must be none: one is a window that draws continuously while it shows the same picture
        (power). -> [the dicts of `engine_frames`]"""
        before = self.process_marker()
        time.sleep(seconds)
        return swipe_windows("\n".join(self.process_since(before)))

    def look(self, step, name, expect_changed_from=None, allow_launcher=False):
        sig, w, h, fname = self.capture(name)
        step.shots.append(fname)
        flat = flat_fraction(sig)
        step.check("the screen is not one flat colour", flat < FLAT_FRACTION, f"{flat:.4f} of the samples share one colour ({w}x{h})")
        if self.home_sig is not None and not allow_launcher:
            d = sig_diff(sig, self.home_sig)
            step.check("the screen is not the home screen", d > LAUNCHER_BELOW, f"differs {d:.3f} from the home screen")
        if expect_changed_from is not None:
            d = sig_diff(sig, expect_changed_from)
            step.check("the picture changed", d > SAME_BELOW, f"differs {d:.3f} from the earlier one")
        return sig

    def alive_step(self, step, label=""):
        step.check(f"the process is alive{label}", self.alive(), f"pid {self.pid() or '-'}")

    # -- actions
    def launch(self, extra_env=None, cold=True):
        self.launch_count += 1
        if cold:
            self.process_launch = self.launch_count
        env = dict(os.environ)
        env["SIMCTL_CHILD_AZ_LOG"] = "info"
        env["SIMCTL_CHILD_AZ_STARTUP"] = "1"        # the engine's own startup timeline: its last mark says where a start stops
        env["SIMCTL_CHILD_RUST_BACKTRACE"] = "1"
        for k, v in self.base_env.items():
            env["SIMCTL_CHILD_" + k] = v
        for k, v in (extra_env or {}).items():
            env["SIMCTL_CHILD_" + k] = v
        if cold:
            self.process_backend = env.get("SIMCTL_CHILD_AZ_BACKEND", "").strip().lower()
        out_f = self.run.logs_dir / f"console-{self.launch_count}.out.txt"
        err_f = self.run.logs_dir / f"console-{self.launch_count}.err.txt"
        cmd = ["launch"] + (["--terminate-running-process"] if cold else []) + [f"--stdout={out_f}", f"--stderr={err_f}", self.udid, self.bundle]
        # `simctl launch` prints "<bundle>: <pid>" and returns; when it does not (it can wait for the app to exit when the
        # output is redirected) it is left running after 25 s: waiting for it would block every step that follows
        proc = subprocess.Popen(["xcrun", "simctl"] + cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
        try:
            raw_out, raw_err = proc.communicate(timeout=25)
            rc = proc.returncode
        except subprocess.TimeoutExpired:
            raw_out, raw_err, rc = b"", b"", None
        out = raw_out.decode("utf-8", "replace")
        err = raw_err.decode("utf-8", "replace")
        m = re.search(r":\s*(\d+)\s*$", out.strip())
        return {"rc": rc, "pid": m.group(1) if m else self.pid(), "out": out.strip() or "(simctl launch still running after 25 s)",
                "err": err.strip(), "console": (out_f, err_f)}

    def terminate(self):
        self.simctl("terminate", self.udid, self.bundle)

    def open_other_app(self, bundle="com.apple.Preferences"):
        return self.fire("launch", self.udid, bundle)

    def wait_for_console(self, done, timeout, every=1.0):
        """Poll the running process's console until `done(text)` is true. -> the seconds it took, or None at the timeout."""
        t0 = time.time()
        while True:
            if done(self.process_console()):
                return time.time() - t0
            if time.time() - t0 >= timeout:
                return None
            time.sleep(every)

    def wait_for_front(self, timeout=45):
        """Seconds from now until the app shows a picture (alive, not flat, not the home screen); None when it dies or does not."""
        t0 = time.time()
        if self.process_backend in ("gpu", "auto"):
            # The first frame of a GL renderer on a software GL comes late (every shader is compiled at its first use: ten seconds on
            # the Simulator) and the window is black until then: the picture of a GPU run taken before it is a black window (the third
            # macOS run's was). The engine says when its first GPU frame is out, or that the GPU path ended and the CPU draws: wait for
            # that first (`wait_for_gpu_frame`: 0.0 = nothing to wait for, a fallback or a build with no GPU path; None = the time ran
            # out). Then the picture decides, as for the CPU renderer.
            if wait_for_gpu_frame(self.process_console, timeout, sleep=time.sleep, clock=time.time, silence=GPU_SILENCE_SECONDS) is None:
                return None       # the GPU path began and its first frame never came
        seen_alive = False
        started = time.time()
        rest = max(5.0, timeout - (started - t0))
        while time.time() - started < rest:
            if self.alive():
                seen_alive = True
                try:
                    sig, _w, _h, _f = self.capture("poll", keep=False)
                except RuntimeError:
                    sig = None
                if sig and not is_flat(sig) and (self.home_sig is None or sig_diff(sig, self.home_sig) > LAUNCHER_BELOW):
                    self.last_sig = sig
                    return time.time() - t0
            elif seen_alive:
                return None           # it was running and is gone: it died, waiting longer shows nothing
            elif time.time() - started > 15:
                return None           # it never started
            time.sleep(1.0)
        return None

    def settle(self, seconds=2.0):
        time.sleep(seconds)

    def crash_reports(self, since_stamp=None):
        """The .ips files the host wrote for this app since the run began (copied into logs/crash/)."""
        found = []
        d = Path.home() / "Library" / "Logs" / "DiagnosticReports"
        out = self.run.logs_dir / "crash"
        for f in sorted(d.glob(f"{self.exe}*.ips")) + sorted(d.glob(f"{self.exe}*.crash")):
            try:
                if f.stat().st_mtime >= self.run.t0:
                    out.mkdir(exist_ok=True)
                    (out / f.name).write_bytes(f.read_bytes())
                    found.append(f.name)
            except OSError:
                pass
        return found

    def landscape_copy(self):
        """A copy of the .app whose Info.plist allows only the two landscape orientations, signed ad hoc again (a
        Simulator app needs a signature, not an identity): when an app only supports landscape the Simulator starts it
        in landscape. Tests the landscape LAYOUT where the rotation itself cannot be pressed. -> the new .app path."""
        import plistlib
        import shutil
        # a folder of its own in the runner's temp area: nothing is deleted, nothing of the copy lands in the artifacts
        dst = Path(tempfile.mkdtemp(prefix="azqa-landscape-")) / Path(self.app_dir).name
        shutil.copytree(self.app_dir, dst, symlinks=True)
        info_path = dst / "Info.plist"
        info = plistlib.loads(info_path.read_bytes())
        both = ["UIInterfaceOrientationLandscapeLeft", "UIInterfaceOrientationLandscapeRight"]
        info["UISupportedInterfaceOrientations"] = both
        info["UISupportedInterfaceOrientations~ipad"] = both
        info_path.write_bytes(plistlib.dumps(info))
        rc, _o, err = self.x("codesign", "--force", "--sign", "-", "--timestamp=none", str(dst), timeout=120)
        if rc != 0:
            raise RuntimeError(f"codesign: {err.strip()[:200]}")
        return dst

    def gui_keystroke(self, char_code):
        """Cmd + arrow in the Simulator app (Device > Rotate Left = Cmd-Left, Rotate Right = Cmd-Right). Needs the
        GUI app and the runner's accessibility permission for osascript. OFF unless AZ_QA_GUI=1: it is the one part
        of the QA that touches the runner's window server. -> (ok, message)"""
        if os.environ.get("AZ_QA_GUI") != "1":
            return False, "the Simulator GUI steps are off (AZ_QA_GUI=1 turns them on)"
        if not self.gui:
            self.x("open", "-a", "Simulator", "--args", "-CurrentDeviceUDID", self.udid, timeout=60)
            time.sleep(8)
            self.gui = True
        rc, out, err = self.x("osascript", "-e", 'tell application "Simulator" to activate', "-e", "delay 1",
                              "-e", f'tell application "System Events" to keystroke (ASCII character {char_code}) using {{command down}}',
                              timeout=60)
        return rc == 0, (err or out).strip()[:200]

    def gui_keystroke_with(self, modifiers, key):
        """A keystroke with named modifiers in the Simulator app (`("command down", "shift down"), "h"` = the home shortcut). OFF unless
        AZ_QA_GUI=1. -> (ok, message)"""
        if os.environ.get("AZ_QA_GUI") != "1":
            return False, "the Simulator GUI steps are off (AZ_QA_GUI=1 turns them on)"
        if not self.gui:
            self.x("open", "-a", "Simulator", "--args", "-CurrentDeviceUDID", self.udid, timeout=60)
            time.sleep(8)
            self.gui = True
        using = ", ".join(modifiers)
        rc, out, err = self.x("osascript", "-e", 'tell application "Simulator" to activate', "-e", "delay 1",
                              "-e", f'tell application "System Events" to keystroke "{key}" using {{{using}}}', timeout=60)
        return rc == 0, (err or out).strip()[:200]

    def gui_menu(self, menu, item):
        """A Simulator menu item by name (Debug > Simulate Memory Warning ...). OFF unless AZ_QA_GUI=1. -> (ok, message)"""
        if os.environ.get("AZ_QA_GUI") != "1":
            return False, "the Simulator GUI steps are off (AZ_QA_GUI=1 turns them on)"
        if not self.gui:
            self.x("open", "-a", "Simulator", "--args", "-CurrentDeviceUDID", self.udid, timeout=60)
            time.sleep(8)
            self.gui = True
        script = (f'tell application "System Events" to tell process "Simulator" to click menu item "{item}" of menu "{menu}" of menu bar 1')
        rc, out, err = self.x("osascript", "-e", 'tell application "Simulator" to activate', "-e", "delay 1", "-e", script, timeout=60)
        return rc == 0, (err or out).strip()[:200]


def app_ids():
    """{program: id} of the apps that have an app.toml: the one place that knows both (AzShow is io.azlin.present)."""
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    import app_meta
    return {package: meta.id for package, meta in app_meta.load().items()}


def program_of(args):
    """The program inside the .app, which names its crash reports: --exe, else what the app.toml of the id says, else the last part of
    the id (the toolkit's com.azul.<name>)."""
    if args.exe:
        return args.exe
    if args.bundle.startswith("io.azlin."):
        for package, ident in app_ids().items():
            if ident == args.bundle:
                return package
        sys.exit(f"no app.toml has the id {args.bundle}: name the program with --exe")
    return args.bundle.rsplit(".", 1)[-1]


def ios_scenarios(args):
    run = Run(args.out, "ios", {"label": args.label, "bundle": args.bundle})
    run.only = set(args.only.split(",")) if args.only else None
    run.t0 = time.time()
    exe = program_of(args)
    dev = IOS(run, args.udid, args.bundle, exe, args.app)
    state = {"portrait": None}
    # --backend cpu|gpu|auto: every launch of this run (the lifecycle steps of each backend) starts the app with that renderer
    gpu_run = args.backend == "gpu"
    if args.backend:
        dev.base_env["AZ_BACKEND"] = args.backend
        run.meta["backend"] = args.backend
    if gpu_run:
        # the first frame of a GL renderer on a software GL compiles every shader (about two minutes): every start of the
        # lifecycle, the ones that bring the app back before a step included, waits as long as the render-mode step does
        args.first_frame_timeout = first_frame_timeout_for("gpu", args.first_frame_timeout)

    def s_device(s):
        rc, out, _e = dev.simctl("list", "devices", "-j")
        try:
            doc = json.loads(out)
            for runtime, devices in doc.get("devices", {}).items():
                for d in devices:
                    if d.get("udid") == args.udid:
                        run.meta.update({"device": d.get("name"), "runtime": runtime.rsplit(".", 1)[-1]})
        except ValueError:
            pass
        dev.simctl("ui", args.udid, "appearance", "light")
        dev.simctl("ui", args.udid, "content_size", "medium")
        dev.simctl("status_bar", args.udid, "override", "--time", "9:41", "--dataNetwork", "wifi", "--wifiMode", "active",
                   "--wifiBars", "3", "--cellularMode", "active", "--cellularBars", "4", "--batteryState", "charged", "--batteryLevel", "100")
        s.note(f"{run.meta.get('device')} / {run.meta.get('runtime')}")
        s.check("the simulator answers", rc == 0, run.meta.get("runtime", ""))

    def recover(s):
        """Before a step: appearance and text size back to normal, the app running (started again when an earlier
        step left it dead: that step has already said so)."""
        dev.simctl("ui", args.udid, "appearance", "light")
        dev.simctl("ui", args.udid, "content_size", "medium")
        if dev.alive():
            return
        s.note("recovered: the app was dead before this step; started it again")
        dev.launch(cold=True)
        t = dev.wait_for_front(timeout=args.first_frame_timeout)
        s.check("the app could be started again before this step", t is not None, f"first frame after {t:.1f} s" if t is not None else "no frame")
        dev.settle(2.0)
        state["portrait"] = dev.last_sig or state["portrait"]

    run.recover = recover

    def s_home(s):
        # the home screen as it is after boot and install (the app's icon on it): no launch of SpringBoard through simctl
        # (the first trial run lost 127 s to it and the install after it timed out)
        dev.settle(3.0)
        sig, w, h, fname = dev.capture("home-baseline")
        s.shots.append(fname)
        dev.home_sig = sig
        s.check("the home screen is a picture", not is_flat(sig), f"{flat_fraction(sig):.3f}")
        s.note(f"screen {w}x{h}")

    def s_install(s):
        if args.app:
            t0 = time.time()
            rc, text = dev.to_file("install.log", "xcrun", "simctl", "install", args.udid, args.app, timeout=600)
            s.check("simctl install succeeds", rc == 0, f"{text.strip()[-160:]} ({time.time() - t0:.0f} s)")
            plist = Path(args.app) / "Info.plist"
            if plist.exists():
                import plistlib
                info = plistlib.loads(plist.read_bytes())
                s.note(f"{info.get('CFBundleIdentifier')} {info.get('CFBundleShortVersionString')} min iOS {info.get('MinimumOSVersion')} orientations {info.get('UISupportedInterfaceOrientations')}")

    # the order of the demos pipeline's smoke test, which works: boot, install, then everything else
    run.step("00-install", "install the Simulator app", s_install)
    run.step("01-device", "the simulator is up; light appearance, medium text, a neutral status bar (9:41, full battery)", s_device)
    run.step("02-home-baseline", "the home screen before the app starts: the picture an app must differ from", s_home)

    def s_cold(s):
        l = dev.launch(cold=True)
        s.note(f"simctl launch: {l['out'] or l['err']}")
        s.check("simctl launch reports a process id", bool(l["pid"]), l["out"] or l["err"])
        t = dev.wait_for_front(timeout=args.first_frame_timeout)
        s.check("a first frame appears (alive, not flat, not the home screen)", t is not None,
                f"after {t:.1f} s" if t is not None else f"nothing after {args.first_frame_timeout} s")
        dev.settle(3.0)
        state["portrait"] = dev.look(s, "portrait")
        dev.alive_step(s)
        crashes = dev.crash_reports()
        s.check("the host wrote no crash report for the app", not crashes, ", ".join(crashes))
        err_txt = l["console"][1].read_text(errors="replace") if l["console"][1].exists() else ""
        out_txt = l["console"][0].read_text(errors="replace") if l["console"][0].exists() else ""
        panics = [ln for ln in (err_txt + out_txt).splitlines() if "panicked" in ln or "unexpected panic" in ln or "FATAL" in ln]
        s.check("the console shows no panic", not panics, panics[0][:200] if panics else "")
        s.note(f"console: {len(out_txt.splitlines())} stdout lines, {len(err_txt.splitlines())} stderr lines")
        # a fresh install, nothing granted: tccd must not have put up a permission prompt for the app (its log says AUTHREQ_PROMPTING)
        dev.settle(2.0)
        prompts = ios_permission_prompts_of(dev.simctl("spawn", args.udid, "log", "show", "--last", "2m", "--predicate", 'process == "tccd"', "--style", "compact", timeout=120), args.bundle)
        s.check("no permission prompt was put up for the app after a fresh install (tccd's log)", not prompts, prompts[0] if prompts else "", required=False)

    run.step("03-cold-start", "start the app from nothing: first frame, portrait picture, no panic, no crash report", s_cold)

    def s_modes(s):
        """AZ_BACKEND=cpu / gpu / auto through SIMCTL_CHILD_, one cold start each. Per mode: which renderer RAN (the
        engine's `[render] backend=` line on the console), the picture, the time to the first frame as the poll saw it;
        then the cpu and gpu pictures compared pixel by pixel. The Simulator has no frame-time source outside the app: the frame
        times are the engine's own `[render] frames` lines during a scripted swipe through its debug server (`--debug-port`: a
        `mobile-e2e` app has one; a plain app has none and says so)."""
        results = {}
        for mode in ("cpu", "gpu", "auto"):
            extra = {"AZ_BACKEND": mode}
            if args.debug_port:
                extra.update(debug_key.env(args.debug_port))
            dev.launch(extra_env=extra, cold=True)
            # (a `gpu` start is waited for until the engine says its GPU path presented a frame, or fell back: IOS.wait_for_front)
            t = dev.wait_for_front(timeout=first_frame_timeout_for(mode, args.first_frame_timeout))
            dev.settle(2.5)
            sig = dev.look(s, f"AZ_BACKEND-{mode}")
            full = dev.last_rgba_full()
            ran, requested, device = backend_ran(dev.console_text())
            s.check(f"AZ_BACKEND={mode}: the app draws", t is not None and not is_flat(sig), f"first frame after {t:.1f} s" if t is not None else "no frame")
            if t is not None:
                # Nothing has touched the app since its first frame: it must draw nothing now. The first frames of a start follow one another
                # for a moment (IDLE_SETTLE_SECONDS lets them end); the swipe comes AFTER this, so its frames cannot be taken for an idle window's.
                dev.settle(IDLE_SETTLE_SECONDS)
                idle = dev.idle_windows(IDLE_SECONDS)
                s.check(f"AZ_BACKEND={mode}: an idle window draws no frames ({IDLE_SECONDS:.0f} s with nothing touching it)", not idle,
                        (f"{len(idle)} frames line(s) while idle, the last: n={idle[-1]['n']} median {idle[-1]['median']} ms: the window draws "
                         "continuously while it shows the same picture") if idle else "no frames line",
                        required=(mode == "gpu" and args.expect_gpu))
            frames = None
            if args.debug_port and t is not None:
                state_answer = dev.server_up(args.debug_port)
                if state_answer is None:
                    s.note(f"AZ_BACKEND={mode}: no debug server answered on port {args.debug_port}: no scripted swipe, no frame times")
                else:
                    frames, made, took = dev.swipe_frame_stats(args.debug_port, state_answer, SWIPE_SECONDS)
                    s.note(f"AZ_BACKEND={mode}: scripted swipe: {made} touch moves in {took:.1f} s ({made / max(took, 0.001):.1f} a second, "
                           f"each waits for a frame)" + ("" if frames else "; no frames line of a full second (fewer than 8 frames in a second)"))
                    if frames and frames.get("draw_median") is not None:
                        s.note(f"AZ_BACKEND={mode}: the draw alone takes median {frames['draw_median']:.1f} / p95 {frames['draw_p95']:.1f} ms")
            rss = dev.rss_mb()
            if rss is not None:
                run.meta[f"rss_mb_{mode}"] = round(rss)
                s.note(f"AZ_BACKEND={mode}: resident memory {rss:.0f} MB" + (" (after the swipe)" if frames else ""))
            results[mode] = {"ran": ran, "requested": requested, "device": device, "rgba": full[0] if full else None,
                             "dims": (full[1], full[2]) if full else dev.dims, "first_frame_s": t, "displayed_ms": None, "frames": frames,
                             "rss_mb": rss}
        report_modes(run, s, results, args.expect_gpu, "ios", hardware=args.hardware)
        dev.launch(cold=True)       # the default start again: the picture the later steps compare with
        dev.wait_for_front(timeout=args.first_frame_timeout)
        dev.settle(2.0)
        state["portrait"] = dev.look(s, "default-again")

    run.step("04-render-modes", "AZ_BACKEND=cpu, gpu, auto: which renderer ran, first frame, cpu against gpu pixel by pixel", s_modes)

    # The GPU path's fallbacks, made to happen. AZ_GPU_FAIL=<stage> exists only in a libazul built with the cargo feature test-hooks
    # (the mobile-e2e variant): a shipped libazul ignores it and runs the GPU path to the end. The first stage is the probe of that:
    # a build that does not fail at it has no hooks, and the other ten would each run the whole GPU bring-up to say the same.
    GPU_FAIL_SPECS = ("library", "functions", "context", "make_current", "surface", "probe", "renderer", "document", "shaders",
                      "frame", "lost:2")

    def s_gpu_fallback(s):
        """One launch per stage of the GPU bring-up (and a frame that cannot go out, and a context lost twice): the engine says
        which stage failed, draws on the CPU, keeps the contract line, shows a picture, stays alive and crashes nowhere."""
        injected = 0
        reported_crashes = set(dev.crash_reports())
        for spec in GPU_FAIL_SPECS:
            want = gpu_fail_stage(spec)
            dev.launch(extra_env={"AZ_BACKEND": "gpu", "AZ_GPU_FAIL": spec}, cold=True)      # a new console file for every launch
            t = dev.wait_for_front(timeout=first_frame_timeout_for("gpu", args.first_frame_timeout))
            # The fallback line comes when the GPU path ends: at once for a stage that fails in the bring-up, but a context lost twice
            # (`lost:2`) is lost AFTER a first frame, and the rebuilt renderer draws its own first frame (every shader compiled again on
            # the new context: ten seconds each on a software GL) before the second loss ends it. Wait for the line, not for a time:
            # a build that is known to have the hook (an earlier stage fell back) is given the time, the first stage only a moment.
            dev.wait_for_console(lambda text: bool(gpu_fallbacks(text)), GPU_FALLBACK_SECONDS if injected else 8.0, every=2.0)
            dev.settle(2.5)
            sig = dev.look(s, f"AZ_GPU_FAIL-{spec.replace(':', '-')}")
            text = dev.console_text()
            ran, requested, device = backend_ran(text)
            stages = [stage for stage, _cause in gpu_fallbacks(text)]
            if not stages and injected == 0:
                why = ("the engine ran the GPU path to the end" if ran == "gpu" else
                       f"the engine ran the {ran} renderer without a fallback line (a build with no GPU path)")
                s.note(f"AZ_GPU_FAIL={spec}: {why}: this libazul has no failure hook (hook not built in); the other stages are skipped")
                s.check("this build has the failure hook (AZ_GPU_FAIL)", False, "hook not built in", required=args.expect_hooks)
                break
            injected += 1
            label = f"AZ_GPU_FAIL={spec}"
            s.check(f"{label}: the app draws (a fallback is never a blank window)", t is not None and not is_flat(sig),
                    f"first frame after {t:.1f} s" if t is not None else "no frame")
            s.check(f"{label}: the fallback line names the stage {want}", want in stages, f"fallback lines say {stages}")
            s.check(f"{label}: the contract line says backend=cpu requested=gpu", (ran, requested) == ("cpu", "gpu"),
                    f"the last [render] line says backend={ran} requested={requested} device={device}")
            dev.alive_step(s, f" after {label}")
            crashes = [c for c in dev.crash_reports() if c not in reported_crashes]
            reported_crashes.update(crashes)
            s.check(f"{label}: the host wrote no crash report", not crashes, ", ".join(crashes))
        s.note(f"{injected} of {len(GPU_FAIL_SPECS)} failures were injected")
        dev.launch(cold=True)       # the default start again: the picture the later steps compare with
        dev.wait_for_front(timeout=args.first_frame_timeout)
        dev.settle(2.0)
        state["portrait"] = dev.look(s, "default-after-failures")

    run.step("04b-gpu-fallback", "AZ_BACKEND=gpu with AZ_GPU_FAIL=<stage> for every stage: the engine names the stage, the CPU draws, the app lives",
             s_gpu_fallback)

    def s_appearance(s):
        base = dev.look(s, "light")
        dev.simctl("ui", args.udid, "appearance", "dark")
        dev.settle(3.0)
        dark = dev.look(s, "dark", expect_changed_from=base)
        dev.alive_step(s)
        dev.simctl("ui", args.udid, "appearance", "light")
        dev.settle(2.5)
        dev.look(s, "light-again")

    run.step("05-dark-mode", "the system appearance switches to dark and back (a trait change under the running app)", s_appearance, needs_app=True)

    def s_content_size(s):
        base = dev.look(s, "text-medium")
        dev.simctl("ui", args.udid, "content_size", "accessibility-extra-extra-extra-large")
        dev.settle(3.0)
        big = dev.look(s, "text-accessibility-xxxl")
        s.check("the page reacts to the text size", sig_diff(big, base) > SAME_BELOW, f"differs {sig_diff(big, base):.3f}", required=text_size_hard())
        if not sig_diff(big, base) > SAME_BELOW:
            s.note(TEXT_SIZE_IGNORED.format(what="the largest accessibility text size", diff=sig_diff(big, base)))
        dev.alive_step(s)
        dev.simctl("ui", args.udid, "content_size", "medium")
        dev.settle(2.5)

    run.step("06-text-size", "the system text size goes to the largest accessibility size and back", s_content_size, needs_app=True)

    def s_background(s):
        pid0 = dev.pid()
        console_before = dev.process_marker()
        before = dev.look(s, "before-background")
        dev.open_other_app()
        dev.settle(3.0)
        away, *_ = dev.capture("other-app-in-front")
        s.shots.append(f"{dev.shot_count:02d}-other-app-in-front.png")
        s.check("Settings is in front now", sig_diff(away, before) > SAME_BELOW, f"differs {sig_diff(away, before):.3f}")
        s.check("the app's process survives being backgrounded", dev.alive(), f"pid {dev.pid() or '-'}")
        dev.settle(7.0)  # in all 10 s
        s.check("the app's process survives 10 s in the background", dev.alive(), f"pid {dev.pid() or '-'}")
        dev.launch(cold=False)
        t = dev.wait_for_front(timeout=30)
        s.check("the app is back in front", t is not None, f"after {t:.1f} s" if t is not None else "not back after 30 s")
        dev.settle(2.0)
        after = dev.look(s, "after-background")
        s.check("same process as before", dev.pid() == pid0, f"{pid0} -> {dev.pid()}", required=False)
        s.check("the window shows the picture it had before (it was repainted after the return)", sig_diff(after, before) < 0.08, f"differs {sig_diff(after, before):.3f}")
        crashes = dev.crash_reports()
        s.check("the host wrote no crash report for the app", not crashes, ", ".join(crashes))
        if gpu_run:
            # Apple's rule: an app in the background issues no GL command. The Simulator does not enforce it (a phone kills the app);
            # the engine's own lines do prove it: it says when its GL commands stop and when they are allowed again
            g = gl_in_background(dev.process_since(console_before))
            s.check("GL: the engine stopped its GL commands when the app went to the background", g["stopped"] >= 1,
                    f"{g['stopped']} `GL commands stopped` line(s) on the console")
            s.check("GL: no GL command between the background and the return (no frame, no failed GL action)", not g["inside"],
                    "; ".join(g["inside"][:3]) if g["inside"] else "none of the engine's lines shows one")
            s.check("GL: the engine allowed its GL commands again on the return", g["allowed"] >= 1,
                    f"{g['allowed']} `GL commands allowed again` line(s) on the console")

    run.step("07-background-10s", "another app comes to the front for 10 s, then the app again: same process, same picture", s_background, needs_app=True)

    def s_rotate(s):
        before = dev.look(s, "before-rotate")
        ok, msg = dev.gui_keystroke(28)    # Cmd-Left: rotate left
        s.note(f"Simulator rotate left via osascript: {'sent' if ok else 'FAILED: ' + msg}")
        s.check("the runner lets osascript press Cmd-Left in the Simulator", ok, msg, required=False)
        dev.settle(3.5)
        sig = dev.look(s, "landscape")
        w, h = dev.dims
        s.note(f"screenshot {w}x{h} after the rotation")
        changed = sig_diff(sig, before) > SAME_BELOW
        s.check("the picture changed with the rotation", changed, f"differs {sig_diff(sig, before):.3f}", required=False)
        dev.alive_step(s)
        if ok:
            dev.gui_keystroke(29)          # Cmd-Right: back
            dev.settle(3.5)
            again = dev.look(s, "portrait-again")
            s.check("back in portrait the picture is the first one again", sig_diff(again, before) < 0.10, f"differs {sig_diff(again, before):.3f}", required=False)
            dev.alive_step(s, " after rotating back")
        if not (ok and changed) and args.app:
            # the rotation could not be pressed or did nothing: the landscape LAYOUT through an app that allows only landscape
            s.note("falling back to a landscape-only copy of the app (Info.plist orientations)")
            try:
                copy = dev.landscape_copy()
                rc, _o, err = dev.simctl("install", args.udid, str(copy), timeout=180)
                s.check("the landscape-only copy installs", rc == 0, err.strip()[:160], required=False)
                dev.launch(cold=True)
                t = dev.wait_for_front(timeout=args.first_frame_timeout)
                dev.settle(3.0)
                lsig = dev.look(s, "landscape-only-app")
                s.check("the landscape-only copy draws", t is not None and not is_flat(lsig), f"first frame after {t:.1f} s" if t is not None else "no frame", required=False)
                s.note(f"landscape-only app screenshot {dev.dims[0]}x{dev.dims[1]}")
            finally:
                dev.simctl("install", args.udid, args.app, timeout=180)   # the original app again
                dev.launch(cold=True)
                dev.wait_for_front(timeout=args.first_frame_timeout)
                dev.settle(2.0)

    run.step("08-rotate", "rotate the device left and back while the app runs (Simulator menu through osascript)", s_rotate, needs_app=True)

    def s_memory(s):
        console_before = dev.process_marker()
        before = dev.look(s, "before-memory-warning")
        ok, msg = dev.gui_menu("Debug", "Simulate Memory Warning")
        s.note(f"Debug > Simulate Memory Warning: {'sent' if ok else 'FAILED: ' + msg}")
        s.check("the Simulator menu item was pressed", ok, msg, required=False)
        dev.settle(3.0)
        dev.look(s, "after-memory-warning")
        dev.alive_step(s)
        if gpu_run:
            released = [l for l in dev.process_since(console_before) if MEMORY_RELEASED.search(l)]
            s.check("GL: the engine released the renderer's caches at the memory warning", bool(released), f"{len(released)} line(s) on the console",
                    required=ok)

    run.step("09-memory-warning", "Debug > Simulate Memory Warning while in the foreground", s_memory, needs_app=True)

    def s_cold2(s):
        dev.terminate()
        dev.settle(1.5)
        s.check("the process is gone after terminate", not dev.alive(), "")
        dev.launch(cold=True)
        t = dev.wait_for_front(timeout=args.first_frame_timeout)
        s.check("a second cold start shows a frame", t is not None, f"after {t:.1f} s" if t is not None else "no frame")
        dev.settle(2.0)
        dev.look(s, "cold-start-2")
        dev.alive_step(s)

    run.step("10-terminate-and-start-again", "kill the process, start again", s_cold2)

    def s_logs(s):
        # straight into a file with a bound (a pipe hung the first trial for an hour); the last 6 minutes, info level
        rc, out = dev.to_file("log-all.txt", "xcrun", "simctl", "spawn", args.udid, "log", "show", "--last", "6m", "--style", "compact", "--info", timeout=240)
        s.note(f"log show exit {rc}, {len(out.splitlines())} lines")
        mine = [l for l in out.splitlines() if exe in l or "launchd_sim" in l and dev.bundle in l]
        (run.logs_dir / "log-app.txt").write_text("\n".join(mine), encoding="utf-8")
        rep = dev.crash_reports()
        s.check("the host wrote no crash report for the app in the whole run", not rep, ", ".join(rep))
        d = Path.home() / "Library" / "Logs" / "DiagnosticReports"
        (run.logs_dir / "DiagnosticReports-ls.txt").write_text("\n".join(sorted(p.name for p in d.glob("*"))) if d.exists() else "no DiagnosticReports", encoding="utf-8")
        consoles = sorted(run.logs_dir.glob("console-*.txt"))
        text = "\n".join(c.read_text(errors="replace") for c in consoles)
        bad = [l for l in text.splitlines() if "panicked" in l or "unexpected panic" in l or "FATAL" in l]
        s.check("no panic on any console of the run", not bad, bad[0][:200] if bad else "")
        s.note(f"{len(text.splitlines())} console lines of the app; {len(mine)} unified-log lines of the app")

    run.step("11-logs", "the whole log: no crash report, no panic, what the engine said", s_logs)
    run.write()
    return run


# ---------------------------------------------------------------------------------------------
def main(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="platform", required=True)
    a = sub.add_parser("android")
    a.add_argument("--out", required=True)
    a.add_argument("--apk", default="")
    a.add_argument("--package", default="io.azlin.widgets")
    a.add_argument("--activity", default="")
    a.add_argument("--label", default="AzWidgets")
    a.add_argument("--gpu", default="swiftshader_indirect")
    a.add_argument("--serial", default="")
    a.add_argument("--points", default="", help="JSON {name: [fx, fy]} overriding the tap points (fractions of the screen)")
    a.add_argument("--first-frame-timeout", type=int, default=45)
    a.add_argument("--only", default="", help="comma list of step numbers to run besides 00-02, e.g. 03,08,09,12 (a first look at another app)")
    a.add_argument("--series", type=int, default=0, help="N cold starts to measure (0: none)")
    a.add_argument("--expect-gpu", action="store_true", help="the build has a GPU renderer: a gpu request that ran the CPU one FAILS")
    a.add_argument("--backend", default="", choices=["", "cpu", "gpu", "auto"],
                   help="AZ_BACKEND for every step of the run (the lifecycle of each renderer); with gpu every needs-app step also checks the engine still says gpu")
    a.add_argument("--expect-hooks", action="store_true",
                   help="the libazul has the failure hook (the mobile-e2e variant: cargo feature test-hooks): step 03c's AZ_GPU_FAIL runs MUST fall back")
    a.add_argument("--hardware", action="store_true", help="the device has a real GPU (a phone, not a CI emulator): `auto` must then run the GL renderer")
    a.add_argument("--floor-apk", default="", help="the floor APK (an empty Java Activity) measured the same way")
    a.add_argument("--startup", action="store_true", help="with --series: the engine's own startup timeline (debug.az.startup 1) of every start, the median start's table, one start with the layout profile")
    a.add_argument("--tap-label", default="", help="press the button the accessibility tree names this (step 03e)")
    i = sub.add_parser("ios")
    i.add_argument("--out", required=True)
    i.add_argument("--udid", required=True)
    i.add_argument("--bundle", default="io.azlin.widgets")
    i.add_argument("--exe", default="")
    i.add_argument("--app", default="", help="the .app directory to install")
    i.add_argument("--label", default="AzWidgets")
    i.add_argument("--first-frame-timeout", type=int, default=45)
    i.add_argument("--expect-gpu", action="store_true", help="the build has a GPU renderer: a gpu request that ran the CPU one FAILS")
    i.add_argument("--hardware", action="store_true", help="the device has a real GPU (a phone, not a CI Simulator): `auto` must then run the GL renderer")
    i.add_argument("--only", default="", help="comma list of step numbers to run besides 00-02")
    i.add_argument("--backend", default="", choices=["", "cpu", "gpu", "auto"],
                   help="start the app with AZ_BACKEND=<this> in every step of the lifecycle (default: the app's own choice, the CPU renderer); "
                        "gpu also makes the checks that no GL command goes out in the background REQUIRED")
    i.add_argument("--expect-hooks", action="store_true",
                   help="the build has the failure hooks (cargo feature test-hooks: a mobile-e2e app): a build that ignores AZ_GPU_FAIL FAILS step 04b")
    i.add_argument("--debug-port", type=int, default=0,
                   help="the port of the app's debug server (a mobile-e2e app starts one with AZ_DEBUG=<port>): the render-mode step swipes through it "
                        "and reads the engine's frame lines (0: no swipe, no frame times)")
    args = ap.parse_args(argv)
    run = android_scenarios(args) if args.platform == "android" else ios_scenarios(args)
    failed = [s.name for s in run.steps if not s.ok]
    print(f"\nQA {'PASS' if not failed else 'FAIL'}: {len(run.steps) - len(failed)}/{len(run.steps)} steps"
          + (f"; failed: {', '.join(failed)}" if failed else ""))
    return 0   # the verdict is in qa.json; a failing app is a result, not a broken run


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
