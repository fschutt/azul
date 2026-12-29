"""The first start of every app, for app_scenes.py: its window, with an empty folder, on a desktop and on a phone, paints more than its buttons.

It needs no file per app. It counts the letters that are painted: the text items of the display lists of the window and of its VirtualViews. A
window whose content is gone (`with_children` replaces the children that are there) has none and is red.
"""

import http.client
import json
import re
import shlex
import subprocess
import time
import urllib.request

import editing_scenes
from editing_scenes import debug_key

# What a window without a page still paints are the three buttons of its title bar.
LEAST = 20
SECONDS = 60
FORMS = {
    "desktop": [{"op": "resize", "width": 1280, "height": 800}],
    "phone": [{"op": "resize", "width": 411, "height": 915}, {"op": "set_display_preset", "preset": "pixel8"}],
}
SETTLED = [{"op": "wait_frame"}, {"op": "wait_frame"}, {"op": "wait_settled", "timeout_ms": 3000}, {"op": "wait_frame"}]


def starts(table):
    """program -> its row: the last one of the list, which is the one for all of its other files."""
    return {row.program: row for row in table if row.program != "-"}


def arguments(row, data):
    """As a person starts it: without the sample. What keeps the program off the network stays."""
    return [word for word in shlex.split(row.args.replace("{data}", str(data))) if word != "--sample"]


def environment(row):
    """Without the words that fix the form of the window or choose a sample: the size decides."""
    return {name: value for name, value in row.environment.items() if not re.search(r"_(FORM|SAMPLE)", name)}


def values(answer, name):
    """Every list called `name` in the answer, wherever its envelope puts it."""
    if isinstance(answer, dict):
        if isinstance(answer.get(name), list):
            yield answer[name]
        else:
            for value in answer.values():
                yield from values(value, name)


def painted(items, width, height):
    """The letters of the text items that lie in the window and have an ink."""
    letters = 0
    for item in items:
        if item.get("type") != "text" or not item.get("glyph_count"):
            continue
        x, y, w, h = (item.get(side) or 0 for side in ("x", "y", "width", "height"))
        clear = len(item.get("color") or "") == 9 and item["color"].endswith("00")
        if w > 0 and h > 0 and not clear and x < width and y < height and x + w > 0 and y + h > 0:
            letters += item["glyph_count"]
    return letters


def look(command, env, here, log, form):
    """(letters, the picture's error or "") of the first window of `command`."""
    port = editing_scenes.RUNNING.port()
    env = {name: value for name, value in env.items() if name != "AZ_E2E"} | debug_key.env(port)
    size = FORMS[form][0]
    end = time.monotonic() + SECONDS

    def ask(op, **more):
        left = max(1, end - time.monotonic())
        body = json.dumps({"op": op, "timeout_secs": int(left), **more}).encode()
        with debug_key.urlopen(urllib.request.Request(f"http://127.0.0.1:{port}/", data=body, method="POST"), timeout=left) as answer:
            return json.loads(answer.read().decode("utf-8") or "{}")

    with open(log, "wb") as said:
        going = editing_scenes.RUNNING.start(command, cwd=here, env=env, stdin=subprocess.DEVNULL, stdout=said, stderr=subprocess.STDOUT)
        letters, error, sized = 0, "", False
        try:
            while time.monotonic() < end:
                if going.poll() is not None:
                    return letters, f"the app ended with {going.returncode}"
                try:
                    if not sized:
                        steps = editing_scenes.results(ask("run_e2e_tests", tests=[{"name": "first start", "steps": FORMS[form] + SETTLED}]))
                        wrong = [f"{step['op']}: {step.get('error')}" for step in steps if step["status"] == "fail"]
                        if wrong or not steps:
                            return 0, wrong[0] if wrong else "no steps in the answer"
                        sized = True
                    doms = [dom["dom_id"] for found in values(ask("list_doms"), "doms") for dom in found] or [0]
                    letters = sum(painted(items, size["width"], size["height"]) for dom in doms for items in values(ask("get_display_list", dom_id=dom), "items"))
                    if letters >= LEAST:
                        return letters, ""
                    error = ""
                except (OSError, ValueError, KeyError, http.client.HTTPException) as problem:
                    error = f"{type(problem).__name__}: {problem}"
                time.sleep(0.3)
            return letters, error
        finally:
            editing_scenes.RUNNING.end(going)
