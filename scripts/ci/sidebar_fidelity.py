#!/usr/bin/env python3
"""sidebar_fidelity.py: the pictures of the shared widgets (Sidebar, tab strip, Preview, rail) as the engine draws them.

    python3 scripts/ci/sidebar_fidelity.py <dir of the desktop QA build's apps> <out dir> [--dpi 192] [--only app/file ...]

Each scenario file of the list below runs in one process of its app (headless CPU backend, `AZ_E2E`), once per scale. The scale is
set by one `dpi_changed` step in front of every test of the file (96 dpi is scale 1, 192 is scale 2); the window sizes stay the
file's own, in logical points. The pictures land in <out>/<app>/<file stem>@<scale>x/NN.png, the output of the process next to it
as <file stem>@<scale>x.log, the captions (`SHOT ...` prints) as captions.txt.

This is a QA tool, not a gate: a scenario that fails still leaves its pictures, and the exit code only says that the run itself broke.
"""
import argparse
import copy
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[2]

# (app binary name, the example folder, the files, extra arguments of the app)
SETS = [
    ("AzWidgets", "examples/azul-widgets", ["sidebar_pictures.json", "sidebar_tools_pictures.json", "sidebar.json", "sidebar_text_size.json", "tab_touch_phone.json", "phone_sections.json", "tab_ribbon_band.json", "tab_content_toggle.json", "tab_overflow_pictures.json"], []),
    ("AzDrive", "examples/azul-drive", ["redesign.json", "redesign_phone.json", "redesign_phone_sizes.json", "redesign_sizes.json", "redesign_quick.json", "../../../scripts/ci/probes/icons_centred_phone.json"], ["--screen", "home", "--sample"]),
    ("AzWriter", "examples/azul-writer", ["writer_rail.json", "writer_first_look.json", "writer_tabs.json", "writer_text_sizes.json"], ["--sample"]),
    ("AzSheets", "apps/sheets", ["sheets_first_look.json", "sheets_rail.json", "sheets_tabs.json", "sheets_chart_pane.json"], ["--sample"]),
    ("AzShow", "apps/show", ["show_first_look.json", "show_rail.json", "show_notes_pane.json"], ["--sample"]),
]

ANSI = re.compile(r"\x1b\[[0-9;]*m")


def with_scale(scenario_file, dpi, dest):
    """Copy a scenario file with one `dpi_changed` step in front of every test; return the path of the copy."""
    data = json.loads(pathlib.Path(scenario_file).read_text(encoding="utf-8"))
    tests = data if isinstance(data, list) else [data]
    out = []
    for test in tests:
        test = copy.deepcopy(test)
        test["steps"] = [{"op": "dpi_changed", "dpi": dpi}] + test["steps"]
        out.append(test)
    dest.write_text(json.dumps(out if isinstance(data, list) else out[0], indent=1), encoding="utf-8")
    return dest


def run_one(binary, app, folder, name, extra, dpi, out_dir, scratch):
    stem = pathlib.Path(name).stem
    scale = dpi // 96
    label = "%s@%dx" % (stem, scale)
    shots = out_dir / app / label
    shots.mkdir(parents=True, exist_ok=True)
    scenario = with_scale(ROOT / folder / "e2e" / name, dpi, scratch / (label + ".json"))
    home = scratch / (label + "-home")
    for sub in ("data", "home", "downloads", "cache", "systemp"):
        (home / sub).mkdir(parents=True, exist_ok=True)
    phone = "phone" in stem
    if app == "AzDrive":
        if phone:
            # a folder of 80 files besides the sample's: the list scrolls (the selection follows)
            for n in range(1, 81):
                (home / "home" / ("file-%03d.txt" % n)).write_text("file %03d\n" % n)
        else:
            (home / "home" / "big.txt").write_text("a line of a long text, longer than the preview reads\n" * 6000)
    env = dict(os.environ)
    env.update({
        "AZ_BACKEND": "headless",
        "AZ_E2E": str(scenario),
        "AZ_E2E_SHOT_DIR": str(shots),
        "AZ_LOG": "off",
        "AZLIN_CONFIG": str(home / "no-azlin-config.json"),
        "AZLIN_DATA": str(home / "data"),
        "TMPDIR": str(home / "systemp"),
    })
    args = [str(binary)] + list(extra)
    if app == "AzDrive":
        env.update({
            "AZUL_DRIVES": str(home / "drives.json"),
            "AZDRIVE_HOME": str(home / "home"),
            "AZDRIVE_DOWNLOADS": str(home / "downloads"),
            "AZDRIVE_CACHE": str(home / "cache"),
            "AZDRIVE_DIALOGS": "inline",
            "AZDRIVE_SYNC_POLL": "3600",
            "AZDRIVE_SYNC_SETTLE_MS": "0",
            "AZ_KEYRING_FILE": str(home / "keyring.json"),
        })
        args += ["--form", "phone" if phone else "desktop"]
    elif app == "AzWriter":
        args += ["--data-dir", str(home / "data")]
    log = out_dir / app / (label + ".log")
    with open(log, "wb") as handle:
        try:
            code = subprocess.run(args, env=env, stdout=handle, stderr=subprocess.STDOUT, timeout=600).returncode
        except subprocess.TimeoutExpired:
            code = 124
    text = ANSI.sub("", log.read_text(errors="replace"))
    captions = [m.group(1) for m in re.finditer(r"\[e2e\] SHOT (.*)$", text, re.M)]
    (shots / "captions.txt").write_text("".join("%02d %s\n" % (i + 1, c) for i, c in enumerate(captions)), encoding="utf-8")
    result = [l for l in text.splitlines() if l.startswith("test result:")]
    pictures = len(list(shots.glob("*.png")))
    print("%s/%s exit %d, %d pictures, %s" % (app, label, code, pictures, result[-1] if result else "no report"), flush=True)
    return code


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("apps_dir")
    parser.add_argument("out")
    parser.add_argument("--dpi", type=int, action="append", default=[])
    parser.add_argument("--only", action="append", default=[])
    options = parser.parse_args()
    dpis = options.dpi or [192]
    out = pathlib.Path(options.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    broken = 0
    with tempfile.TemporaryDirectory() as tmp:
        scratch = pathlib.Path(tmp)
        for app, folder, files, extra in SETS:
            binary = pathlib.Path(options.apps_dir) / ("%s-e2e-linux" % app)
            if not binary.exists():
                print("no binary for %s (%s)" % (app, binary))
                broken += 1
                continue
            binary.chmod(0o755)
            for name in files:
                if options.only and "%s/%s" % (app, name) not in options.only and name not in options.only:
                    continue
                for dpi in dpis:
                    run_one(binary.resolve(), app, folder, name, extra, dpi, out, scratch)
    return 1 if broken else 0


if __name__ == "__main__":
    sys.exit(main())
