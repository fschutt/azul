#!/usr/bin/env python3
"""wp_b_android_open_proof.py: AzNotes and AzContacts opened by ANOTHER app on the emulator, with pictures (standard library only).

Run through the QA's emulator tool (it boots the emulator and calls this script in place of android_probe.py), one app's QA APK at a time:

    AZ_PROBE_PY=scripts/ci/wp_b_android_open_proof.py bash scripts/ci/android_probe.sh out AzNotes-e2e-android-x86_64.apk

WP-F's ShareLab plays the other app (scripts/ci/sharelab: a provider that serves hello.md, plain.txt, card.vcf ... and a SendActivity that starts an app with a
VIEW or a SEND of them, the way a file manager or a mail app does, with a read grant): the intent filters the app's manifest was generated from its
`[[app.documents]]` (scripts/documents_manifest.py) are what lets the system offer the app at all, so this is also the proof of the declarations.

  AzNotes:    a VIEW of hello.md (text/markdown) becomes a page; a SEND of plain.txt (text/plain) becomes a page; the same VIEW as the request that STARTS the app
              (the library is not read yet: the request waits and is opened when the load answers).
  AzContacts: a VIEW of card.vcf (text/x-vcard) opens the import preview; the same as the request that starts the app.

The evidence of each step: the app's own stdout lines (`AZNOTES_OPEN_REQUEST files 1 texts 0 failed 0 launched 0`, `AZNOTES_ARRIVED <id> <name>`,
`AZCONTACTS_OPEN_REQUEST files 1 failed 0 launched 0`), which reach logcat as the tag RustStdoutStderr, and a picture of the screen. One activity record and one
`android_main` after every step (the share does not start a second copy). The exit status is 0 when every expectation held, 1 when one did not, 2 when an app
could not be installed or started. Pictures in <out>/pictures/, the log of each step in <out>/logs/, the verdict in <out>/open-proof.json and open-proof.md.
"""
import argparse
import json
import re
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import android_files_proof as fp  # noqa: E402  (WP-F's proof: the ShareLab constants and the Proof helpers)
import android_probe as probe  # noqa: E402

# what each app is sent: (step name, ShareLab's action, the document it serves, the type of the intent, the app's marker that says the file arrived)
CASES = {
    "AzNotes": {
        "marker": "AZNOTES_OPEN_REQUEST",
        "arrived": "AZNOTES_ARRIVED",
        "steps": [
            ("view-markdown", "VIEW", "hello.md", "text/markdown", "hello.md"),
            ("send-text-file", "SEND", "plain.txt", "text/plain", "plain.txt"),
        ],
        "cold": ("view-markdown-cold", "VIEW", "hello.md", "text/markdown", "hello.md"),
    },
    "AzContacts": {
        "marker": "AZCONTACTS_OPEN_REQUEST",
        "arrived": "",
        "steps": [
            ("view-vcard", "VIEW", "card.vcf", "text/x-vcard", ""),
        ],
        "cold": ("view-vcard-cold", "VIEW", "card.vcf", "text/x-vcard", ""),
    },
}


# ---- pure parts -------------------------------------------------------------------------------------------------------------------------

def app_of(apk_name):
    """`AzNotes` from `AzNotes-e2e-android-x86_64.apk` (the first part of the file's name)."""
    return Path(apk_name).name.split("-", 1)[0]


def request_lines(logcat, marker):
    """The app's open-request lines (`<marker> files 1 texts 0 failed 0 launched 0`) of a logcat dump, as dicts of their numbers."""
    out = []
    for line in probe.marker_lines(logcat, marker):
        found = dict((k, int(v)) for k, v in re.findall(r"\b(files|texts|failed|launched)\s+(\d+)", line))
        if found:
            out.append(found)
    return out


def arrived_names(logcat, marker):
    """The names after `<marker> <id> ` in a logcat dump: the files that became pages."""
    names = []
    for line in probe.marker_lines(logcat, marker):
        m = re.search(re.escape(marker) + r"\s+\S+\s+(.*?)\s*$", line)
        if m:
            names.append(m.group(1))
    return names


# ---- the proof --------------------------------------------------------------------------------------------------------------------------

class OpenProof(fp.Proof):
    """WP-F's Proof (the device, the pictures, the expectations, ShareLab's SendActivity) with the two things this proof adds: starting the app on its own and waiting for its lines."""

    def start_app(self, seconds=10.0):
        """A cold start of the app by its launcher, and time for its first frame and its first load."""
        self.dev.sh(f"am force-stop {self.package}")
        self.dev.sh(f"am force-stop {fp.LAB_PACKAGE}")
        self.dev.adb("logcat", "-c")
        time.sleep(0.5)
        self.dev.sh(f"am start -n {self.package}/{fp.APP_ACTIVITY}")
        time.sleep(seconds)

    def wait_lines(self, marker, count=1, seconds=40.0):
        """The app's open-request lines once `count` of them are there (or when the time is up)."""
        t0 = time.time()
        got = []
        while time.time() - t0 < seconds:
            got = request_lines(self.log(), marker)
            if len(got) >= count:
                break
            time.sleep(1.0)
        return got

    def step(self, app, case, step, cold):
        name, action, doc, mime, arrived = step
        marker = case["marker"]
        self.say(f"- {name}: ShareLab sends {action} of {doc} ({mime}) to {app}{' as the request that STARTS the app' if cold else ' while it runs'}")
        if cold:
            self.dev.sh(f"am force-stop {self.package}")
            self.dev.sh(f"am force-stop {fp.LAB_PACKAGE}")
            self.dev.adb("logcat", "-c")
            time.sleep(1.0)
        else:
            self.start_app()
        self.shot(f"{name}-0-before")
        out = self.send(action, doc, mime)
        self.say(f"  [info] am start: {(out or '').strip()[:200]}")
        got = self.wait_lines(marker, seconds=45.0 if cold else 30.0)
        time.sleep(6.0 if cold else 4.0)
        self.shot(f"{name}-1-after")
        self.expect(len(got) >= 1, f"{name}: the app's open handler heard the request", f"{len(got)} lines of {marker}")
        if got:
            line = got[-1]
            self.expect(line.get("files") == 1 and line.get("failed") == 0, f"{name}: one file arrived, none failed", json.dumps(line))
            self.expect(line.get("launched") == (1 if cold else 0), f"{name}: the request says whether it started the app", json.dumps(line))
        if arrived and case["arrived"]:
            names = arrived_names(self.log(), case["arrived"])
            self.expect(arrived in names, f"{name}: the file became a page ({case['arrived']} names it)", json.dumps(names))
        self.one_instance(name)
        self.save_log(name)


def main(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--apk", required=True, help="an app's QA APK (AzNotes or AzContacts)")
    ap.add_argument("--out", required=True)
    ap.add_argument("--serial", default="")
    ap.add_argument("--lab-apk", default="", help="a built ShareLab (default: built here with scripts/ci/sharelab/build.sh)")
    args, _unknown = ap.parse_known_args(argv)
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    app = app_of(args.apk)
    case = CASES.get(app)
    if case is None:
        print(f"{app} declares no document type: nothing to open it with")
        return 0
    dev = probe.Dev(args.serial)
    package, _activity = probe.launcher_of(args.apk)
    lab = args.lab_apk
    if not lab:
        lab = str(out / "sharelab.apk")
        built = subprocess.run(["bash", str(Path(__file__).resolve().parent / "sharelab" / "build.sh"), lab], capture_output=True, text=True)
        print(built.stdout[-400:], built.stderr[-1200:])
        if built.returncode != 0:
            print("ShareLab could not be built")
            return 2
    for apk in (args.apk, lab):
        text = dev.adb("install", "-r", "-t", str(apk), timeout=300)
        if "Success" not in text:
            print(f"the install of {apk} failed: {text.strip()[:300]}")
            return 2
    dev.adb("root", timeout=30)
    dev.adb("wait-for-device", timeout=60)
    dev.sh("input keyevent 82")
    dev.sh("setprop debug.az.env 'AZ_LOG=info'")
    proof = OpenProof(dev, out, package)
    proof.say(f"# {app}: opened with another app")
    # what the system knows of the app before any step: which activities resolve each intent (a filter that is missing is seen here)
    lines = []
    for _name, action, doc, mime, _arrived in case["steps"] + [case["cold"]]:
        intent = f"android.intent.action.{action}"
        lines.append(f"$ cmd package query-activities --brief -a {intent} -t {mime} -d content://com.azul.sharelab.docs/{doc}" if action == "VIEW"
                     else f"$ cmd package query-activities --brief -a {intent} -t {mime}")
        lines.append(dev.sh(f"cmd package query-activities --brief -a {intent} -t {mime}" + (f" -d content://com.azul.sharelab.docs/{doc}" if action == "VIEW" else "")) or "(nothing)")
    (out / "logs").mkdir(parents=True, exist_ok=True)
    (out / "logs" / "diagnostics.txt").write_text("\n".join(lines), encoding="utf-8", errors="replace")
    resolves = "\n".join(lines)
    proof.expect(package in resolves, f"the system offers {app} for the types it declared (query-activities names {package})", resolves[-300:])
    for step in case["steps"]:
        try:
            proof.step(app, case, step, cold=False)
        except Exception as e:  # a step that raised is a failed step, not a missing report
            proof.expect(False, f"step {step[0]} ran", repr(e))
        dev.sh("input keyevent 4")
        dev.sh("input keyevent 3")
        time.sleep(1.0)
    try:
        proof.step(app, case, case["cold"], cold=True)
    except Exception as e:
        proof.expect(False, f"step {case['cold'][0]} ran", repr(e))
    (out / "open-proof.json").write_text(json.dumps({"app": app, "ok": proof.ok, "results": proof.results}, indent=1), encoding="utf-8")
    (out / "open-proof.md").write_text(f"# {app}: opened with another app\n\n" + "\n".join(proof.lines) + "\n", encoding="utf-8")
    print(f"\nopen proof of {app}:", "PASS" if proof.ok else "FAIL")
    return 0 if proof.ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
