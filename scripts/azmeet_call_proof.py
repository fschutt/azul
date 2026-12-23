#!/usr/bin/env python3
"""Does a call between AzMeet processes work? Two, then three, then four of them on one computer,
a meetings service, iroh over loopback (or through a relay), a test pattern for a camera and a tone
for a microphone, and every number read from the apps themselves.

    python3 scripts/azmeet_call_proof.py --bin target/debug/AzMeet --out proof-out [--phases two,mesh]

What it starts: the meetings service stand-in (`scripts/meet_standin.py`, in this process; or the
real one with `--worker-url`), and AzMeet processes headless under their debug servers. Each has a
test pattern (`--test-pattern`), a tone of its own pitch (`--tone-hz`) that sounds for 200 ms at
the start of every second of the computer's clock (`--tone-pulse`), and its own data folder and
device key. What a process saw of the others is asked of the app itself (the op
`azmeet_call_report`, apps/meet/src/call_proof.rs): which peers, over which path, how many
pictures of what size with which timestamps, which pitch and how loud the audio of each origin was
when the playout took it, who is muted or has the camera off, how many bytes the link carried.

Phases (`--phases`, default all):
  two    Ada creates a meeting, Ben joins. Each decodes the other's pictures (count, size, time
         rising) and hears the other's pitch, not its own. Rates: pictures per second, bits per
         second, delay from the microphone to the speaker (the pulse), CPU and memory. Ada mutes:
         Ben sees it and her audio goes silent; she unmutes. Ada turns her camera off: Ben sees it
         and her pictures stop; back on. Chat both ways, sealed on the service. Ben leaves: Ada
         sees him go and the service no longer lists him. Ben joins again.
  peerchat  The service carries no chat (CHAT_OVER_PEERS=1): two messages must come over the peers alone, sealed, and read.
  mesh   Ada and Ben are in; Cleo joins late; Dan joins later: with each arrival every process
         sees all the others, hears each at its own pitch and decodes each one's pictures; the
         CPU and memory of each process at 2, 3 and 4 participants. Dan leaves; the rest go on.
  record Ada records a call of three. Nobody is on the tape while somebody sounds who has not said yes
         (their voice can come back through any microphone). Ben says yes, Cleo says no and mutes:
         Ada and Ben are on it. Ben takes his word back and mutes: Ada alone. Every window shows the
         mark while it runs, and none after it. The file is read by its pitches.
  relay  Like `two`, but through an iroh relay only (`--relay-only`; needs the iroh-relay binary,
         `scripts/iroh_relay_dev.py`), and the relay's byte counts show it carried the call.

It writes `proof.json` (every check with its numbers, every metric) and the logs into `--out`. The
exit code is 0 when every check passed.
"""

import argparse
import array
import base64
import glob
import json
import math
import os
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
import wave

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import azmeet_e2e as m  # noqa: E402
import meet_standin  # noqa: E402
from azlin_e2e import Failure  # noqa: E402

PITCH = {"Ada": 440.0, "Ben": 660.0, "Cleo": 880.0, "Dan": 1100.0}
PORTS = {"Ada": 8801, "Ben": 8802, "Cleo": 8803, "Dan": 8804}
PITCH_TOLERANCE_HZ = 4.0
SAMPLE_RATE = 48_000
MESSAGES = ("Hello Ben, can you see me?", "Loud and clear, Ada", "Back again, Ada", "Cleo is here too")
SET_UP_LINE = "Testing one two, this line makes the room key"

MIN_FPS = [8.0]
# On a runner with few cores the checks of a rate or a delay only warn (see `timing_check`); every other check stays hard.
SOFT_TIMING = [False]
RESULTS = {"checks": [], "metrics": {}, "reports": {}}


def log(line):
    print("[call-proof] %s" % line, flush=True)


def check(name, ok, detail=""):
    """Records one check and prints it; a run goes on after a failed one to show everything it can."""
    RESULTS["checks"].append({"name": name, "ok": bool(ok), "detail": str(detail)})
    log("%s  %s%s" % ("PASS" if ok else "FAIL", name, "  (%s)" % detail if detail != "" else ""))
    return bool(ok)


def timing_check(name, ok, detail=""):
    """A check of a rate or a delay. Where SOFT_TIMING is on, a miss prints a WARN line with the measured numbers and the target, and
    the run does not fail for it: a 3-core runner shares its cores between the phone and both peers, so the numbers move from run to run."""
    if ok or not SOFT_TIMING[0]:
        return check(name, ok, detail)
    RESULTS["checks"].append({"name": name, "ok": True, "warn": True, "detail": str(detail)})
    log("WARN  %s%s  (target missed, not a failure on this runner: %s cores)" % (name, "  (%s)" % detail if detail != "" else "", os.cpu_count()))
    return True


def summary_line(results=None):
    """"N checks, M failed: names" and, when timing checks only warned, "K warned: names"."""
    checks = (results or RESULTS)["checks"]
    failed = [c for c in checks if not c["ok"]]
    warned = [c for c in checks if c.get("warn")]
    line = "%d checks, %d failed%s" % (len(checks), len(failed), ": " + "; ".join(c["name"] for c in failed) if failed else "")
    if warned:
        line += ". %d warned (timing, not failed): %s" % (len(warned), "; ".join(c["name"] for c in warned))
    return line


def metric(name, value):
    RESULTS["metrics"][name] = value
    log("metric %s = %s" % (name, json.dumps(value) if not isinstance(value, str) else value))


# ---- reading the processes ----

def parse_cputime(text):
    """Seconds of a `ps` cputime: "0:12.34" (macOS: minutes:seconds.hundredths), "1:02:03" or "1-02:03:04" (days, hours)."""
    days, _, rest = text.rpartition("-")
    seconds = 0.0
    for part in rest.split(":"):
        seconds = seconds * 60 + float(part)
    return seconds + (86400 * int(days) if days else 0)


def process_use(pid):
    """(cpu seconds, resident KiB) of a process, or None."""
    try:
        if sys.platform.startswith("linux"):
            with open("/proc/%d/stat" % pid) as f:
                fields = f.read().rsplit(")", 1)[1].split()
            ticks = os.sysconf("SC_CLK_TCK")
            cpu = (int(fields[11]) + int(fields[12])) / ticks
            with open("/proc/%d/status" % pid) as f:
                rss = int(re.search(r"VmRSS:\s+(\d+)", f.read()).group(1))
            return cpu, rss
        out = subprocess.run(["ps", "-o", "rss=,cputime=", "-p", str(pid)], capture_output=True, text=True).stdout.split()
        return parse_cputime(out[1]), int(out[0])
    except (OSError, ValueError, IndexError, AttributeError):
        return None


class Peer:
    """One AzMeet process of a run."""

    def __init__(self, name, link, args, logs, worker, relay_flags, extra=()):
        self.name = name
        self.pitch = PITCH[name]
        self.logs = logs
        data = os.path.join(logs, "data-" + name.lower())
        flags = ["--tone-hz", str(int(self.pitch)), "--tone-pulse", "--data-dir", data,
                 "--identity-file", m.identity_file(logs, name.lower())]
        flags += ["--autocreate"] if link is None else ["--join", link]
        flags += list(extra)
        flags = m.app_flags(worker, name, relay_flags[0], flags + list(relay_flags[1:]))
        self.app = m.start_app("%s-%d" % (name.lower(), int(time.time())), args.bin, PORTS[name], flags, logs, args, None,
                               timeout=args.timeout, seconds=args.timeout)
        self.started = time.time()
        self.cpu0 = None

    def ready(self, args, deadline, procs):
        m.until("%s's debug server" % self.name, lambda: self.app.op("wait_frame") is not None, deadline, procs)
        self.app.must("resize", width=args.width, height=args.height)
        self.app.frame()

    def report(self):
        """What the app saw of the call (the op `azmeet_call_report`), {} while it does not answer."""
        try:
            answer = self.app.value("azmeet_call_report")
        except Failure as e:
            if not getattr(self, "told", False):
                log("%s: the call report failed: %s" % (self.name, e))
                self.told = True
            return {}
        if isinstance(answer, dict) and "result" in answer:
            answer = answer["result"]
        return (answer or {}).get("report") or {}

    def use(self):
        return process_use(self.app.process.pid)

    def peers(self):
        return {p["name"]: p for p in self.report().get("peers", [])}

    def button(self, short):
        # deafen, the view and the debug button are rows of More; the others stand in the bar
        if short in ("deafen", "view", "drop"):
            self.app.click(selector="#" + self.app.id("more"))
            self.app.frame()
        self.app.click(selector="#" + self.app.id(short))
        self.app.frame()


def seen_all(peer, names):
    """The report of `peer` once it lists every one of `names` as connected, else None."""
    report = peer.report()
    have = {p["name"]: p for p in report.get("peers", []) if p.get("connected_ms") is not None}
    return report if all(n in have for n in names) else None


def video_of(peer_entry):
    """The camera stream of a peer entry (the biggest picture count when several renditions came)."""
    cams = [v for v in peer_entry.get("video", []) if v.get("track") == "camera"]
    return max(cams, key=lambda v: v.get("pictures") or 0) if cams else None


def rate(before, after, field):
    """Per second between two reports (their own clock `now_ms`) of a numeric field read by `field`."""
    seconds = (after["now_ms"] - before["now_ms"]) / 1000.0
    return (field(after) - field(before)) / seconds if seconds > 0 else 0.0


def delay_ms(entry):
    """The microphone-to-speaker delays of one origin's audio: each onset's clock mod 1000 (the pulse starts
    at the turn of the second on this computer's clock), the median and the worst of them."""
    onsets = (entry.get("audio") or {}).get("onsets_wall_ms") or []
    delays = [o % 1000 for o in onsets if o % 1000 < 700]
    if len(delays) < 3:
        return None
    return {"median_ms": statistics.median(delays), "max_ms": max(delays), "min_ms": min(delays), "n": len(delays)}


def check_hears(observer, source, report_a, report_b, label):
    """`observer` hears `source`: the audio of that origin carries `source`'s pitch, is loud, arrives
    at the sample rate, and from no other origin's pitch."""
    pa, pb = report_a["peers"], report_b["peers"]
    ea = next((p for p in pa if p["name"] == source), None)
    eb = next((p for p in pb if p["name"] == source), None)
    if eb is None:
        return check("%s hears %s" % (label, source), False, "no such peer in the report")
    audio = eb.get("audio") or {}
    hz = audio.get("tone_hz")
    ok = hz is not None and abs(hz - PITCH[source]) <= PITCH_TOLERANCE_HZ
    check("%s: %s's audio has %s's pitch %.0f Hz" % (label, observer, source, PITCH[source]), ok, "read %s Hz" % (None if hz is None else round(hz, 1)))
    others = [n for n in PITCH if n not in (source,)]
    wrong = hz is not None and any(abs(hz - PITCH[n]) <= PITCH_TOLERANCE_HZ for n in others)
    check("%s: %s's audio of %s is not another person's pitch" % (label, observer, source), hz is not None and not wrong, "")
    # The level is the loudest packet of the last second, and a pulsed tone has its silence: one report can fall in a second the
    # speaker side played nothing (one Android run read -90 dB beside the right pitch and the full rate). The louder of the
    # window's two reports is the level the call had.
    level = max(((e or {}).get("audio") or {}).get("level_db", -90) for e in (ea, eb))
    check("%s: %s hears %s loud enough" % (label, observer, source), level > -40, "%.1f dB" % level)
    if ea is not None and ea.get("audio"):
        grown = audio.get("samples", 0) - ea["audio"].get("samples", 0)
        seconds = (report_b["now_ms"] - report_a["now_ms"]) / 1000.0
        timing_check("%s: %s gets %s's audio at the sample rate" % (label, observer, source),
              seconds > 0 and 0.8 <= grown / (seconds * SAMPLE_RATE) <= 1.2,
              "%d samples in %.1f s = %.2f of real time" % (grown, seconds, grown / (seconds * SAMPLE_RATE) if seconds else 0))
    return True


def check_sees(observer, source, report_a, report_b, label, min_fps=None):
    min_fps = MIN_FPS[0] if min_fps is None else min_fps
    """`observer` decodes `source`'s camera: pictures arrive at a rate, have a size, and their times rise."""
    ea = next((p for p in report_a["peers"] if p["name"] == source), None)
    eb = next((p for p in report_b["peers"] if p["name"] == source), None)
    va, vb = (video_of(ea) if ea else None), (video_of(eb) if eb else None)
    if vb is None:
        return check("%s: %s decodes %s's camera" % (label, observer, source), False, "no camera stream in the report")
    fps = rate(report_a, report_b, lambda r: (video_of(next(p for p in r["peers"] if p["name"] == source)) or {}).get("pictures") or 0)
    timing_check("%s: %s decodes %s's camera at %.1f pictures/s (at least %.0f)" % (label, observer, source, fps, min_fps), fps >= min_fps,
          "%s, %sx%s, %s pictures" % (vb.get("codec"), vb.get("width"), vb.get("rows"), vb.get("pictures")))
    check("%s: %s's pictures of %s have a size" % (label, observer, source), (vb.get("width") or 0) >= 64 and (vb.get("rows") or 0) >= 36,
          "%sx%s" % (vb.get("width"), vb.get("rows")))
    # No camera stream in the first report (a peer that has just joined again) counts as time 0: the first picture is newer than none.
    rising = (vb.get("last_picture_ms") or 0) > ((va.get("last_picture_ms") or 0) if va else 0)
    check("%s: %s's newest picture of %s gets newer" % (label, observer, source), rising,
          "%s -> %s ms" % (va.get("last_picture_ms") if va else None, vb.get("last_picture_ms")))
    check("%s: %s: no gaps or lost keyframes decoding %s" % (label, observer, source), (vb.get("dropped") or 0) <= 5,
          "gaps %s, late %s, dropped %s, keyframe requests %s" % (vb.get("gaps"), vb.get("late"), vb.get("dropped"), vb.get("keyframe_requests")))
    return fps


def sealed_on_service(service, texts):
    """None of `texts` is readable in what the service holds (every field, and every base64 field decoded)."""
    held = []
    for room in service.rooms.values():
        for message in room.messages:
            held.append(message["body"])
        for member in room.members.values():
            held += [str(member.get("sealed_name") or ""), str(member.get("name") or "")]
        for peer in room.peers.values():
            held += [str(peer.get("name") or ""), peer.get("ticket") or ""]
        held += [e[3] for e in room.envelopes]
    blobs = []
    for field in held:
        blobs.append(field.encode("utf-8", "replace"))
        try:
            blobs.append(base64.b64decode(field, validate=True))
        except ValueError:
            pass
    return {t: any(t.encode("utf-8") in b for b in blobs) for t in texts}, sum(1 for h in held if h)


def stop(procs, *peers):
    m.stop(procs, *[p.app for p in peers])


def start_peers(args, logs, worker, relay, procs, names, link=None, deadline=None):
    """Ada (creates) and the others (join) started; returns {name: Peer} and the link."""
    peers = {}
    for name in names:
        if name == "Ada" and link is None:
            ada = Peer("Ada", None, args, logs, worker, relay)
            procs.append(ada.app)
            peers["Ada"] = ada
            link = m.until("Ada's meeting link (AZMEET_LINK)", lambda: (ada.app.printed("AZMEET_LINK") or [None])[0], deadline, procs)
            log("Ada created %s" % link.split("#")[0])
        else:
            peer = Peer(name, link, args, logs, worker, relay)
            procs.append(peer.app)
            peers[name] = peer
    for peer in peers.values():
        peer.ready(args, deadline, procs)
    return peers, link


def join_time(peers, names, deadline, procs):
    """Seconds from each peer's start until it is in the call with everyone of `names` (excluding itself)."""
    times = {}
    for peer in peers:
        others = [n for n in names if n != peer.name]
        m.until("%s connected to %s" % (peer.name, ", ".join(others)), lambda peer=peer, others=others: seen_all(peer, others), deadline, procs, interval=0.5)
        times[peer.name] = round(time.time() - peer.started, 2)
    return times


def all_hear_and_see(group, label, window, args, deadline, procs, results):
    """Every peer of `group` hears and sees every other, over a window of `window` seconds."""
    names = [p.name for p in group]
    for peer in group:
        m.until("%s's first picture and sound from each of the others" % peer.name, lambda peer=peer: all(
            (p["name"] in names and video_of(p) and (video_of(p).get("pictures") or 0) > 3 and (p.get("audio") or {}).get("tone_hz") is not None)
            for p in peer.report().get("peers", [])) and len(peer.report().get("peers", [])) == len(group) - 1, deadline, procs, interval=1.0)
    first = {p.name: p.report() for p in group}
    use_a = {p.name: p.use() for p in group}
    time.sleep(window)
    second = {p.name: p.report() for p in group}
    use_b = {p.name: p.use() for p in group}
    for peer in group:
        a, b = first[peer.name], second[peer.name]
        for other in group:
            if other is peer:
                continue
            check_hears(peer.name, other.name, a, b, label)
            check_sees(peer.name, other.name, a, b, label)
    per = {}
    for peer in group:
        a, b = first[peer.name], second[peer.name]
        seconds = (b["now_ms"] - a["now_ms"]) / 1000.0
        entry = {"seconds": round(seconds, 1), "peers": {}}
        if a.get("pumps") is not None and b.get("pumps") is not None and seconds > 0:
            entry["pump_hz"] = round((b["pumps"] - a["pumps"]) / seconds, 1)
        if use_a[peer.name] and use_b[peer.name]:
            entry["cpu_percent_of_one_core"] = round(100 * (use_b[peer.name][0] - use_a[peer.name][0]) / seconds, 1)
            entry["rss_mib"] = round(use_b[peer.name][1] / 1024.0, 1)
        for p in b["peers"]:
            q = next((x for x in a["peers"] if x["name"] == p["name"]), None)
            vb, va = video_of(p), (video_of(q) if q else None)
            link_stats = {
                "direct": p.get("direct"),
                "rtt_ms": p.get("rtt_ms"),
                "connected_ms": p.get("connected_ms"),
                "first_picture_ms": vb.get("first_picture_ms") if vb else None,
                "first_audio_ms": p.get("first_audio_ms"),
                "codec": vb.get("codec") if vb else None,
                "size": "%sx%s" % (vb.get("width"), vb.get("rows")) if vb else None,
                "lost_packets": p.get("lost_packets"),
            }
            if q:
                link_stats["pictures_per_s"] = round(((vb.get("pictures") or 0) - ((va or {}).get("pictures") or 0)) / seconds, 1) if vb else None
                link_stats["video_kbit_per_s"] = round(8 * ((vb.get("bytes") or 0) - ((va or {}).get("bytes") or 0)) / seconds / 1000.0, 1) if vb else None
                link_stats["link_kbit_per_s_in"] = round(8 * (p["bytes_received"] - q["bytes_received"]) / seconds / 1000.0, 1)
                link_stats["link_kbit_per_s_out"] = round(8 * (p["bytes_sent"] - q["bytes_sent"]) / seconds / 1000.0, 1)
            link_stats["audio_delay"] = delay_ms(p)
            audio = p.get("audio") or {}
            link_stats["audio_late_or_silent"] = {"late": audio.get("late"), "silent": audio.get("silent"), "overflow": audio.get("overflow")}
            entry["peers"][p["name"]] = link_stats
        per[peer.name] = entry
        direct_all = all(p.get("direct") is True for p in b["peers"])
        if args.expect_relay:
            check("%s: %s's links go through the relay (no direct path)" % (label, peer.name),
                  not any(p.get("direct") is True for p in b["peers"]), json.dumps({p["name"]: p.get("direct") for p in b["peers"]}))
        else:
            check("%s: %s's links are direct (no relay)" % (label, peer.name), direct_all, json.dumps({p["name"]: p.get("direct") for p in b["peers"]}))
    results[label] = per
    RESULTS["reports"][label] = {name: {"first": first[name], "second": second[name]} for name in first}
    return first, second


def deadline_in(seconds):
    return time.time() + seconds


# ---- the phases ----

def phase_two(args, logs, out, worker, service, relay, procs, label="two"):
    deadline = deadline_in(args.timeout)
    peers, link = start_peers(args, logs, worker, relay, procs, ["Ada"], None, deadline)
    ada = peers["Ada"]
    ben_peers, _ = start_peers(args, logs, worker, relay, procs, ["Ben"], link, deadline)
    ben = ben_peers["Ben"]
    results = {}
    times = join_time([ada, ben], ["Ada", "Ben"], deadline, procs)
    metric("%s.connect_seconds_after_process_start" % label, times)
    ra, rb = ada.report(), ben.report()
    check("%s: both are in the call" % label, ra.get("in_call") and rb.get("in_call"), "Ada %s, Ben %s" % (ra.get("in_call"), rb.get("in_call")))
    check("%s: each sees exactly one other" % label, len(ra["peers"]) == 1 and len(rb["peers"]) == 1, "")
    check("%s: both saw the same room" % label, ra.get("room") == rb.get("room") and bool(ra.get("room")), ra.get("room"))
    for peer in (ada, ben):
        peer.app.screenshot(os.path.join(out, "%s-%s-call.png" % (label, peer.name.lower())))
    first, second = all_hear_and_see([ada, ben], label, args.window, args, deadline, procs, results)
    # one-way audio delay as Ben hears Ada, and Ada hears Ben
    for observer, source, rep in (("Ben", "Ada", second["Ben"]), ("Ada", "Ben", second["Ada"])):
        entry = next(p for p in rep["peers"] if p["name"] == source)
        d = delay_ms(entry)
        metric("%s.audio_delay_%s_to_%s" % (label, source.lower(), observer.lower()), d)
        check("%s: the pulse of %s reaches %s within %d ms (microphone to speaker, one computer)" % (label, source, observer, args.max_delay_ms),
              d is not None and d["median_ms"] <= args.max_delay_ms, d)
    metric("%s.rates" % label, results[label])

    # mute: Ada mutes herself; Ben sees it and her audio is silence; Ada unmutes
    def peer_state(observer, source, key):
        return next((p.get(key) for p in observer.report().get("peers", []) if p["name"] == source), None)

    def active(observer, source):
        return ((next((p for p in observer.report().get("peers", []) if p["name"] == source), {}).get("audio") or {}).get("active_packets")) or 0

    ada.button("mic")
    ok = True
    try:
        m.until("Ben seeing Ada muted", lambda: peer_state(ben, "Ada", "muted") is True, deadline_in(15), procs, interval=0.5)
    except Failure:
        ok = False
    check("%s: Ben sees that Ada muted herself" % label, ok, "muted=%s" % peer_state(ben, "Ada", "muted"))
    time.sleep(2)
    before = active(ben, "Ada")
    time.sleep(3)
    heard = active(ben, "Ada") - before
    check("%s: Ada muted: no sound reaches Ben in 3 s" % label, heard <= 2, "%d active packets" % heard)
    check("%s: Ada muted: she still hears Ben" % label, active(ada, "Ben") > 0, "")
    ada.button("mic")
    ok = True
    try:
        m.until("Ben seeing Ada unmuted", lambda: peer_state(ben, "Ada", "muted") is False, deadline_in(15), procs, interval=0.5)
    except Failure:
        ok = False
    check("%s: Ben sees that Ada unmuted" % label, ok, "muted=%s" % peer_state(ben, "Ada", "muted"))
    before = active(ben, "Ada")
    time.sleep(5)
    check("%s: Ada unmuted: sound reaches Ben again (a pulse is 10 packets a second)" % label, active(ben, "Ada") - before >= 10, "%d active packets in 5 s" % (active(ben, "Ada") - before))

    # camera off / on
    def pictures(observer, source):
        entry = next((p for p in observer.report().get("peers", []) if p["name"] == source), None)
        v = video_of(entry) if entry else None
        return (v or {}).get("pictures") or 0

    ada.button("cam")
    ok = True
    try:
        m.until("Ben seeing Ada's camera off", lambda: peer_state(ben, "Ada", "sends_camera") is False, deadline_in(20), procs, interval=0.5)
    except Failure:
        ok = False
    check("%s: Ben sees that Ada's camera is off" % label, ok, "sends_camera=%s" % peer_state(ben, "Ada", "sends_camera"))
    time.sleep(2)
    before = pictures(ben, "Ada")
    time.sleep(3)
    check("%s: camera off: no new pictures reach Ben in 3 s" % label, pictures(ben, "Ada") - before <= 1, "%d pictures" % (pictures(ben, "Ada") - before))
    ada.button("cam")
    ok = True
    try:
        m.until("Ben seeing Ada's camera on", lambda: peer_state(ben, "Ada", "sends_camera") is True, deadline_in(20), procs, interval=0.5)
    except Failure:
        ok = False
    check("%s: Ben sees that Ada's camera is on again" % label, ok, "sends_camera=%s" % peer_state(ben, "Ada", "sends_camera"))
    before = pictures(ben, "Ada")
    time.sleep(5)
    check("%s: camera on: pictures reach Ben again" % label, pictures(ben, "Ada") - before >= 8, "%d pictures in 5 s" % (pictures(ben, "Ada") - before))

    return peers, ben, link, deadline, results


def chat_line(sender, receiver, sender_name, text, use_enter, deadline, procs, require_peer):
    """`sender` opens the chat panel and sends `text` (Enter, or the Send button); `receiver` prints it (AZMEET_CHAT), shows it in its
    chat panel, and the sender shows it once. Over which path it came is recorded: AZMEET_PEER_CHAT is the line of a record that came from the peer
    before the service's copy; `require_peer` (the service carries no chat) makes it a requirement. Returns whether it came from the peer first."""
    sender.app.op("azmeet_panel", panel="chat")
    sender.app.frame()
    sender.app.click(selector="#" + sender.app.id("chat-field"))
    sender.app.frame()
    sender.app.must("text_input", text=text)
    sender.app.frame()
    if use_enter:
        sender.app.must("key_down", key="Return")
        sender.app.must("key_up", key="Return")
    else:
        sender.app.click(selector="#" + sender.app.id("chat-send"))
    sender.app.frame()
    line = "%s: %s" % (sender_name, text)
    m.until("%s's message on %s's stdout" % (sender_name, receiver.name), lambda: line in receiver.app.printed("AZMEET_CHAT"), deadline, procs)
    from_peer = line in receiver.app.printed("AZMEET_PEER_CHAT")
    if require_peer and not from_peer:
        m.until("%s's message from the peer (AZMEET_PEER_CHAT) on %s's stdout" % (sender_name, receiver.name),
                lambda: line in receiver.app.printed("AZMEET_PEER_CHAT"), deadline, procs)
        from_peer = True
    receiver.app.op("azmeet_panel", panel="chat")
    receiver.app.frame()
    m.until("the message in %s's chat panel" % receiver.name, lambda: any(t == text for t in receiver.app.texts()), deadline, procs)
    shown = [t for t in sender.app.texts() if t == text]
    if len(shown) != 1:
        raise Failure("%s's window shows the sent text %d times" % (sender.name, len(shown)))
    return from_peer


def holds_room_key(peer, members):
    """Whether `peer` has opened a key of its call's room that is sealed to `members` people (its line AZMEET_KEY <room> epoch=.. key=.. members=N)."""
    rooms = peer.app.printed("AZMEET_ROOM")
    if not rooms:
        return False
    return any(line.startswith(rooms[0] + " ") and ("members=%d " % members) in line + " " for line in peer.app.printed("AZMEET_KEY"))


def chat_both_ways(ada, ben, service, label, procs, require_peer=False):
    """Ada writes with Enter, Ben answers with the Send button: each arrives and reads in the other's panel; then none of the words is readable
    on the service (when there is one to look at, and the room's chat goes through it). A set-up line comes first (see below)."""
    ok = True
    paths = []
    try:
        # The room's key is made when the first line is written (the rotation rule) and reaches the other with its next read of the service,
        # so a first line arrives as a record of the peer before its key, and opens when the key comes. A set-up line makes the key; then the
        # two lines that are measured meet a key on both sides, and show which path they took.
        chat_line(ada, ben, "Ada", SET_UP_LINE, True, deadline_in(args_timeout()), procs, False)
        m.until("both holding the room key of two", lambda: holds_room_key(ada, 2) and holds_room_key(ben, 2), deadline_in(args_timeout()), procs)
        paths.append(chat_line(ada, ben, "Ada", MESSAGES[0], True, deadline_in(args_timeout()), procs, require_peer))
        paths.append(chat_line(ben, ada, "Ben", MESSAGES[1], False, deadline_in(args_timeout()), procs, require_peer))
    except Failure as e:
        ok = False
        log("chat: %s" % e)
    check("%s: chat arrives both ways and reads in the other's panel" % label, ok, "first over the peer: %s" % paths)
    if service is not None:
        time.sleep(3)  # the sealed copies reach the service
        found, held = sealed_on_service(service, [*MESSAGES[:2], SET_UP_LINE])
        stored = sum(len(r.messages) for r in service.rooms.values())
        metric("%s.messages_on_service" % label, stored)
        if service.chat_over_peers:
            check("%s: the service carries no message (the chat travels over the peers alone)" % label, stored == 0, "%d messages held" % stored)
        else:
            check("%s: the service holds the chat sealed (%d fields held, none readable)" % (label, held),
                  held > 0 and not any(found.values()), json.dumps(found))
    return paths


ARGS_TIMEOUT = [150]


def args_timeout():
    return ARGS_TIMEOUT[0]


def phase_two_full(args, logs, out, worker, service, relay, procs, label="two"):
    peers, ben, link, deadline, results = phase_two(args, logs, out, worker, service, relay, procs, label)
    ada = peers["Ada"]
    chat_both_ways(ada, ben, service, label, procs, require_peer=bool(service is not None and service.chat_over_peers))
    deadline = deadline_in(args.timeout)

    # Ben leaves; Ada sees him go; the service no longer lists his endpoint
    node_count = lambda: sum(len(r.peers) for r in service.rooms.values()) if service is not None else None
    before = node_count()
    ben.button("leave")
    ok = True
    try:
        m.until("Ada seeing Ben leave", lambda: not ada.report().get("peers"), deadline_in(30), procs, interval=0.5)
    except Failure:
        ok = False
    check("%s: Ben leaves and Ada sees him gone" % label, ok, "Ada's peers: %s" % [p["name"] for p in ada.report().get("peers", [])])
    if service is not None:
        try:
            m.until("the service dropping Ben's endpoint", lambda: node_count() < before, deadline_in(20), procs, interval=0.5)
            gone = True
        except Failure:
            gone = False
        check("%s: the service no longer lists Ben's endpoint" % label, gone, "%s -> %s endpoints" % (before, node_count()))
    # Ben comes back (a new process: a late join of a known device)
    stop(procs, ben)
    again, _ = start_peers(args, logs, worker, relay, procs, ["Ben"], link, deadline)
    ben2 = again["Ben"]
    ok = True
    try:
        m.until("Ada and Ben connected again", lambda: seen_all(ada, ["Ben"]) and seen_all(ben2, ["Ada"]), deadline_in(90), procs, interval=0.5)
    except Failure:
        ok = False
    check("%s: Ben joins again and both connect" % label, ok, "")
    if ok:
        rb = ben2.report()
        time.sleep(6)
        check_sees("Ben", "Ada", rb, ben2.report(), label + "/again")
    stop(procs, ada, ben2)
    RESULTS["metrics"]["%s.detail" % label] = results


def phase_peerchat(args, logs, out, worker, service, relay, procs):
    """The meetings service carries no chat (the Worker's CHAT_OVER_PEERS=1: a message post is refused, a room says `chat: "peers"`): the
    messages of a call can only come over the peers, sealed, and must still arrive and read. Needs the in-process stand-in."""
    label = "peerchat"
    if service is None:
        log("peerchat phase SKIPPED: it needs the stand-in (the real service's setting is its own)")
        return False
    service.chat_over_peers = True
    try:
        deadline = deadline_in(args.timeout)
        peers, link = start_peers(args, logs, worker, relay, procs, ["Ada"], None, deadline)
        ben_peers, _ = start_peers(args, logs, worker, relay, procs, ["Ben"], link, deadline)
        ada, ben = peers["Ada"], ben_peers["Ben"]
        join_time([ada, ben], ["Ada", "Ben"], deadline, procs)
        paths = chat_both_ways(ada, ben, service, label, procs, require_peer=True)
        check("%s: both messages came over the peers" % label, paths == [True, True], paths)
        stop(procs, ada, ben)
    finally:
        service.chat_over_peers = bool(args.chat_over_peers)
    return True


def phase_mesh(args, logs, out, worker, service, relay, procs):
    label = "mesh"
    deadline = deadline_in(args.timeout * 2)
    peers, link = start_peers(args, logs, worker, relay, procs, ["Ada"], None, deadline)
    start_peers_ben, _ = start_peers(args, logs, worker, relay, procs, ["Ben"], link, deadline)
    group = [peers["Ada"], start_peers_ben["Ben"]]
    results = {}
    join_time(group, ["Ada", "Ben"], deadline, procs)
    all_hear_and_see(group, label + "/2", args.window, args, deadline, procs, results)
    for names in (["Cleo"], ["Dan"]):
        time.sleep(8)
        deadline = deadline_in(args.timeout)
        late, _ = start_peers(args, logs, worker, relay, procs, names, link, deadline)
        group.append(late[names[0]])
        everyone = [p.name for p in group]
        times = join_time(group, everyone, deadline, procs)
        metric("%s.%d_connect_seconds_after_process_start" % (label, len(group)), times)
        all_hear_and_see(group, "%s/%d" % (label, len(group)), args.window, args, deadline, procs, results)
        for peer in group:
            peer.app.screenshot(os.path.join(out, "%s-%d-%s.png" % (label, len(group), peer.name.lower())))
    # chat in a mesh of four: Ada to the three others
    ok = True
    deadline = deadline_in(args.timeout)
    try:
        group[0].app.op("azmeet_panel", panel="chat")
        group[0].app.frame()
        group[0].app.click(selector="#" + group[0].app.id("chat-field"))
        group[0].app.frame()
        group[0].app.must("text_input", text=MESSAGES[3])
        group[0].app.frame()
        group[0].app.must("key_down", key="Return")
        group[0].app.must("key_up", key="Return")
        for other in group[1:]:
            m.until("%s's chat line from Ada" % other.name, lambda other=other: "Ada: %s" % MESSAGES[3] in other.app.printed("AZMEET_CHAT"), deadline, procs)
    except Failure as e:
        ok = False
        log("mesh chat: %s" % e)
    check("%s: a chat line of Ada reaches the three others" % label, ok, "")
    # Dan leaves; the rest go on
    dan = group.pop()
    stop(procs, dan)
    ok = True
    try:
        m.until("the others seeing Dan go", lambda: all(len(p.report().get("peers", [])) == len(group) - 1 for p in group), deadline_in(60), procs, interval=1.0)
    except Failure:
        ok = False
    check("%s: after Dan's process ends, the three others see two peers each" % label, ok, "")
    stop(procs, *group)
    metric("%s.detail" % label, results)


def loudness_at(samples, hz, rate=SAMPLE_RATE):
    """How loud the tone `hz` is in `samples` (16 bit), as its amplitude from 0 to 1 (Goertzel). The mean of blocks of a tenth of a
    second: over a longer one two computers' clocks and the gaps of a pulsed tone turn its phase, and a tone that is there cancels out."""
    block, loud = rate // 10, []
    turn = 2.0 * math.cos(2.0 * math.pi * hz / rate)
    for start in range(0, len(samples) - block + 1, block):
        one = two = 0.0
        for sample in samples[start:start + block]:
            one, two = sample / 32768.0 + turn * one - two, one
        loud.append(2.0 * math.sqrt(max(one * one + two * two - turn * one * two, 0.0)) / block)
    return sum(loud) / len(loud) if loud else 0.0


def tape_so_far(path):
    """The samples of a recording, also of one that is still being written: what the file holds after its header."""
    with wave.open(path, "rb") as tape:
        kind = (tape.getframerate(), tape.getnchannels(), tape.getsampwidth())
        if kind != (SAMPLE_RATE, 1, 2):
            raise Failure("the recording is %d Hz, %d channels, %d bytes" % kind)
        samples = array.array("h", tape.readframes(tape.getnframes()))
    if sys.byteorder == "big":
        samples.byteswap()
    return samples


def on_tape(samples, names, floor=0.01):
    """Which of `names` can be heard in `samples` by their pitch, and how loud each is."""
    loud = {name: round(loudness_at(samples, PITCH[name]), 4) for name in names}
    return [name for name in names if loud[name] >= floor], loud


def phase_record(args, logs, out, worker, service, relay, procs):
    label, names = "record", ["Ada", "Ben", "Cleo"]
    deadline = deadline_in(args.timeout * 2)
    peers, link = start_peers(args, logs, worker, relay, procs, ["Ada"], None, deadline)
    peers.update(start_peers(args, logs, worker, relay, procs, ["Ben", "Cleo"], link, deadline)[0])
    ada, ben, cleo = (peers[name] for name in names)
    join_time([ada, ben, cleo], names, deadline, procs)

    def shows(peer, short):
        peer.app.frame()
        return peer.app.has("#" + peer.app.id(short))

    def shown_by(short, group, want=True):
        try:
            m.until("%s %s" % (short, "shown" if want else "gone"), lambda: all(bool(shows(p, short)) == want for p in group), deadline_in(30), procs, interval=0.5)
            return True
        except Failure as e:
            log("%s: %s" % (label, e))
            return False

    def toggle():
        ada.app.click(selector="#" + ada.app.id("more"))
        ada.app.frame()
        ada.app.click(selector="#" + ada.app.id("record"))
        ada.app.frame()

    check("record: no window shows a mark before anybody records", not any(shows(p, "record-mark") for p in peers.values()))
    toggle()
    check("record: every window shows that Ada records", shown_by("record-mark", [ada, ben, cleo]))
    check("record: Ben and Cleo are asked, Ada is not", shown_by("record-ask", [ben, cleo]) and not shows(ada, "record-ask"))
    tapes = m.until("the file of the recording", lambda: glob.glob(os.path.join(logs, "data-ada", "**", "recording", "1.wav"), recursive=True), deadline_in(30), procs)

    def stretch(what, want):
        """`args.window` seconds of the running recording, without its edges: exactly `want` are on them."""
        time.sleep(3)
        begin = len(tape_so_far(tapes[0]))
        time.sleep(args.window)
        part = tape_so_far(tapes[0])[begin:]
        heard, loud = on_tape(part, names)
        seconds = len(part) / float(SAMPLE_RATE)
        check("record: %s: on the tape are %s" % (what, " and ".join(want) or "nobody"), heard == want and seconds >= args.window / 2.0, "%.1f s, %s" % (seconds, loud))

    stretch("before anybody answered, while all sound", [])
    time.sleep(1.5)  # a question stands for half a second before a yes to it counts
    ben.app.click(selector="#" + ben.app.id("record-yes"))
    cleo.app.click(selector="#" + cleo.app.id("record-no"))
    check("record: nobody is asked twice", shown_by("record-ask", [ben, cleo], False))
    stretch("Ben said yes, Cleo no, while all sound", [])
    ada.app.screenshot(os.path.join(out, "record-ada.png"))
    cleo.app.screenshot(os.path.join(out, "record-cleo.png"))
    cleo.button("mic")
    stretch("Cleo is muted", ["Ada", "Ben"])
    ben.app.click(selector="#" + ben.app.id("record-out"))
    stretch("Ben took his word back and sounds", [])
    ben.app.screenshot(os.path.join(out, "record-ben.png"))
    ben.button("mic")
    stretch("Ben is muted too", ["Ada"])
    toggle()
    check("record: the mark is gone everywhere when it ends", shown_by("record-mark", [ada, ben, cleo], False))
    beside = os.path.splitext(tapes[0])[0] + ".json"
    m.until("the file beside the sound", lambda: os.path.exists(beside), deadline_in(30), procs)
    with open(beside, encoding="utf-8") as f:
        about = json.load(f)
    voices = {v["name"]: len(v["in"]) for v in about["voices"]}
    check("record: the file beside it says when Ben was in it, and that Cleo never was", voices.get("Ben") == 1 and not voices.get("Cleo") and bool(about["ended_unix_ms"]), json.dumps(about["voices"]))
    others = [path for name in ("ben", "cleo") for path in glob.glob(os.path.join(logs, "data-" + name, "**", "*.wav"), recursive=True)]
    check("record: only the one who records has a file", not others, " ".join(others))
    stop(procs, ada, ben, cleo)


def phase_relay(args, logs, out, worker, service, procs):
    """The two-person phase again through a local iroh relay only (`--relay-only`: no UDP socket, so no direct path can
    form), and the relay's own counters say it carried the call."""
    relay_mod = m.iroh_relay_dev
    binary = relay_mod.find_binary(args.relay_bin)
    if not binary:
        log("relay phase SKIPPED: no iroh-relay binary (%s)" % relay_mod.BUILD_COMMAND)
        RESULTS["metrics"]["relay.skipped"] = "no iroh-relay binary"
        return False
    relay = relay_mod.DevRelay(binary, logs)
    procs.append(relay)
    try:
        relay.start(time.time() + 30)
    except relay_mod.RelayError as e:
        raise Failure(str(e))
    log("relay: iroh-relay %s at %s" % (relay.version, relay.url))
    before = relay.metrics()
    args.expect_relay = True
    try:
        phase_two_full(args, logs, out, worker, service, (relay.url, "--relay-only"), procs, label="relay")
        got, passed_on, accepts = relay.relayed(before)
    finally:
        args.expect_relay = False
        m.stop(procs, relay)
    metric("relay.relayed", {"kib_from_clients": round(got / 1024), "kib_passed_on": round(passed_on / 1024), "connections": int(accepts)})
    floor = args.min_relayed_kib * 1024
    check("relay: the relay took the call's bytes (%d KiB in, %d KiB out, at least %d each, %d connections)"
          % (got / 1024, passed_on / 1024, args.min_relayed_kib, accepts), got >= floor and passed_on >= floor and accepts >= 2, "")
    return True


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--bin", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--phases", default="two,mesh")
    parser.add_argument("--worker-url", help="a real meetings service instead of the stand-in")
    parser.add_argument("--timeout", type=int, default=150, help="seconds each step may take")
    parser.add_argument("--window", type=int, default=12, help="seconds each rate is measured over")
    parser.add_argument("--width", type=int, default=1100)
    parser.add_argument("--height", type=int, default=720)
    parser.add_argument("--max-delay-ms", type=int, default=400)
    parser.add_argument("--min-fps", type=float, default=8.0, help="pictures a second one decoded stream must reach")
    parser.add_argument("--chat-over-peers", action="store_true", help="the stand-in carries no chat (the Worker's CHAT_OVER_PEERS=1)")
    parser.add_argument("--cap-mb", type=int, default=1000, help="(unused: the apps run uncapped; the shared start helper wants it)")
    parser.add_argument("--app-seconds", type=int, default=3600)
    parser.add_argument("--relay-bin")
    parser.add_argument("--min-relayed-kib", type=int, default=256, help="what the relay must carry each way for the relay phase to pass")
    parser.add_argument("--peer-ttl", type=int, default=120)
    parser.add_argument("--keep-logs", action="store_true")
    args = parser.parse_args()
    args.expect_relay = False
    ARGS_TIMEOUT[0] = args.timeout
    MIN_FPS[0] = args.min_fps
    args.bin = os.path.abspath(args.bin)
    os.makedirs(args.out, exist_ok=True)
    logs = tempfile.mkdtemp(prefix="azmeet-proof-")
    procs = []
    server = service = None
    passed = False
    try:
        if args.worker_url:
            worker = args.worker_url.rstrip("/")
            m.until("the meeting service at %s" % worker, lambda: m.http_json(worker + "/health").get("ok") is True, time.time() + 30, procs)
        else:
            server, worker = meet_standin.start(0, args.peer_ttl, os.path.join(args.out, "service-requests.jsonl"))
            service = server.service
            service.chat_over_peers = bool(args.chat_over_peers)
            log("meetings service stand-in at %s (signatures %s)" % (worker, "verified" if meet_standin.Ed25519PublicKey else "NOT verified"))
        RESULTS["machine"] = {"cpus": os.cpu_count(), "load_at_start": os.getloadavg()[0] if hasattr(os, "getloadavg") else None, "platform": sys.platform,
                              "build": "release" if "/release/" in args.bin else "debug"}
        RESULTS["service"] = {"url": worker, "kind": "real" if args.worker_url else "stand-in",
                              "verifies_signatures": bool(args.worker_url) or meet_standin.Ed25519PublicKey is not None}
        local = ("off",)
        for phase in [p.strip() for p in args.phases.split(",") if p.strip()]:
            log("==== phase %s" % phase)
            try:
                if phase == "two":
                    phase_two_full(args, logs, args.out, worker, service, local, procs)
                elif phase == "peerchat":
                    phase_peerchat(args, logs, args.out, worker, service, local, procs)
                elif phase == "mesh":
                    phase_mesh(args, logs, args.out, worker, service, local, procs)
                elif phase == "record":
                    phase_record(args, logs, args.out, worker, service, local, procs)
                elif phase == "relay":
                    phase_relay(args, logs, args.out, worker, service, procs)
                else:
                    raise Failure("no phase %r" % phase)
            except Failure as e:
                check("phase %s ran to its end" % phase, False, e)
                for p in procs:
                    log("----- %s (tail) -----\n%s" % (p.tag, p.tail()))
            for p in list(procs):
                if hasattr(p, "stop"):
                    m.stop(procs, p)
        if service is not None:
            RESULTS["service"]["requests"] = dict(service.counts)
        passed = all(c["ok"] for c in RESULTS["checks"]) and bool(RESULTS["checks"])
    finally:
        for p in reversed(procs):
            p.stop()
        if server is not None:
            server.shutdown()
        with open(os.path.join(args.out, "proof.json"), "w") as f:
            json.dump(RESULTS, f, indent=1)
        for entry in os.listdir(logs):
            if entry.endswith((".stdout", ".stderr", ".runner", ".log")):
                shutil.copy(os.path.join(logs, entry), os.path.join(args.out, entry))
    log(summary_line())
    log("PASS" if passed else "FAIL")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
