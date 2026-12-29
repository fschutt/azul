#!/usr/bin/env python3
"""AzMeet on a phone-size window: a call with two simulated peers, read from the apps' own reports.

The phone is the AzMeet app of a real Android emulator or iOS Simulator (the QA build with the debug
server), started the way an owner starts it: a fresh install that knows no meetings service. Two other
AzMeet processes on the runner (Ada and Ben, the desktop build, a test pattern and a pulsed tone each)
are the simulated peers. The meetings service is the stand-in of scripts/meet_standin.py, the relay is
iroh's own relay in dev mode (scripts/iroh_relay_dev.py), both on the runner's loopback; the emulator
reaches them through `adb reverse`, the Simulator shares the loopback.

    1. Ada creates a meeting and Ben joins it: the simulated peers are in a call.
    2. The phone is set up through its own pages, as a person does it: Settings > Meetings has the name,
       the address of the meetings service (it must answer) and the relay (Custom, the address of the
       local one).
    3. The phone joins with the meeting's link in the "Join with link or code" field, looks at the
       waiting room, and enters the call.
    4. Over a window of seconds the phone's own report says what it received from each peer (pictures
       a second, size, newest time, pitch of the sound, level, samples against the sample rate); Ada's
       and Ben's reports say that the phone is in the call, and what of its camera they decode.
    5. The phone mutes and unmutes, turns its camera off and on (the peers see it), a chat line goes
       from the phone to Ada and from Ada to the phone, the phone leaves (the peers see it go) and joins
       again from the room's page.

It writes `proof.json`, `proof.txt` and the pictures (the device's own and the engine's frame of each
moment, `phone-NN-*.png`) into `--out`. Exit 0 when every check passed. `--platform desktop` runs the
same steps with a headless desktop AzMeet in the phone's layout (AZMEET_FORM=phone, 412 x 915) as the
phone: for trying this script where there is no emulator, no proof of a phone.
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "ci"))
import azmeet_call_proof as proof  # noqa: E402
import azmeet_e2e as m  # noqa: E402
import debug_key  # noqa: E402
import meet_standin  # noqa: E402
from azlin_e2e import Failure  # noqa: E402

check, metric, log = proof.check, proof.metric, proof.log

PHONE = "Pia"
PHONE_PORT = 8795
# a phone's window in dp: the phone's layout is chosen below this width
PHONE_MAX_WIDTH = 520
PERMISSIONS = ("android.permission.CAMERA", "android.permission.RECORD_AUDIO")
LINK_HOST = "azlin://meet/"


# ---- reading what the processes report ----

def parse_ps_time(text):
    """`ps` cputime of Android ("0:12.34", "00:01:23", "1-02:03:04") or macOS ("0:12.34") in seconds, None when it is not one."""
    try:
        return proof.parse_cputime(text)
    except ValueError:
        return None


def link_stats(a, b, seconds):
    """What one connection of a report did between two reports `a` and `b` of the same observer (`seconds` apart): the numbers the proof
    prints for every peer of every observer."""
    stats = {}
    for p in b.get("peers", []):
        q = next((x for x in a.get("peers", []) if x["name"] == p["name"]), None)
        vb, va = proof.video_of(p), (proof.video_of(q) if q else None)
        entry = {
            "direct": p.get("direct"),
            "rtt_ms": p.get("rtt_ms"),
            "connected_ms": p.get("connected_ms"),
            "first_picture_ms": vb.get("first_picture_ms") if vb else None,
            "first_audio_ms": p.get("first_audio_ms"),
            "codec": vb.get("codec") if vb else None,
            "size": "%sx%s" % (vb.get("width"), vb.get("rows")) if vb else None,
            "lost_packets": p.get("lost_packets"),
        }
        if q and seconds > 0:
            entry["pictures_per_s"] = round(((vb.get("pictures") or 0) - ((va or {}).get("pictures") or 0)) / seconds, 1) if vb else None
            entry["video_kbit_per_s"] = round(8 * ((vb.get("bytes") or 0) - ((va or {}).get("bytes") or 0)) / seconds / 1000.0, 1) if vb else None
            entry["link_kbit_per_s_in"] = round(8 * (p["bytes_received"] - q["bytes_received"]) / seconds / 1000.0, 1)
            entry["link_kbit_per_s_out"] = round(8 * (p["bytes_sent"] - q["bytes_sent"]) / seconds / 1000.0, 1)
        entry["audio_delay"] = proof.delay_ms(p)
        stats[p["name"]] = entry
    return stats


def state_of(observer, source, key):
    """One field of `source`'s entry in `observer`'s report (None while it is not listed)."""
    return next((p.get(key) for p in observer.report().get("peers", []) if p["name"] == source), None)


def pictures_of(observer, source):
    entry = next((p for p in observer.report().get("peers", []) if p["name"] == source), None)
    v = proof.video_of(entry) if entry else None
    return (v or {}).get("pictures") or 0


def packets_of(observer, source):
    entry = next((p for p in observer.report().get("peers", []) if p["name"] == source), None)
    return ((entry or {}).get("audio") or {}).get("active_packets") or 0


def ime_shown(text):
    """Is the keyboard up, from the text of `dumpsys input_method`: None when the dump says nothing.
    `mInputShown` is the state the system keeps for the window. `mIsInputViewShown` is the keyboard app's own flag:
    it stays true after the keyboard went down (the hide request, the insets with ime=0 and the picture of run 8 all show it down),
    so it only counts when `mInputShown` is missing."""
    shown = re.findall(r"\bmInputShown=(true|false)", text)
    if shown:
        return shown[-1] == "true"
    view = re.findall(r"\bmIsInputViewShown=(true|false)", text)
    if view:
        return view[-1] == "true"
    return None


# ---- the devices ----

class DeviceWatch:
    """What `m.until` asks of a process: is it alive, and what to call it."""

    def __init__(self, device):
        self.device = device
        self.tag = "the phone"
        self.process = type("Process", (), {"returncode": None, "pid": 0})()

    def alive(self):
        return self.device.alive()

    def stop(self):
        pass


class Device:
    """A phone (or what stands in for one): where its debug server is, how it starts, how its screen and log are read."""
    kind = "desktop"
    shares_clock = True

    def __init__(self, args, logs, out):
        self.args, self.logs, self.out = args, logs, out
        self.shots = 0

    def prepare(self, ports):
        """Install and set up (permissions, the tunnels to the runner's ports)."""

    def launch(self):
        """Start the app cold with its debug server on `PHONE_PORT`."""
        raise NotImplementedError

    def alive(self):
        return True

    def device_picture(self, path):
        """The device's own picture of its screen into `path`; False when this device has none."""
        return False

    def log_text(self):
        return ""

    def use(self):
        """(cpu seconds so far, rss in KiB) of the app's process, or None."""
        return None

    def background_and_back(self):
        """What a person does with the phone mid-call: another app for a few seconds, then back. False when this device cannot."""
        return False

    def keyboard_shown(self):
        """Whether the on-screen keyboard is up (True / False), None when this device cannot say."""
        return None

    def stop(self):
        pass


class DesktopPhone(Device):
    """A headless desktop AzMeet in the phone's layout: this script's own test, not a phone."""
    kind = "desktop"

    def __init__(self, args, logs, out, worker):
        super().__init__(args, logs, out)
        self.worker = worker
        self.app = None

    def launch(self):
        data = os.path.join(self.logs, "data-phone")
        flags = ["--name", "Guest", "--language", "en", "--identity-file", m.identity_file(self.logs, "phone"), "--data-dir", data,
                 "--size", "412x915", "--test-tone", "--test-pattern"]
        env = m.app_env(PHONE_PORT)
        env.update({"AZMEET_FORM": "phone", "AZLIN_CONFIG": "off"})
        self.app = m.App("phone-%d" % int(time.time()), self.args.bin, flags, PHONE_PORT, self.logs, self.args.timeout, extra_env=env,
                         capped=None, cap_mb=self.args.cap_mb, cap_seconds=self.args.app_seconds)

    def alive(self):
        return self.app is not None and self.app.alive()

    def log_text(self):
        return self.app.tail(400) if self.app else ""

    def use(self):
        return proof.process_use(self.app.process.pid) if self.app else None

    def stop(self):
        if self.app:
            self.app.stop()


class AndroidPhone(Device):
    kind = "android"
    shares_clock = False

    def __init__(self, args, logs, out):
        super().__init__(args, logs, out)
        self.package = args.package
        self.serial = args.serial or ""
        self.activity = None

    def adb_command(self):
        return ["adb"] + (["-s", self.serial] if self.serial else [])

    def adb(self, *a, timeout=90, binary=False):
        cmd = self.adb_command() + list(a)
        try:
            p = subprocess.run(cmd, capture_output=True, timeout=timeout)
        except subprocess.TimeoutExpired:
            return b"" if binary else ""
        return p.stdout if binary else p.stdout.decode("utf-8", "replace").replace("\r", "")

    def sh(self, command, timeout=90):
        return self.adb("shell", command, timeout=timeout)

    def prepare(self, ports):
        if self.args.apk:
            answer = self.adb("install", "-r", "-t", self.args.apk, timeout=300)
            check("the QA app installs on the emulator", "Success" in answer, answer.strip()[-120:])
        for perm in PERMISSIONS:
            self.sh("pm grant %s %s" % (self.package, perm))
        self.adb("forward", "tcp:%d" % PHONE_PORT, "tcp:%d" % PHONE_PORT)
        for port in ports:
            # the emulator's 127.0.0.1:<port> is the runner's: the service and the relay answer there
            self.adb("reverse", "tcp:%d" % port, "tcp:%d" % port)
        self.adb("logcat", "-G", "16M")
        self.adb("logcat", "-c")
        self.sh("settings put system accelerometer_rotation 0")
        self.sh("settings put secure show_ime_with_hard_keyboard 1")

    def resolve_activity(self):
        if self.activity:
            return self.activity
        out = self.sh("cmd package resolve-activity --brief -c android.intent.category.LAUNCHER %s" % self.package)
        last = [l for l in out.splitlines() if "/" in l]
        if last:
            self.activity = last[-1].strip().split("/", 1)[1]
            if self.activity.startswith("."):
                self.activity = self.package + self.activity
        return self.activity

    def launch(self):
        debug_key.give_to_phone(self.adb_command())
        self.sh("setprop debug.az.env 'AZ_DEBUG=%d;AZ_LOG=info'" % PHONE_PORT)
        return self.sh("am start -W -S -n %s/%s" % (self.package, self.resolve_activity()), timeout=120)

    def pid(self):
        return self.sh("pidof %s" % self.package).strip().split(" ")[0]

    def alive(self):
        return bool(self.pid())

    def device_picture(self, path):
        raw = self.adb("exec-out", "screencap", "-p", binary=True, timeout=60)
        if not raw.startswith(b"\x89PNG"):
            return False
        with open(path, "wb") as f:
            f.write(raw)
        return True

    def log_text(self):
        return self.adb("logcat", "-d", "-v", "threadtime", timeout=120)

    def use(self):
        pid = self.pid()
        if not pid:
            return None
        out = self.sh("ps -o RSS,TIME -p %s" % pid).split()
        try:
            return parse_ps_time(out[-1]), int(out[-2])
        except (IndexError, ValueError, TypeError):
            return None

    def keyboard_shown(self):
        """`dumpsys input_method`: `mInputShown` (or `mIsInputViewShown`); the dump goes to `phone-ime.txt` for the run that cannot read it."""
        text = self.sh("dumpsys input_method", timeout=60)
        with open(os.path.join(self.out, "phone-ime.txt"), "a", encoding="utf-8") as f:
            f.write("---- %s ----\n%s\n" % (time.strftime("%H:%M:%S"), "\n".join(l for l in text.splitlines() if re.search(r"Shown|Visible|ShowRequested|ImeWindowVis|mCurFocusedWindow|mFocusedWindow", l))[:6000]))
        return ime_shown(text)

    def background_and_back(self):
        self.sh("input keyevent KEYCODE_HOME")
        time.sleep(6)
        self.sh("am start -n %s/%s" % (self.package, self.resolve_activity()), timeout=60)
        return True

    def stop(self):
        self.sh("am force-stop %s" % self.package)


class IosPhone(Device):
    kind = "ios"
    shares_clock = True

    def __init__(self, args, logs, out):
        super().__init__(args, logs, out)
        self.udid = args.udid
        self.bundle = args.bundle
        self.launched = 0
        self.process_id = ""

    def simctl(self, *a, timeout=120, env=None):
        try:
            p = subprocess.run(["xcrun", "simctl"] + list(a), capture_output=True, timeout=timeout, env=env)
        except subprocess.TimeoutExpired:
            return 124, "", "timeout"
        return p.returncode, p.stdout.decode("utf-8", "replace"), p.stderr.decode("utf-8", "replace")

    def prepare(self, ports):
        if self.args.app:
            rc, _o, err = self.simctl("install", self.udid, self.args.app, timeout=240)
            check("the QA app installs in the Simulator", rc == 0, err.strip()[:120])
        # simctl can grant the microphone; the Simulator has no camera, and `simctl privacy` has no service for one
        rc, _o, err = self.simctl("privacy", self.udid, "grant", "microphone", self.bundle)
        log("simctl privacy grant microphone: exit %s %s" % (rc, err.strip()[:100]))

    def launch(self):
        self.launched += 1
        env = dict(os.environ)
        env.update({**debug_key.simulator_env(PHONE_PORT), "SIMCTL_CHILD_AZ_LOG": "info", "SIMCTL_CHILD_RUST_BACKTRACE": "1"})
        self.out_file = os.path.join(self.logs, "phone-console-%d.out" % self.launched)
        self.err_file = os.path.join(self.logs, "phone-console-%d.err" % self.launched)
        proc = subprocess.Popen(["xcrun", "simctl", "launch", "--terminate-running-process", "--stdout=%s" % self.out_file,
                                 "--stderr=%s" % self.err_file, self.udid, self.bundle], stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
        try:
            out, _err = proc.communicate(timeout=30)
            found = re.search(r":\s*(\d+)\s*$", out.decode("utf-8", "replace").strip())
            self.process_id = found.group(1) if found else ""
        except subprocess.TimeoutExpired:
            pass

    def pid(self):
        rc, out, _err = self.simctl("spawn", self.udid, "launchctl", "list")
        for line in out.splitlines():
            if "UIKitApplication:%s" % self.bundle in line:
                first = line.split()[0] if line.split() else "-"
                return "" if first in ("-", "0") else first
        return ""

    def alive(self):
        return bool(self.pid())

    def device_picture(self, path):
        rc, _o, _e = self.simctl("io", self.udid, "screenshot", "--type=png", path, timeout=90)
        return rc == 0 and os.path.exists(path)

    def log_text(self):
        text = ""
        for path in (getattr(self, "out_file", None), getattr(self, "err_file", None)):
            if path and os.path.exists(path):
                with open(path, "r", encoding="utf-8", errors="replace") as f:
                    text += f.read() + "\n"
        return text

    def use(self):
        pid = self.pid()
        return proof.process_use(int(pid)) if pid else None

    def background_and_back(self):
        self.simctl("launch", self.udid, "com.apple.Preferences", timeout=40)
        time.sleep(6)
        self.simctl("launch", self.udid, self.bundle, timeout=40)
        return True

    def stop(self):
        self.simctl("terminate", self.udid, self.bundle)


# ---- the phone as a participant ----

class PhoneApp(m.App):
    """AzMeet's debug server on the phone, reached on 127.0.0.1 (`adb forward`, or the Simulator's own loopback). No process of ours."""

    def __init__(self, tag, device, logs):
        self.tag = tag
        self.port = PHONE_PORT
        self.deadline = time.time() + 6 * 3600
        self.out_path = os.path.join(logs, "%s.stdout" % tag)
        self.err_path = self.out_path
        self.capped = False
        self.device = device
        self.process = type("Process", (), {"returncode": None, "pid": 0, "poll": lambda s: None})()

    def alive(self):
        return self.device.alive()

    def stop(self):
        pass

    def tail(self, lines=40):
        return "\n".join(self.device.log_text().splitlines()[-lines:])

    def printed(self, key, pattern=r".*"):
        text = self.device.log_text()
        return re.findall(r"(?:^|\s)%s (%s)$" % (re.escape(key), pattern), text, re.M)


class Phone(proof.Peer):
    """The phone as one of the call's participants: the reports, the call buttons, the pictures of its screen."""

    def __init__(self, device, logs, out):
        self.name = PHONE
        self.pitch = None
        self.logs = logs
        self.out = out
        self.device = device
        self.started = time.time()
        self.cpu0 = None
        self.app = PhoneApp("phone", device, logs)
        self.numbered = 0

    def use(self):
        return self.device.use()

    def picture(self, what):
        """The device's own picture and the engine's frame of this moment, numbered: `phone-NN-<what>.png` and `phone-NN-<what>-engine.png`."""
        self.numbered += 1
        stem = os.path.join(self.out, "phone-%02d-%s" % (self.numbered, what))
        try:
            if not self.device.device_picture(stem + ".png"):
                log("no device picture of %s (%s)" % (what, self.device.kind))
        except (OSError, subprocess.SubprocessError) as e:
            log("device picture of %s failed: %s" % (what, e))
        try:
            self.app.screenshot(stem + "-engine.png")
        except (Failure, OSError, ValueError) as e:
            log("engine frame of %s failed: %s" % (what, e))

    def keyboard_at(self, step):
        """The keyboard (as the device says) and the node the engine holds the focus on at `step`, as the metric `phone.keyboard_at.<step>`:
        which step of the run leaves the keyboard up shows in one line."""
        try:
            focused = (self.app.op("get_state").get("window_state") or {}).get("focused_node")
        except (Failure, OSError, ValueError, AttributeError):
            focused = "unknown"
        shown = None
        try:
            shown = self.device.keyboard_shown()
        except (OSError, subprocess.SubprocessError):
            pass
        metric("phone.keyboard_at.%s" % step, "keyboard %s, focus %s" % (shown, json.dumps(focused)[:160]))
        return shown

    def present(self, short):
        return self.app.node_rect(self.app.id(short))[0] is not None

    def field_text(self, short):
        return "".join(self.app.texts_within("#" + self.app.id(short)))

    def set_field(self, short, text, enter=True):
        """Click into the field, empty it (End, then Backspace for every character it holds), type `text`, and press Enter when asked."""
        app = self.app
        app.click(selector="#" + app.id(short))
        app.key("End")
        held = len(self.field_text(short))
        for _ in range(held + 2):
            app.must("key_down", key="Backspace")
            app.must("key_up", key="Backspace")
        app.frame()
        app.must("text_input", text=text)
        app.frame()
        if enter:
            app.must("key_down", key="Return")
            app.must("key_up", key="Return")
            app.frame()

    def shows(self, needle):
        return any(needle in t for t in self.app.texts())

    def settings_page(self, deadline, procs):
        """Settings > Meetings, from the start screen's Connection settings button (a fresh install knows no service)."""
        m.until("the start screen", lambda: self.present("new") or self.present("connection-settings") or self.present("server"), deadline, procs)
        if not self.present("server"):
            m.until("the Connection settings button", lambda: self.present("connection-settings"), deadline, procs)
            self.app.click(selector="#" + self.app.id("connection-settings"))
        m.until("the meetings service field", lambda: self.present("server"), deadline, procs)

    def choose_custom_relay(self, deadline, procs):
        """The relay's drop-down: Custom. A desktop opens the menu as a window of its own (`#menu-item-2`);
        a phone has one surface and shows it as a box over the page, its rows `.__azul-menu-item`
        (`list_popups`), in the window's own document or in a DOM of its own."""
        self.app.click(selector=".__azul-native-dropdown")
        self.app.frame(3)
        self.note_menu("relay-menu")
        found = {}

        def clicked(**params):
            answer = self.app.op("click", **params)
            return isinstance(answer, dict) and answer.get("status") != "error"

        def item():
            for dom in self.app.dom_ids():
                if clicked(selector=".__azul-menu-item:nth-child(3)", **({"dom_id": dom} if dom else {})):
                    found["dom"] = dom
                    return True
            for window in [None] + self.app.window_ids()[1:]:
                if clicked(selector="#menu-item-2", **({"window_id": window} if window else {})):
                    found["window"] = window
                    return True
            return False

        try:
            m.until("the relay menu's Custom", item, deadline, procs, interval=1.0)
        except Failure:
            self.note_menu("relay-menu-missing")
            raise
        log("the relay menu's Custom was %s" % found)
        self.app.frame(3)

    def note_menu(self, what):
        """What the page holds after the drop-down was pressed - the popups, the DOMs, the rows' texts - in `phone-<what>.json`, for a run that cannot find the menu."""
        report = {}
        for op in ("list_popups", "list_doms", "list_windows"):
            try:
                report[op] = self.app.op(op)
            except (OSError, ValueError, TimeoutError) as e:
                report[op] = "failed: %s" % e
        try:
            report["texts"] = self.app.texts(every_dom=True)
        except (Failure, OSError, ValueError, TimeoutError) as e:
            report["texts"] = "failed: %s" % e
        with open(os.path.join(self.out, "phone-%s.json" % what), "w") as f:
            json.dump(report, f, indent=1, default=str)

    def join_with_link(self, link, deadline, procs):
        """The start screen's field and Join button, as a person pastes a link."""
        m.until("the Join field", lambda: self.present("join-field"), deadline, procs)
        self.set_field("join-field", link, enter=False)
        self.app.click(selector="#" + self.app.id("join"))


# ---- the run ----

def make_device(args, logs, out, worker):
    if args.platform == "android":
        return AndroidPhone(args, logs, out)
    if args.platform == "ios":
        return IosPhone(args, logs, out)
    return DesktopPhone(args, logs, out, worker)


SOFT_TIMING_BELOW_CORES = 4


def soft_timing_runner(platform):
    """Whether the run is the iOS Simulator on a runner with fewer than 4 cores: the Simulator and both peers share them (macos-15 has 3)."""
    return platform == "ios" and (os.cpu_count() or 0) < SOFT_TIMING_BELOW_CORES


def busiest(count=6):
    """The processes that take most of this computer's processor right now ("%CPU command"): what starves the peers when their rates fall."""
    flags = ["-Ao", "pcpu,comm", "-r"] if sys.platform == "darwin" else ["-eo", "pcpu,comm", "--sort=-pcpu"]
    try:
        out = subprocess.run(["ps"] + flags, capture_output=True, text=True, timeout=20).stdout.splitlines()
    except (OSError, subprocess.SubprocessError):
        return None
    return ["%s %s" % (line.split()[0], os.path.basename(line.split(None, 1)[1])) for line in out[1:1 + count] if len(line.split(None, 1)) == 2]


def observe(observers, window, deadline, procs, label, phone_name=PHONE, phone_min_fps=None):
    """Every observer hears and sees the peers (Ada, Ben) it is not, over `window` seconds; every peer sees the phone in the call.
    Returns {observer: (first report, second report)}."""
    sources = [p for p in observers if p.name != PHONE]
    for o in observers:
        want = [s.name for s in sources if s is not o]
        m.until("%s's first picture and sound from %s" % (o.name, ", ".join(want)), lambda o=o, want=want: all(
            any(p["name"] == w and proof.video_of(p) and (proof.video_of(p).get("pictures") or 0) > 3 and (p.get("audio") or {}).get("tone_hz") is not None
                for p in o.report().get("peers", [])) for w in want), deadline, procs, interval=1.0)
    first = {o.name: o.report() for o in observers}
    use_a = {o.name: o.use() for o in observers}
    time.sleep(window / 2.0)
    metric("machine.busiest_%s" % label, busiest())
    time.sleep(window / 2.0)
    second = {o.name: o.report() for o in observers}
    use_b = {o.name: o.use() for o in observers}
    detail = {}
    for o in observers:
        a, b = first[o.name], second[o.name]
        seconds = (b["now_ms"] - a["now_ms"]) / 1000.0
        entry = {"seconds": round(seconds, 1), "peers": link_stats(a, b, seconds)}
        if a.get("pumps") is not None and b.get("pumps") is not None and seconds > 0:
            entry["pump_hz"] = round((b["pumps"] - a["pumps"]) / seconds, 1)
        if use_a[o.name] and use_b[o.name] and None not in (use_a[o.name][0], use_b[o.name][0]) and seconds > 0:
            entry["cpu_percent_of_one_core"] = round(100 * (use_b[o.name][0] - use_a[o.name][0]) / seconds, 1)
            entry["rss_mib"] = round(use_b[o.name][1] / 1024.0, 1)
        detail[o.name] = entry
        for s in sources:
            if s is o:
                continue
            fps = phone_min_fps if (o.name == PHONE and phone_min_fps is not None) else None
            proof.check_hears(o.name, s.name, a, b, label)
            proof.check_sees(o.name, s.name, a, b, label, min_fps=fps)
    RESULTS_DETAIL[label] = detail
    proof.RESULTS["reports"][label] = {name: {"first": first[name], "second": second[name]} for name in first}
    return first, second


RESULTS_DETAIL = {}


def present(peer, short):
    """Whether the node with AzMeet's id `short` is on `peer`'s page."""
    return peer.app.node_rect(peer.app.id(short))[0] is not None


def chat_line(sender, receiver, text, deadline, procs):
    """`sender` types `text` in its chat panel and sends it; `receiver` shows it in its chat panel."""
    sender.app.op("azmeet_panel", panel="chat")
    sender.app.frame()
    m.until("%s's chat field" % sender.name, lambda: present(sender, "chat-field"), deadline, procs)
    sender.app.click(selector="#" + sender.app.id("chat-field"))
    sender.app.must("text_input", text=text)
    sender.app.frame()
    sender.app.must("key_down", key="Return")
    sender.app.must("key_up", key="Return")
    sender.app.frame()
    receiver.app.op("azmeet_panel", panel="chat")
    receiver.app.frame()
    m.until("the line in %s's chat panel" % receiver.name, lambda: any(t == text for t in receiver.app.texts()), deadline, procs)


def run(args, logs, out, worker, service, relay, procs):
    device = make_device(args, logs, out, worker)
    try:
        steps(args, logs, out, worker, service, relay, procs, device)
    finally:
        text = device.log_text()
        with open(os.path.join(out, "phone-log.txt"), "w", encoding="utf-8") as f:
            f.write("\n".join(text.splitlines()[-30000:]) + "\n")
        device.stop()


def steps(args, logs, out, worker, service, relay, procs, device):
    deadline = proof.deadline_in(args.timeout * 2)
    watch = DeviceWatch(device)
    ports = [int(worker.rsplit(":", 1)[1])] + ([relay.port] if relay else [])
    relay_flags = ((relay.url, "--relay-only") if args.peers_relay_only else (relay.url,)) if relay else ("off",)
    device.prepare(ports)
    before_relay = relay.metrics() if relay else None

    # 1. the phone starts: a fresh install, no meetings service set
    device.launch()
    phone = Phone(device, logs, out)
    procs.append(watch)
    m.until("the phone's debug server", lambda: phone.app.op("get_state").get("status") != "error", proof.deadline_in(args.boot_timeout), procs, interval=2.0)
    log("the phone's debug server answers after %.0f s" % (time.time() - phone.started))
    metric("phone.get_state", json.dumps(phone.app.op("get_state"))[:600])
    m.until("the phone's first frame", lambda: phone.app.op("wait_frame").get("status") != "error", proof.deadline_in(60), procs)
    nodes = phone.app.hierarchy()
    frame = next((n for n in nodes if n.get("id") == phone.app.id("frame")), None) if nodes else None
    width = float(((frame or {}).get("rect") or {}).get("width", 0))
    height = float(((frame or {}).get("rect") or {}).get("height", 0))
    classes = (frame or {}).get("classes") or []
    check("phone: the window is a phone's (%.0f x %.0f dp, the phone layout)" % (width, height),
          0 < width <= PHONE_MAX_WIDTH and "__azul-native-app-frame-phone" in classes, "classes %s" % classes)
    phone.picture("start")

    # 2. the simulated peers: Ada creates the meeting, Ben joins it
    peers, link = proof.start_peers(args, logs, worker, relay_flags, procs, ["Ada"], None, deadline)
    ada = peers["Ada"]
    ben_peers, _ = proof.start_peers(args, logs, worker, relay_flags, procs, ["Ben"], link, deadline)
    ben = ben_peers["Ben"]
    times = proof.join_time([ada, ben], ["Ada", "Ben"], deadline, procs)
    metric("peers.connect_seconds_after_process_start", times)
    check("peers: Ada and Ben are in the call", bool(ada.report().get("in_call")) and bool(ben.report().get("in_call")), "")
    room_id = link.split(LINK_HOST, 1)[-1].split("#")[0]

    # 3. the phone is set up through its own pages
    phone.settings_page(deadline, procs)
    phone.picture("settings")
    phone.set_field("name", PHONE, enter=True)
    check("phone: the name field holds the name", phone.field_text("name") == PHONE, repr(phone.field_text("name")))
    phone.set_field("server", worker, enter=True)
    ok = True
    try:
        m.until("the service's answer in the settings", lambda: phone.shows("answers"), proof.deadline_in(60), procs, interval=1.0)
    except Failure:
        ok = False
    check("phone: the meetings service at %s answers (Settings > Meetings)" % worker, ok, [t for t in phone.app.texts() if "server" in t.lower()][:3])
    relay_url = relay.url if relay else args.phone_relay_url
    if relay_url:
        phone.choose_custom_relay(deadline, procs)
        m.until("the custom relay field", lambda: phone.present("relay-field"), deadline, procs)
        phone.set_field("relay-field", relay_url, enter=True)
        time.sleep(2)
        check("phone: the relay field holds the relay's address", relay_url in phone.field_text("relay-field"), repr(phone.field_text("relay-field")))
    phone.picture("settings-set")
    phone.keyboard_at("relay-field-typed")
    phone.app.click(selector="#appkit-settings-ok")
    phone.app.frame(3)
    time.sleep(1)
    phone.keyboard_at("settings-closed")

    # 4. the phone joins with the link
    phone.picture("start-screen")
    phone.join_with_link(link, deadline, procs)
    ok = True
    try:
        m.until("the phone's waiting room", lambda: phone.present("join-now"), proof.deadline_in(args.timeout), procs, interval=1.0)
    except Failure:
        ok = False
    check("phone: the link opens the meeting's waiting room (Join now)", ok, "")
    if not ok:
        phone.picture("no-waiting-room")
        raise Failure("the phone's waiting room did not open: %s" % [t for t in phone.app.texts()][:12])
    check("phone: the waiting room shows the meeting's code", phone.present("meeting-code"), "")
    phone.picture("waiting-room")
    phone.keyboard_at("waiting-room")
    phone.app.click(selector="#" + phone.app.id("join-now"))
    joined_at = time.time()
    m.until("the phone in the call", lambda: phone.report().get("in_call"), proof.deadline_in(args.timeout), procs, interval=1.0)
    group = [ada, ben, phone]
    seen = m.until("the phone connected to Ada and Ben", lambda: proof.seen_all(phone, ["Ada", "Ben"]), deadline, procs, interval=0.5)
    connect_seconds = round(time.time() - joined_at, 2)
    metric("phone.connected_seconds_after_join_now", connect_seconds)
    check("phone: it connects to Ada and Ben within %d s of Join now" % args.connect_limit, connect_seconds <= args.connect_limit, "%.1f s" % connect_seconds)
    ra, rb = ada.report(), ben.report()
    m.until("Ada and Ben seeing the phone", lambda: proof.seen_all(ada, ["Ben", PHONE]) and proof.seen_all(ben, ["Ada", PHONE]), deadline, procs, interval=0.5)
    check("phone: the three are in one room", ra.get("room") == seen.get("room") == rb.get("room") and bool(seen.get("room")), seen.get("room"))
    # a connection that both sides dialled is two entries for a moment (the log says "Ada . connected" twice) and settles to one
    listed = {"names": []}

    def exactly_two():
        listed["names"] = sorted(p["name"] for p in phone.report().get("peers", []))
        return listed["names"] == ["Ada", "Ben"]

    settled_at = time.time()
    try:
        m.until("exactly Ada and Ben in the phone's peer list", exactly_two, proof.deadline_in(15), procs, interval=0.5)
    except Failure:
        pass
    metric("phone.peer_list_settled_seconds", round(time.time() - settled_at, 2))
    check("phone: it sees exactly the two peers (a connection both sides dialled settles to one entry within 15 s)", listed["names"] == ["Ada", "Ben"], listed["names"])
    first_pictures = None
    try:
        m.until("the phone's first pictures of Ada and Ben", lambda: pictures_of(phone, "Ada") > 3 and pictures_of(phone, "Ben") > 3,
                proof.deadline_in(args.first_pictures_limit * 3), procs, interval=0.5)
        first_pictures = round(time.time() - joined_at, 2)
    except Failure:
        pass
    metric("phone.first_pictures_seconds_after_join_now", first_pictures)
    proof.timing_check("phone: the first pictures of Ada and Ben arrive within %d s of Join now" % args.first_pictures_limit,
                       first_pictures is not None and first_pictures <= args.first_pictures_limit, "%s s" % first_pictures)
    phone.picture("call")
    shown = phone.keyboard_at("call")
    metric("phone.keyboard_shown_in_the_call", shown)
    if shown is not None:
        check("phone: the keyboard is down in the call (the Join field it was up for is gone)", shown is False, "keyboard shown: %s" % shown)
    for peer in (ada, ben):
        peer.app.screenshot(os.path.join(out, "peer-%s-call.png" % peer.name.lower()))

    # 5. the window: what each one receives
    first, second = observe(group, args.window, proof.deadline_in(args.timeout), procs, "call", phone_min_fps=args.phone_min_fps)
    if relay:
        check("phone: the call goes through the local relay (the relay accepted the three endpoints)",
              relay.relayed(before_relay)[2] >= 3, "%d client connections" % relay.relayed(before_relay)[2])
    if relay and args.peers_relay_only:
        paths = re.findall(r"AZMEET_PATH (\S+) (\S+)", device.log_text())
        metric("phone.paths", paths)
        check("phone: no path of the phone is a direct one (the peers bind no UDP socket)", not any(kind == "direct" for _who, kind in paths), paths[-6:])
    metric("call.rates", RESULTS_DETAIL.get("call"))
    delays = {}
    for source in ("Ada", "Ben"):
        entry = next((p for p in second[PHONE]["peers"] if p["name"] == source), None)
        delays[source] = proof.delay_ms(entry) if entry else None
    metric("phone.audio_delay", {"delays": delays, "clock_shared_with_the_runner": device.shares_clock})
    if device.shares_clock:
        for source, d in delays.items():
            check("phone: the pulse of %s reaches the phone within %d ms" % (source, args.max_delay_ms), d is not None and d["median_ms"] <= args.max_delay_ms, d)
    # the phone's own pictures and sound reach the peers
    for observer in (ada, ben):
        entry = next((p for p in second[observer.name]["peers"] if p["name"] == PHONE), None)
        sends = state_of(observer, PHONE, "sends_camera")
        pictures = pictures_of(observer, PHONE)
        metric("phone.camera_at_%s" % observer.name.lower(), {"sends_camera": sends, "pictures": pictures})
        if args.phone_sends_video:
            check("phone: %s decodes the phone's camera" % observer.name, pictures > 8, "%d pictures" % pictures)
    ph_use = RESULTS_DETAIL["call"].get(PHONE, {})
    metric("phone.process", {k: ph_use.get(k) for k in ("cpu_percent_of_one_core", "rss_mib", "pump_hz")})

    # 6. the phone's controls: mute, camera
    phone.button("mic")
    ok = True
    try:
        m.until("Ada seeing the phone muted", lambda: state_of(ada, PHONE, "muted") is True, proof.deadline_in(20), procs, interval=0.5)
    except Failure:
        ok = False
    check("phone: Ada sees that the phone muted itself", ok, "muted=%s" % state_of(ada, PHONE, "muted"))
    phone.button("mic")
    ok = True
    try:
        m.until("Ada seeing the phone unmuted", lambda: state_of(ada, PHONE, "muted") is False, proof.deadline_in(20), procs, interval=0.5)
    except Failure:
        ok = False
    check("phone: Ada sees that the phone unmuted", ok, "muted=%s" % state_of(ada, PHONE, "muted"))
    was = state_of(ada, PHONE, "sends_camera")
    phone.button("cam")
    ok = True
    try:
        m.until("Ben seeing the phone's camera change", lambda: state_of(ben, PHONE, "sends_camera") is not was, proof.deadline_in(20), procs, interval=0.5)
    except Failure:
        ok = False
    check("phone: Ben sees the phone's camera switch change (was %s)" % was, ok, "sends_camera=%s" % state_of(ben, PHONE, "sends_camera"))
    phone.button("cam")
    time.sleep(2)

    # 7. chat both ways
    chat_ok = True
    try:
        chat_line(phone, ada, proof.MESSAGES[0], proof.deadline_in(args.timeout), procs)
        chat_line(ada, phone, proof.MESSAGES[1], proof.deadline_in(args.timeout), procs)
    except Failure as e:
        chat_ok = False
        log("chat: %s" % e)
    check("phone: a chat line goes from the phone to Ada and one from Ada to the phone", chat_ok, "")
    phone.picture("chat")

    # 8. the phone goes to another app for a few seconds and comes back
    if device.background_and_back():
        returned = time.time()
        before = {who: pictures_of(phone, who) for who in ("Ada", "Ben")}
        ok = True
        try:
            m.until("the phone in the call after its app came back", lambda: phone.report().get("in_call") and proof.seen_all(phone, ["Ada", "Ben"]), proof.deadline_in(60), procs, interval=1.0)
        except Failure:
            ok = False
        check("phone: after another app and back it is still in the call with both peers", ok, "")
        resumed = None
        try:
            m.until("pictures of Ada and Ben after the app came back", lambda: all(pictures_of(phone, who) - before[who] >= 8 for who in ("Ada", "Ben")),
                    proof.deadline_in(args.resume_limit * 3), procs, interval=0.5)
            resumed = round(time.time() - returned, 2)
        except Failure:
            pass
        metric("phone.pictures_resume_seconds_after_the_app_came_back", resumed)
        proof.timing_check("phone: pictures of Ada and Ben flow again within %d s of the app's return" % args.resume_limit,
                           resumed is not None and resumed <= args.resume_limit, "%s s" % resumed)
        phone.picture("back-in-front")

    # 9. leave and join again
    phone.button("leave")
    ok = True
    try:
        m.until("Ada and Ben seeing the phone leave", lambda: not state_of(ada, PHONE, "name") and not state_of(ben, PHONE, "name"), proof.deadline_in(40), procs, interval=1.0)
    except Failure:
        ok = False
    check("phone: Ada and Ben see the phone leave", ok, "")
    time.sleep(2)
    phone.picture("after-leave")
    rejoin_ok = True
    try:
        # a meeting is not a room that stays in the list: leaving it lands on the start screen, whose Join field still holds the link
        m.until("the start screen's Join field", lambda: phone.present("join-field"), proof.deadline_in(30), procs, interval=1.0)
        if link not in phone.field_text("join-field"):
            phone.set_field("join-field", link, enter=False)
        phone.app.click(selector="#" + phone.app.id("join"))
        m.until("the waiting room again", lambda: phone.present("join-now"), proof.deadline_in(30), procs, interval=1.0)
        phone.app.click(selector="#" + phone.app.id("join-now"))
        m.until("the phone connected to Ada and Ben again", lambda: proof.seen_all(phone, ["Ada", "Ben"]), proof.deadline_in(args.timeout), procs, interval=1.0)
        m.until("Ada seeing the phone again", lambda: proof.seen_all(ada, ["Ben", PHONE]), proof.deadline_in(40), procs, interval=1.0)
    except Failure as e:
        rejoin_ok = False
        log("rejoin: %s" % e)
    check("phone: it joins the call again with the same link and both peers see it", rejoin_ok, "")
    if rejoin_ok:
        ra = phone.report()
        time.sleep(6)
        proof.check_sees(PHONE, "Ada", ra, phone.report(), "again", min_fps=args.phone_min_fps)
        phone.picture("rejoined")

    check("phone: the app is alive at the end", device.alive(), "")
    metric("service.requests", dict(service.counts) if service is not None else {})


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--platform", choices=("android", "ios", "desktop"), required=True)
    parser.add_argument("--bin", required=True, help="the desktop AzMeet of the simulated peers (and the phone's stand-in with --platform desktop)")
    parser.add_argument("--out", required=True)
    parser.add_argument("--relay-bin")
    parser.add_argument("--no-relay", action="store_true", help="no relay (everyone connects directly: only for trying this script on one computer)")
    parser.add_argument("--phone-relay-url", help="with --no-relay: an address typed into the phone's relay field anyway (nothing answers there; the page is tried)")
    parser.add_argument("--worker-port", type=int, default=8787)
    parser.add_argument("--relay-port", type=int, default=3340)
    parser.add_argument("--package", default="io.azlin.meet", help="Android: the app's package")
    parser.add_argument("--apk", help="Android: the QA APK to install")
    parser.add_argument("--serial", help="Android: the adb serial")
    parser.add_argument("--udid", help="iOS: the Simulator")
    parser.add_argument("--bundle", default="io.azlin.meet", help="iOS: the bundle identifier")
    parser.add_argument("--app", help="iOS: the .app to install")
    parser.add_argument("--timeout", type=int, default=150)
    parser.add_argument("--boot-timeout", type=int, default=240, help="seconds for the phone's debug server after the start")
    parser.add_argument("--window", type=int, default=15)
    parser.add_argument("--connect-limit", type=int, default=45)
    parser.add_argument("--phone-min-fps", type=float, default=4.0)
    parser.add_argument("--min-fps", type=float, default=8.0)
    parser.add_argument("--max-delay-ms", type=int, default=600)
    parser.add_argument("--phone-sends-video", action="store_true", help="the phone has a camera whose pictures the peers must decode")
    parser.add_argument("--peers-relay-only", action="store_true", help="Ada and Ben bind no UDP socket (--relay-only): every packet of the phone goes through the relay. The Android emulator's user-mode network carries a direct path badly (run 48526878968: the direct path moved no data for 20 s, twice)")
    parser.add_argument("--first-pictures-limit", type=int, default=20, help="seconds from Join now to the first pictures of both peers")
    parser.add_argument("--resume-limit", type=int, default=15, help="seconds from the app's return to pictures flowing again")
    parser.add_argument("--soft-timing", choices=("auto", "on", "off"), default="auto",
                        help="a missed rate or delay (pictures a second, audio at the sample rate, the first pictures, the resume) is a WARN line, not a failure. "
                             "auto: on the iOS Simulator of a runner with fewer than 4 cores; the limits stay the targets")
    parser.add_argument("--width", type=int, default=1100)
    parser.add_argument("--height", type=int, default=720)
    parser.add_argument("--cap-mb", type=int, default=1000)
    parser.add_argument("--app-seconds", type=int, default=3600)
    parser.add_argument("--peer-ttl", type=int, default=120)
    args = parser.parse_args()
    args.expect_relay = False
    proof.ARGS_TIMEOUT[0] = args.timeout
    proof.MIN_FPS[0] = args.min_fps
    proof.SOFT_TIMING[0] = args.soft_timing == "on" or (args.soft_timing == "auto" and soft_timing_runner(args.platform))
    if proof.SOFT_TIMING[0]:
        log("the timing checks warn only: %s cores on this runner, targets stay %.0f pictures/s (phone %.0f), %d s to the first pictures, %d s to resume"
            % (os.cpu_count(), args.min_fps, args.phone_min_fps, args.first_pictures_limit, args.resume_limit))
    args.bin = os.path.abspath(args.bin)
    os.makedirs(args.out, exist_ok=True)
    logs = tempfile.mkdtemp(prefix="azmeet-phone-")
    procs = []
    server = service = relay = None
    try:
        if not args.no_relay:
            binary = m.iroh_relay_dev.find_binary(args.relay_bin)
            if not binary:
                raise Failure("no iroh-relay binary (%s)" % m.iroh_relay_dev.BUILD_COMMAND)
            relay = m.iroh_relay_dev.DevRelay(binary, logs, port=args.relay_port)
            procs.append(relay)
            relay.start(time.time() + 30)
            log("relay: iroh-relay %s at %s" % (relay.version, relay.url))
        server, worker = meet_standin.start(args.worker_port, args.peer_ttl, os.path.join(args.out, "service-requests.jsonl"))
        service = server.service
        log("meetings service stand-in at %s (signatures %s)" % (worker, "verified" if meet_standin.Ed25519PublicKey else "NOT verified"))
        proof.RESULTS["machine"] = {"cpus": os.cpu_count(), "load_at_start": os.getloadavg()[0] if hasattr(os, "getloadavg") else None,
                                    "platform": sys.platform, "phone": args.platform}
        proof.RESULTS["service"] = {"url": worker, "kind": "stand-in", "verifies_signatures": meet_standin.Ed25519PublicKey is not None}
        try:
            run(args, logs, args.out, worker, service, relay, procs)
        except Failure as e:
            check("the phone run reached its end", False, e)
            for p in procs:
                tail = p.tail() if hasattr(p, "tail") else ""
                if tail:
                    log("----- %s (tail) -----\n%s" % (p.tag, tail))
    finally:
        for p in reversed(procs):
            p.stop()
        if server is not None:
            server.shutdown()
        with open(os.path.join(args.out, "proof.json"), "w") as f:
            json.dump(dict(proof.RESULTS, detail=RESULTS_DETAIL), f, indent=1)
        for entry in os.listdir(logs):
            if entry.endswith((".stdout", ".stderr", ".runner", ".log", ".out", ".err")):
                shutil.copy(os.path.join(logs, entry), os.path.join(args.out, entry))
    failed = [c for c in proof.RESULTS["checks"] if not c["ok"]]
    log(proof.summary_line())
    passed = not failed and bool(proof.RESULTS["checks"])
    log("PASS" if passed else "FAIL")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
