#!/usr/bin/env python3
"""azbuilder_proof.py: the downloaded AzBuilder starts its editor with nothing set, on a Linux runner with a virtual display.

    python3 scripts/ci/azbuilder_proof.py --app demos-out/AzBuilder-linux --out azbuilder-proof [--no-chrome]

What it proves (every line is a check of azbuilder-proof/proof.json, and the exit code is 0 only when all pass):

  start    the executable runs under `env -i` with PATH and HOME and nothing else (a DISPLAY is added only when it cannot find the
           display without one, and the result says so), opens a window, and prints its editor address on stderr;
  opener   the system's opener (a stand-in `xdg-open` that writes its argument to a file) was asked for a link of its own;
  guard    without a link, with a wrong one, from another Host and from another Origin the server refuses (403); a link is answered with
           the cookie and a redirect, once: the second visit with it gets a page that says so, and no key stands in an address or in the
           app's output; the debug server's JSON endpoint answers with the cookie and with the X-Azul-Key header; an idle connection does
           not hold up the next request;
  editor   headless Chrome loads the editor from the opener's link and shows the builder (its palette cards); screenshot editor.png;
  window   the native window: screenshot native.png (the X server's root window) and native-op.png (the engine's own capture);
  notice   with no opener on the PATH the app shows a window with a Copy button (native-notice.png; its text is read back with OCR
           when tesseract is installed), and the link in the terminal works;
  none     with the server unable to start (AZ_DEBUG, a developer's override, names a port that is taken) the app prints no
           address and shows a window that says the editor is not running (native-noserver.png);
  stop     the app ends when asked.

Python 3, standard library only. Needs Xvfb, and optionally Chrome (google-chrome / chromium), xwd + ImageMagick (`convert`) and
tesseract; what is missing is said, and a missing optional tool is a skipped check, never a pass.
"""
import argparse
import base64
import http.client
import http.server
import json
import os
import pathlib
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time

ADDRESS = re.compile(r"AzBuilder editor: (http://127\.0\.0\.1:(\d+)/\?enter=([0-9a-f]{32}))\s*$", re.M)
CHECKS = []
SKIPPED = []
NOTES = []
WHO = {}    # {package, leg}: what the verdict is for, written into proof.json


def say(text):
    print(text, flush=True)


def check(name, ok, detail=""):
    """Record one check; a failed one is printed with its detail."""
    CHECKS.append({"name": name, "ok": bool(ok), "detail": str(detail)[:400]})
    say(f"[{'PASS' if ok else 'FAIL'}] {name}" + (f": {detail}" if detail and not ok else ""))
    return bool(ok)


def skip(name, why):
    SKIPPED.append({"name": name, "why": why})
    say(f"[skip] {name}: {why}")


class Display:
    """A virtual X display for the app and the screenshots of it."""

    def __init__(self, number=99):
        self.name = f":{number}"
        self.process = None

    def start(self):
        if shutil.which("Xvfb") is None:
            raise SystemExit("azbuilder_proof: no Xvfb (apt-get install xvfb)")
        self.process = subprocess.Popen(["Xvfb", self.name, "-screen", "0", "1500x950x24", "-nolisten", "tcp"],
                                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        socket_path = pathlib.Path("/tmp/.X11-unix") / ("X" + self.name[1:])
        for _ in range(100):
            if socket_path.exists():
                return
            time.sleep(0.1)
        raise SystemExit("azbuilder_proof: Xvfb did not come up")

    def stop(self):
        if self.process:
            self.process.terminate()
            try:
                self.process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.process.kill()


class App:
    """One run of the executable under `env -i`."""

    def __init__(self, binary, work, name, path_dirs, display=None):
        self.binary = str(pathlib.Path(binary).resolve())
        self.dir = work / name
        self.dir.mkdir(parents=True, exist_ok=True)
        self.home = self.dir / "home"
        self.home.mkdir(exist_ok=True)
        self.log = self.dir / "stderr.txt"
        self.opened = self.dir / "opened.txt"
        self.process = None
        # `env -i`: exactly these variables, no others
        self.env = {"PATH": ":".join(path_dirs), "HOME": str(self.home)}
        if display:
            self.env["DISPLAY"] = display
        self.address = self.port = self.word = None
        self.key = None      # what a visit with the link brought (`guard_checks`)

    def start(self):
        out = open(self.log, "wb")
        self.process = subprocess.Popen([self.binary], env=self.env, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT,
                                        start_new_session=True)

    def text(self):
        try:
            return self.log.read_text(encoding="utf-8", errors="replace")
        except OSError:
            return ""

    def wait_address(self, seconds):
        """Poll the log for the editor address line; False when the app ended or the time ran out."""
        end = time.time() + seconds
        while time.time() < end:
            found = ADDRESS.search(self.text())
            if found:
                self.address, self.port, self.word = found.group(1), int(found.group(2)), found.group(3)
                return True
            if self.process.poll() is not None:
                return False
            time.sleep(0.25)
        return False

    def alive(self):
        return self.process is not None and self.process.poll() is None

    def stop(self):
        """Ask it to end; (exited by itself, seconds it took)."""
        if not self.alive():
            return True, 0.0
        started = time.time()
        os.killpg(self.process.pid, signal.SIGTERM)
        try:
            self.process.wait(timeout=15)
            return True, time.time() - started
        except subprocess.TimeoutExpired:
            os.killpg(self.process.pid, signal.SIGKILL)
            self.process.wait()
            return False, time.time() - started


def request(port, method, path, headers=None, body=None, timeout=20):
    """One HTTP request to the server by hand (no redirect, no cookie jar): (status, headers dict, body bytes)."""
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
    try:
        conn.request(method, path, body=body, headers=headers or {})
        response = conn.getresponse()
        data = response.read()
        return response.status, {k.lower(): v for k, v in response.getheaders()}, data
    finally:
        conn.close()


def key_of(headers, port):
    """The key of the run, out of the cookie that a visit with a link gets; empty when there is none for this port."""
    found = re.match(rf"azul_key_{port}=([0-9a-f]{{32}});", headers.get("set-cookie", ""))
    return found.group(1) if found else ""


def guard_checks(app, label):
    """The server's refusals and the way in, by hand."""
    port, word = app.port, app.word
    own = {"Host": f"127.0.0.1:{port}"}
    status, _, body = request(port, "GET", "/", own)
    check(f"{label}: the address without a link is refused", status == 403 and b"Refused" in body, f"{status} {body[:80]!r}")
    status, _, _ = request(port, "GET", "/?enter=" + "0" * 32, own)
    check(f"{label}: a link the app never made is refused", status == 403, status)
    status, _, _ = request(port, "GET", f"/?enter={word}", {"Host": f"evil.example:{port}"})
    check(f"{label}: another Host (DNS rebinding) is refused even with a link", status == 403, status)

    status, headers, _ = request(port, "GET", f"/?enter={word}", own)
    key = app.key = key_of(headers, port)
    flags = headers.get("set-cookie", "")
    folder = headers.get("location", "")
    check(f"{label}: a link answers with a redirect to the folder of this run and the cookie",
          status == 302 and re.fullmatch(r"/[0-9a-f]{32}/", folder) and bool(key) and "HttpOnly" in flags and "SameSite=Strict" in flags,
          f"{status} {len(folder)} {flags[:20]}")
    check(f"{label}: the cookie is for this folder only, so no server on another port gets it", f"; Path={folder};" in flags, flags[:20])
    status, headers, body = request(port, "GET", f"/?enter={word}", own)
    check(f"{label}: the same link lets nobody else in, and the page says what to do",
          status == 403 and "set-cookie" not in headers and b"This link does not work any more" in body, f"{status} {body[:160]!r}")
    check(f"{label}: the key stands in no output of the app", bool(key) and key not in app.text())
    status, _, _ = request(port, "POST", "/", dict(own, **{"X-Azul-Key": key, "Origin": "https://evil.example"}), b'{"op":"get_state"}')
    check(f"{label}: a POST from another web page is refused even with the key", status == 403, status)
    status, _, _ = request(port, "POST", "/", dict(own, **{"Content-Type": "text/plain"}), b'{"op":"get_state"}')
    check(f"{label}: a POST without the key is refused", status == 403, status)

    with_cookie = dict(own, Cookie=f"azul_key_{port}={key}")
    status, headers, body = request(port, "GET", folder, with_cookie)
    check(f"{label}: the editor's page is served with the cookie", status == 200 and "text/html" in headers.get("content-type", "")
          and len(body) > 1000, f"{status} {headers.get('content-type')} {len(body)} bytes")
    own_origin = dict(with_cookie, Origin=f"http://127.0.0.1:{port}", **{"Content-Type": "text/plain"})
    status, _, body = request(port, "POST", folder, own_origin, b'{"op":"get_state"}')
    answered = False
    try:
        answered = status == 200 and isinstance(json.loads(body), dict)
    except ValueError:
        pass
    check(f"{label}: the debug server's JSON endpoint answers the page's own request", answered, f"{status} {body[:120]!r}")
    status, _, body = request(port, "GET", "/health", dict(own, **{"X-Azul-Key": key}))
    check(f"{label}: /health answers with the key in a header and names the port", status == 200 and str(port).encode() in body,
          f"{status} {body[:120]!r}")

    # A browser holds a spare connection open without a request: it must not hold up the next one.
    idle = socket.create_connection(("127.0.0.1", port), timeout=5)
    try:
        started = time.time()
        status, _, _ = request(port, "GET", "/health", dict(own, **{"X-Azul-Key": key}), timeout=30)
        waited = time.time() - started
    finally:
        idle.close()
    check(f"{label}: an idle connection does not hold up the next request", status == 200 and waited < 2.0, f"{waited:.1f} s")


class Doorway:
    """A page on another port of this computer that sets the app's cookie and leads to the app (cookies do not keep ports apart). It lets
    a browser with an empty profile in when the links of the run are used up."""

    def __init__(self, port, key):
        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                self.send_response(302)
                self.send_header("Location", f"http://127.0.0.1:{port}/")
                self.send_header("Set-Cookie", f"azul_key_{port}={key}; Path=/; HttpOnly; SameSite=Strict")
                self.end_headers()

            def log_message(self, *_):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.address = f"http://127.0.0.1:{self.server.server_address[1]}/"

    def __enter__(self):
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        return self.address

    def __exit__(self, *_):
        self.server.shutdown()
        self.server.server_close()


def chrome_binary():
    for name in ("google-chrome", "google-chrome-stable", "chromium", "chromium-browser"):
        found = shutil.which(name)
        if found:
            return found
    return None


def chrome(work, url, shot=None, dump=None, budget=25000):
    """Headless Chrome on `url`: a screenshot and/or the DOM after the page ran. (ok, text)."""
    binary = chrome_binary()
    profile = tempfile.mkdtemp(prefix="chrome-")      # not under the output folder: it is uploaded
    cmd = [binary, "--headless=new", "--no-sandbox", "--disable-gpu", "--disable-dev-shm-usage", "--hide-scrollbars",
           f"--user-data-dir={profile}", "--window-size=1500,950", f"--virtual-time-budget={budget}",
           "--run-all-compositor-stages-before-draw", "--no-first-run", "--disable-extensions"]
    if shot:
        cmd.append(f"--screenshot={shot}")
    if dump:
        cmd.append("--dump-dom")
    cmd.append(url)
    try:
        done = subprocess.run(cmd, capture_output=True, text=True, timeout=120)
    except subprocess.TimeoutExpired:
        return False, "chrome did not finish in 120 s"
    return done.returncode == 0, done.stdout if dump else done.stderr[-300:]


def ocr(path):
    """The text of the window in a screenshot of the display: cut out the middle (the windows are centred on the 1500x950 display),
    enlarged three times, read as one block."""
    small = pathlib.Path(tempfile.gettempdir()) / (pathlib.Path(path).name + ".ocr.png")
    tool = shutil.which("convert") or shutil.which("magick")
    source = str(path)
    if tool:
        subprocess.run([tool, str(path), "-crop", "700x420+400+265", "+repage", "-colorspace", "Gray", "-resize", "300%", str(small)],
                       check=False, timeout=60)
        if small.is_file():
            source = str(small)
    return subprocess.run(["tesseract", source, "-", "--psm", "6"], capture_output=True, text=True, timeout=120).stdout


def png_ok(path, minimum=20000):
    try:
        data = pathlib.Path(path).read_bytes()
    except OSError:
        return False
    return data[:8] == b"\x89PNG\r\n\x1a\n" and len(data) >= minimum


def native_shot(display, path):
    """The X server's root window as a PNG (xwd + ImageMagick); False when the tools are not there."""
    if not (shutil.which("xwd") and (shutil.which("convert") or shutil.which("magick"))):
        return None
    xwd = str(pathlib.Path(tempfile.gettempdir()) / (pathlib.Path(path).name + ".xwd"))
    subprocess.run(["xwd", "-root", "-display", display, "-silent", "-out", xwd], check=False, timeout=60)
    tool = [shutil.which("convert") or shutil.which("magick")]
    subprocess.run(tool + [xwd, str(path)], check=False, timeout=60)
    return png_ok(path, 1000)


def engine_shot(app, path):
    """The engine's capture of the window, over the debug server (op take_native_screenshot)."""
    own = {"Host": f"127.0.0.1:{app.port}", "X-Azul-Key": app.key, "Content-Type": "text/plain"}
    try:
        status, _, body = request(app.port, "POST", "/", own, b'{"op":"take_native_screenshot"}', timeout=60)
    except OSError as e:
        return False, str(e)
    found = re.search(rb"base64,([A-Za-z0-9+/=]+)", body)
    if status != 200 or not found:
        return False, f"{status} {body[:160]!r}"
    pathlib.Path(path).write_bytes(base64.b64decode(found.group(1)))
    return png_ok(path, 1000), f"{len(found.group(1))} base64 characters"


def start_with_display(binary, work, name, path_dirs, display, wait):
    """Start with PATH and HOME only; when the app cannot find the display that way, once more with the session's DISPLAY.
    -> (app, whether DISPLAY was needed)."""
    app = App(binary, work, name, path_dirs)
    app.start()
    if app.wait_address(wait):
        return app, False
    say(f"{name}: no editor address with PATH and HOME only; log: {app.text()[-300:]!r}")
    app.stop()
    app = App(binary, work, name + "-display", path_dirs, display)
    app.start()
    app.wait_address(wait)
    return app, True


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--app", required=True, help="the AzBuilder executable")
    ap.add_argument("--out", required=True, help="where the log, the pictures and proof.json go")
    ap.add_argument("--package", default="", help="the app's package name, for the status table (proof.json)")
    ap.add_argument("--leg", default="", help="the column of the status table the executable is for, e.g. linux")
    ap.add_argument("--no-chrome", action="store_true", help="skip the browser (a runner without Chrome)")
    ap.add_argument("--wait", type=int, default=60, help="seconds to wait for the editor address")
    args = ap.parse_args(argv)
    WHO.update(package=args.package, leg=args.leg)
    work = pathlib.Path(args.out).resolve()
    work.mkdir(parents=True, exist_ok=True)
    if not pathlib.Path(args.app).is_file():
        sys.exit(f"azbuilder_proof: {args.app} is not a file")

    display = Display()
    display.start()
    # the stand-in opener: what a desktop's xdg-open is asked to open is written to a file
    shim = work / "shim"
    shim.mkdir(exist_ok=True)
    opener = shim / "xdg-open"
    nothing = work / "nothing-here"      # a PATH with no opener
    nothing.mkdir(exist_ok=True)
    try:
        # ---- A: a desktop with a browser (the opener answers) ----
        # (the stand-in knows where to write by its own text: the app's environment holds nothing for it)
        (work / "A").mkdir(exist_ok=True)
        opener.write_text(f'#!/bin/sh\nprintf %s "$1" > "{work / "A" / "opened.txt"}"\n', encoding="utf-8")
        opener.chmod(0o755)
        app, needed_display = start_with_display(args.app, work, "A", [str(shim), "/usr/bin", "/bin"], display.name, args.wait)
        check("start: the executable prints a link to the editor (a free port, a word of 32 hex digits)", app.address is not None,
              app.text()[-400:])
        if app.address is None:
            raise SystemExit(finish(work, 1))
        NOTES.append("the app found the display with PATH and HOME only" if not needed_display else
                     "the app needed the session's DISPLAY besides PATH and HOME (every desktop session sets it; nothing else was set)")
        say("note: " + NOTES[-1])
        check("start: the port is not the old fixed one", app.port != 8765 and app.port > 1024, app.port)
        time.sleep(1.0)
        opened = (work / "A" / "opened.txt")
        link = opened.read_text(encoding="utf-8") if opened.exists() else ""
        check("opener: the system's opener was asked for a link of its own to the same editor",
              re.fullmatch(rf"http://127\.0\.0\.1:{app.port}/\?enter=[0-9a-f]{{32}}", link) and link != app.address, link or "never called")
        check("start: the app is still running", app.alive(), app.text()[-300:])
        guard_checks(app, "A")

        if args.no_chrome or chrome_binary() is None:
            skip("editor: headless Chrome", "no Chrome on this runner" if not args.no_chrome else "--no-chrome")
        else:
            # (the opener's own link, the way a person's browser gets it: within its minute)
            ok, dom = chrome(work, link or app.address, dump=True)
            (work / "editor-dom.html").write_text(dom, encoding="utf-8")
            check("editor: Chrome loads the editor from the link and shows the builder (palette cards)",
                  ok and "azb-card" in dom, f"{len(dom)} characters of DOM, azb-card: {'azb-card' in dom}")
            ok, _ = chrome(work, f"http://127.0.0.1:{app.port}/", shot=str(work / "refused.png"), budget=3000)
            check("editor: the address a visitor types without a link shows the refusal", ok and png_ok(work / "refused.png", 1000))
            with Doorway(app.port, app.key) as door:
                ok, why = chrome(work, door, shot=str(work / "editor.png"), budget=25000)
            check("editor: screenshot editor.png", ok and png_ok(work / "editor.png"), why)
        got = native_shot(display.name, work / "native.png")
        if got is None:
            skip("window: native.png", "no xwd / ImageMagick")
        else:
            check("window: screenshot of the X display with the window (native.png)", got)
        ok, why = engine_shot(app, work / "native-op.png")
        check("window: the engine's own capture of the window (native-op.png)", ok, why)
        ended, took = app.stop()
        check("stop: the app ends when asked", ended, f"{took:.1f} s")

        # ---- B: a computer with no browser to open (no opener on the PATH) ----
        app, needed_display = start_with_display(args.app, work, "B", [str(nothing)], display.name, args.wait)
        check("notice: with no opener the app still prints its address and runs", app.address is not None and app.alive(),
              app.text()[-300:])
        if app.address:
            time.sleep(3.0)
            got = native_shot(display.name, work / "native-notice.png")
            if got is None:
                skip("notice: the window with the address", "no xwd / ImageMagick")
            else:
                check("notice: screenshot of the window that shows the address (native-notice.png)", got)
                if shutil.which("tesseract") and got:
                    text = ocr(work / "native-notice.png")
                    (work / "native-notice.txt").write_text(text, encoding="utf-8")
                    check("notice: the window says the browser could not be opened and offers the link",
                          "browser" in text.lower() and ("copy" in text.lower() or "link" in text.lower()), text[:200].replace("\n", " "))
                else:
                    skip("notice: its text read back", "no tesseract")
            status, _, _ = request(app.port, "GET", f"/?enter={app.word}", {"Host": f"127.0.0.1:{app.port}"})
            check("notice: the link in the terminal works", status == 302, status)
        ended, took = app.stop()
        check("stop: the second run ends when asked", ended, f"{took:.1f} s")

        # ---- C: no editor server (the port a developer named with AZ_DEBUG is taken, so the server does not start) ----
        # The only variable here is the developer's override, on purpose: it is the one way to make a build that HAS the server not start it.
        taken = socket.socket()
        taken.bind(("127.0.0.1", 0))
        taken.listen(1)
        port = taken.getsockname()[1]
        app = App(args.app, work, "C", [str(nothing)], display.name)
        app.env["AZ_DEBUG"] = str(port)
        app.start()
        time.sleep(8.0)
        text = app.text()
        check("none: a server that did not start prints no editor address and says why", app.alive() and "AzBuilder editor:" not in text
              and "failed to bind" in text, text[-300:])
        got = native_shot(display.name, work / "native-noserver.png")
        if got is None:
            skip("none: the window that says there is no editor", "no xwd / ImageMagick")
        else:
            check("none: screenshot of the window that says there is no editor (native-noserver.png)", got)
            if shutil.which("tesseract") and got:
                said = ocr(work / "native-noserver.png")
                (work / "native-noserver.txt").write_text(said, encoding="utf-8")
                flat = " ".join(said.lower().split())    # the text wraps: a phrase can break over two lines
                check("none: the window says the editor is not running, in plain words",
                      "editor" in flat and ("could not start" in flat or "not running" in flat), flat[:200])
            else:
                skip("none: its text read back", "no tesseract")
        app.stop()
        taken.close()
    finally:
        display.stop()
    return finish(work, 0 if all(c["ok"] for c in CHECKS) else 1)


def finish(work, code):
    failed = [c for c in CHECKS if not c["ok"]]
    (work / "proof.json").write_text(json.dumps({"pass": not failed and bool(CHECKS), "checks": CHECKS, "skipped": SKIPPED,
                                                 "notes": NOTES, **WHO}, indent=2), encoding="utf-8")
    lines = ["| check | result |", "|---|---|"] + [f"| {c['name']} | {'pass' if c['ok'] else 'FAIL: ' + c['detail'][:120]} |" for c in CHECKS]
    lines += [f"| {s['name']} | skipped: {s['why']} |" for s in SKIPPED] + [f"| note | {n} |" for n in NOTES]
    (work / "proof.md").write_text("\n".join(lines) + "\n", encoding="utf-8")
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as fh:
            fh.write("### AzBuilder editor proof (Linux, `env -i`)\n\n" + "\n".join(lines) + "\n")
    say(f"azbuilder_proof: {len(CHECKS) - len(failed)} of {len(CHECKS)} checks pass, {len(SKIPPED)} skipped")
    return 1 if failed or not CHECKS else code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
