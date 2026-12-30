"""The scenes of scripts/ci/editing/scenes.txt for the texts of scripts/ci/editing/programs.txt: read here, run by app_scenes.py. Standard library only."""

import http.client
import json
import os
import pathlib
import re
import signal
import socket
import subprocess
import sys
import threading
import time
import urllib.request

sys.path.append(str(pathlib.Path(__file__).resolve().parents[1]))
import debug_key  # noqa: E402

FOLDER = pathlib.Path(__file__).resolve().parent / "editing"
KINDS = {"p": "p#{id}", "h1": "h1#{id}", "bullet": "#{id}.__azul-rte-bullet", "number": "#{id}.__azul-rte-numbered"}
BOLD = ".__azul-rte-bold"
# A button is pressed at its icon, as a person finds it: the glyph of the icon font. `icon NAME` in programs.txt names one of these.
ICONS = {
    "format_bold": "\ue238", "format_list_bulleted": "\ue241", "undo": "\ue166", "redo": "\ue15a", "looks_one": "\ue400", "title": "\ue264",
    "content_cut": "\ue14e", "content_paste": "\ue14f",
    "more_horiz": "\ue5d3", "text_fields": "\ue165", "edit": "\ue3c9",
}
BUTTONS = {
    "Bold": "icon format_bold", "Bullets": "icon format_list_bulleted", "Undo": "icon undo", "Redo": "icon redo", "Heading 1": "icon looks_one",
    "Cut": "icon content_cut", "Paste": "icon content_paste",
}
HANDS = ("start", "other", "back", "away", "here")
FIRST = "{first}"


def blocks(text, wide):
    """[(the words between the bars of `== a | b | ...`, its lines)]"""
    found = []
    for number, line in enumerate(text.splitlines(), 1):
        if line.startswith("== "):
            head = [part.strip() for part in line[3:].split("|")]
            if len(head) != wide:
                sys.exit(f"editing: line {number} has {len(head)} parts, not {wide}: {line}")
            found.append((head, []))
        elif line.strip() and not line.startswith("#"):
            if not found:
                sys.exit(f"editing: line {number} stands before the first ==: {line}")
            found[-1][1].append(line)
    return found


def words(text):
    return {word.strip() for word in text.split(",")}


class Scene:
    def __init__(self, head, steps):
        self.name, kinds, self.holds = head
        self.kinds, self.steps = words(kinds), steps
        typed = next((step[5:] for step in steps if step.startswith("type ")), "")
        self.first = typed.strip('"')


class Text:
    """A text of a program: where it is, how a person gets there, what its buttons are called."""

    def __init__(self, head, lines):
        self.name, self.program, self.crate, self.args, self.environment, kinds = head
        self.kinds = words(kinds)
        self.id, self.line, self.window, self.before, self.buttons, self.without = "", 0, "", "", {}, {}
        self.hands = {"away": ["click #__azbar_input"]}
        for line in lines:
            hand, _, steps = line.partition(":")
            if hand in HANDS:
                self.hands[hand] = [step.strip() for step in steps.split(";")]
            elif line.startswith("text "):
                self.id = line[5:].strip()
            elif line.startswith("first "):
                self.line = int(line[6:])
            elif line.startswith("before "):
                self.before = line[7:].strip()
            elif line.startswith("window "):
                self.window = line[7:].strip()
            elif line.startswith("not "):
                self.without[hand[4:].strip()] = steps.strip()
            elif re.match(r"[^:=]+ = \S", line):
                button, _, name = line.partition(" = ")
                self.buttons[button.strip()] = name.strip()
            else:
                sys.exit(f"editing: {self.name}: `{line}` is no line of a text")
        if not self.id or not self.hands.get("start"):
            sys.exit(f"editing: {self.name} needs `text` and `start:`")

    @property
    def row(self):
        """As a line of app_scenes.txt."""
        return f"{self.program} | {self.crate} | editing/{self.name} | {self.args} | {self.environment} | -"

    def fits(self, scene):
        """Whether the scene can be there; a phone's text has the scenes of a text and those of a phone."""
        if scene.name in self.without or not self.kinds & scene.kinds:
            return False
        return all(self.buttons.get(step[6:]) != "-" for step in scene.steps if step.startswith("press "))


def frames(n=1):
    return [{"op": "wait_frame"}] * n


SETTLE = [*frames(2), {"op": "wait_settled", "timeout_ms": 3000}, *frames()]


def key(named):
    """`ctrl` is the command key of the system. All of them are let go: a key held on would make the next click another one."""
    *held, key = named.split("+")
    modifiers = {"primary" if name == "ctrl" else name: True for name in held}
    return [{"op": "key_down", "key": key, **({"modifiers": modifiers} if modifiers else {})}, {"op": "key_up", "key": key}]


def click(where):
    how, _, rest = where.partition(" ")
    if how == "icon" and rest not in ICONS:
        sys.exit(f"editing: the icon `{rest}` is not in ICONS")
    if how in ("text", "icon"):
        target = {"text": ICONS[rest] if how == "icon" else rest}
    else:
        target = {"selector": where}
    return [*SETTLE, {"op": "click", **target}, *SETTLE]


def one(step, text, scene):
    """The runner's steps for one step of a scene."""
    word, _, rest = step.partition(" ")
    plain = "text" not in text.kinds
    line = lambda n: text.id if plain else f"{text.id}-{text.line + int(n)}"  # noqa: E731
    if word == "type":
        rest = rest[1:-1] if len(rest) > 1 and rest[0] == rest[-1] == '"' else rest
        return [{"op": "text_input", "text": letter} for letter in rest]
    if word == "key":
        named, _, times = rest.partition(" x")
        return (key(named) + frames()) * int(times) + SETTLE if times else key(named)
    if word == "press":
        named = text.buttons.get(rest) or BUTTONS.get(rest) or sys.exit(f"editing: no button is called {rest}")
        return [made for part in named.split(";") for made in click(part.strip())]
    if word == "click":
        return click(rest.replace(FIRST, scene.first))
    if word in HANDS and not rest:
        if word not in text.hands:
            sys.exit(f"editing: {text.name} has no `{word}:`, which {scene.name} needs; or `not {scene.name}: WHY`")
        return [made for part in text.hands[word] for made in one(part, text, scene)] + SETTLE
    if word == "write":
        shown, _, commits = rest.partition(" > ")
        return [{"op": "ime_composition_update", "text": shown}, *frames(), {"op": "ime_composition_commit", "text": commits}]
    if word == "paste":
        return [{"op": "paste", "text": rest}]
    if word == "into":
        return [{"op": "scroll_into_view", "selector": rest, "block": "center", "behavior": "instant"}, *SETTLE]
    if word == "wait":
        return [{"op": "wait", "ms": int(rest), "real": True}]
    if step.startswith("two carets "):
        a, b = (part.strip() for part in rest.partition(" ")[2].split(","))
        return [*click(f"#{line(b)}"), *key("End"), *frames(), {"op": "add_cursor", "node_id": f"#{line(a)}", "cursor": 3}, *SETTLE]
    if word == "settle":
        return SETTLE
    if word == "keyboard":
        return [{"op": "set_keyboard_inset", "height": int(rest)}, *SETTLE]
    if step.startswith("above keyboard "):
        return [{"op": "assert_above_keyboard", "selector": f"#{line(step.split()[2])}"}]
    if step == "caret at end":
        return [{"op": "assert_caret", "at_end": True}]
    if step == "bold":
        return [{"op": "assert_exists", "selector": BOLD}]
    if step == "not bold":
        return [{"op": "assert_not_exists", "selector": BOLD}]
    if step == "empty":
        return [{"op": "assert_text", "selector": f"#{line(0)}", "expected": ""}]
    if word == "all":
        first = text.id if plain else f"{text.id}-0"
        alone = [] if plain or (step == "all undone" and text.before) else [{"op": "assert_not_exists", "selector": f"#{text.id}-1"}]
        return [{"op": "assert_text", "selector": f"#{first}", "expected": text.before if step == "all undone" else rest}, *alone]
    lines = re.fullmatch(r"line (\d+) (\w+): (.*)", step)
    if not lines or (lines[2] != "any" and lines[2] not in KINDS):
        sys.exit(f"editing: `{step}` is no step")
    is_kind = [] if plain or lines[2] == "any" else [{"op": "assert_exists", "selector": KINDS[lines[2]].replace("{id}", line(lines[1]))}]
    return [{"op": "assert_text", "selector": f"#{line(lines[1])}", "expected": lines[3]}, *is_kind]


def tests(text, scene):
    """The scenario file; a test with `window` goes to the window whose id begins so."""
    look = [{"op": "set_system_language", "locale": "en-US"}, *frames()]
    if "phone" in text.kinds:
        look += [{"op": "set_display_preset", "preset": "pixel8"}, {"op": "resize", "width": 412, "height": 915}]
    else:
        look += [{"op": "resize", "width": 1920, "height": 1000}]
    look += [{"op": "set_mode", "mode": "light"}, *SETTLE, {"op": "wait", "ms": 400, "real": True}, *SETTLE]
    begin = look + one("start", text, scene)
    then = [made for step in scene.steps for made in one(step, text, scene)]
    picture = [*SETTLE, {"op": "print", "text": f"SHOT {text.name}: {scene.holds}"}, {"op": "take_screenshot"}]
    if text.window:
        then = [*SETTLE, *one("here", text, scene), *then]
        return [{"name": f"{scene.name}_start", "steps": begin}, {"name": scene.name, "window": text.window, "steps": then + picture}]
    return [{"name": scene.name, "steps": begin + then + picture}]


def known_reds(folder=FOLDER):
    """{`TEXT/SCENE`: (what the failed step says, what is seen)}: what is red today. A red that is not here or that fails in another way fails
    the run, and so does one here that is green: the list only shrinks. `sometimes` before the words: it comes and goes, and green is no news."""
    lines = (folder / "known_red.txt").read_text(encoding="utf-8").splitlines()
    parts = [[part.strip() for part in line.split("|")] for line in lines if line.strip() and not line.startswith("#")]
    for wrong in (part for part in parts if len(part) != 3 or not all(part)):
        sys.exit(f"editing: known_red.txt: `{' | '.join(wrong)}` is not `TEXT/SCENE | what the step says | what is seen`")
    return {case: (says, why) for case, says, why in parts}


SOMETIMES = "sometimes "


def is_known(known, case, steps):
    """Whether a red is the one of the list: a step failed, and with those words. A crash, a hang, a missing program never is."""
    if case not in known or len(steps) != 1 or not re.match(r"step \d+: ", steps[0]):
        return False
    says, step = known[case][0].removeprefix(SOMETIMES), steps[0].rstrip()
    # `expected one, got` is the empty text, not any text
    return step.endswith(says) if says.endswith("got") else says in step


def all_cases(folder=FOLDER):
    """[(text, scene, the scenario file's tests)]"""
    scenes = [Scene(*block) for block in blocks((folder / "scenes.txt").read_text(encoding="utf-8"), 3)]
    texts = [Text(*block) for block in blocks((folder / "programs.txt").read_text(encoding="utf-8"), 6)]
    for text in texts:
        for name in text.without:
            if name not in {scene.name for scene in scenes}:
                sys.exit(f"editing: {text.name}: there is no scene {name}")
    return [(text, scene, tests(text, scene)) for text in texts for scene in scenes if text.fits(scene)]


def table(cases, words_of):
    """What a person reads: a line a scene, a column a text. words_of: `TEXT/SCENE` -> ok, known or RED."""
    columns = list(dict.fromkeys(text.name for text, _, _ in cases))
    scenes = list(dict.fromkeys(scene.name for _, scene, _ in cases))
    rows = [["", *columns], *([scene, *(words_of.get(f"{text}/{scene}", "-") for text in columns)] for scene in scenes)]
    wide = [max(len(row[n]) for row in rows) for n in range(len(columns) + 1)]
    return "\n".join("  ".join(cell.ljust(width) for cell, width in zip(row, wide)).rstrip() for row in rows)


class Running:
    """The programs that wait for the debug server: they do not end by themselves, and no two have one port."""

    def __init__(self):
        self.lock, self.ports, self.going = threading.Lock(), set(), set()

    def port(self):
        with self.lock:
            while True:
                with socket.socket() as free:
                    free.bind(("127.0.0.1", 0))
                    port = free.getsockname()[1]
                if port not in self.ports:
                    self.ports.add(port)
                    return port

    def start(self, *args, **more):
        with self.lock:
            going = subprocess.Popen(*args, start_new_session=True, **more)
            self.going.add(going)
        return going

    def end(self, going):
        with self.lock:
            self.going.discard(going)
            if going.poll() is None:
                try:
                    os.killpg(going.pid, signal.SIGKILL)
                except OSError:
                    pass
        going.wait()

    def end_all(self, *_):
        for going in list(self.going):
            self.end(going)


RUNNING = Running()


def over_the_debug_server(command, environment, here, file, tests, limit):
    """A scenario file runs in the app's first window alone: here each test goes to the window it names, and the log reads as the runner's own."""
    port = RUNNING.port()
    environment = {name: value for name, value in environment.items() if name != "AZ_E2E"} | debug_key.env(port)
    going = RUNNING.start(command, cwd=here, env=environment, stdin=subprocess.DEVNULL, stdout=file, stderr=subprocess.STDOUT)
    end = time.monotonic() + limit

    def ask(op, **more):
        # without `timeout_secs` the server itself gives up after 30 s
        body = json.dumps({"op": op, "timeout_secs": int(max(1, end - time.monotonic())), **more}).encode()
        request = urllib.request.Request(f"http://127.0.0.1:{port}/", data=body, method="POST")
        with debug_key.urlopen(request, timeout=max(1, end - time.monotonic())) as answer:
            return json.loads(answer.read().decode("utf-8") or "{}")

    def window(prefix):
        while time.monotonic() < end and going.poll() is None:
            try:
                ids = re.findall(r'"window_id": ?"([^"]*)"', json.dumps(ask("list_windows")))
                if found := [one for one in ids if one.startswith(prefix)]:
                    return found[-1] if prefix else found[0]
            except (OSError, ValueError):
                pass
            time.sleep(0.1)
        raise TimeoutError(f"no window `{prefix}`")

    passed = failed = 0
    said = []
    try:
        for test in tests:
            to = window(test.get("window", ""))
            answer = ask("run_e2e_tests", window_id=to, frozen_clock=True, tests=[{name: value for name, value in test.items() if name != "window"}])
            steps = results(answer)
            wrong = [f"  step {step['step_index']}: {step['op']} -> FAILED: {step.get('error')}" for step in steps if step["status"] == "fail"]
            if not steps:
                wrong = [f"error: no steps in the answer: {json.dumps(answer)[:300]}"]
            said += [f"test {test['name']} ... {'FAILED' if wrong else 'ok'}", *wrong]
            passed, failed = (passed, failed + 1) if wrong else (passed + 1, failed)
            if wrong:
                break
    except (OSError, ValueError, KeyError, http.client.HTTPException) as error:
        failed += 1
        said.append(f"error: {type(error).__name__}: {error}")
    finally:
        RUNNING.end(going)
    said.append(f"test result: {'FAILED' if failed else 'ok'}. {passed} passed; {failed} failed")
    return 1 if failed else 0, "\n" + "\n".join(said) + "\n"


def results(answer):
    """The steps of a run's answer, wherever its envelope puts them."""
    if isinstance(answer, dict):
        if isinstance(answer.get("steps"), list) and "step_count" in answer:
            return answer["steps"]
        answer = list(answer.values())
    return [step for part in answer for step in results(part)] if isinstance(answer, list) else []
