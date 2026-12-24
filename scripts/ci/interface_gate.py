"""What the interface of every app says to a mouse, for app_scenes.py: what can be selected in it, and over what the pointer is a hand.

The runner of the scenes writes a line for each text a window shows, each node one can press and each block that is selected
(AZ_E2E_INTERFACE, layout/src/e2e/interface.rs). So every scene is a scene of this gate, and no scene says a word for it. Besides, frame/PROGRAM/desktop
and .../phone start every program of the list, press Ctrl+A and draw the mouse over the window. Red is

  frame      a program in which every word can be selected: its interface is no frame (libs/app-identity, `with_a_frame`)
  selected   a word of the frame that got selected all the same
  caption    a caption that can be selected: of a button, a tab, an entry of a menu. It stands inside of something that says `user-select: text`
  pointer    something that does something when it is pressed, and the pointer over it is the arrow
  off        something that is switched off, and the pointer over it is the hand

What is right as it is stands in scripts/ci/interface_right.txt, with the reason. A line there that fits nothing is red too, when all scenes ran.
OUT/interface/PROGRAM.txt lists all that was seen: what stands under `frame` there and is content wants a `user-select: text` in the app.
"""

import collections
import copy
import fnmatch
import json
import pathlib

import first_start

RIGHT = pathlib.Path(__file__).resolve().parent / "interface_right.txt"
FAULTS = {
    "selected": "is selected and belongs to the frame",
    "caption": "can be selected and is the caption of something one presses",
    "pointer": "can be pressed and the pointer over it is the arrow",
    "off": "is switched off and the pointer over it is the hand",
}
SHOWN = 25


def starts(table):
    """program -> how its frame scene is started: with its sample, and the size of the window decides its form."""
    found = {}
    for row in table:
        if row.program == "-" or row.how != "-":
            continue
        best = found.get(row.program)
        if best is None or ("--sample" in row.args.split()) >= ("--sample" in best.args.split()):
            found[row.program] = row
    for program, row in found.items():
        found[program] = copy.copy(row)
        found[program].environment = {name: value for name, value in row.environment.items() if not name.endswith("_FORM")}
    return found


def keys(key, **modifiers):
    return [{"op": "key_down", "key": key, "modifiers": modifiers}, {"op": "key_up", "key": key, "modifiers": modifiers}, {"op": "wait_frame"}]


def drag(*places):
    (x, y), *rest = places
    steps = [{"op": "mouse_down", "x": x, "y": y}]
    for to_x, to_y in rest:
        steps += [{"op": "mouse_move", "x": to_x, "y": to_y}, {"op": "wait_frame"}]
    return [*steps, {"op": "mouse_up", "x": places[-1][0], "y": places[-1][1]}, {"op": "wait_frame"}]


def frame_scene(form):
    """Ctrl+A in a window nobody has touched, the mouse drawn over it from the left and from the top, and Ctrl+A again."""
    width, height = (first_start.FORMS[form][0][side] for side in ("width", "height"))
    steps = [
        *first_start.FORMS[form], *first_start.SETTLED,
        *keys("a", ctrl=True),
        *drag((14, height // 2), (width // 2, height // 2 + 40), (width - 14, height - 30)),
        *drag((width // 2, 16), (width // 2 + 60, height // 2), (width - 30, height - 60)),
        *keys("a", ctrl=True),
    ]
    return [{"name": f"frame {form}", "steps": steps}]


def right(text):
    """[(program, fault, words, place, why)] of the lines `program | fault | words | place | why`; `*` stands for anything."""
    rows = []
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        parts = [part.strip() for part in line.split("|", 4)]
        if len(parts) != 5 or parts[1] not in FAULTS or not all(parts):
            raise SystemExit(f"interface_right.txt: line {number} is not `program | {' or '.join(FAULTS)} | words | place | why`: {line}")
        rows.append(tuple(parts))
    return rows


def fault_of(line):
    if line["is"] == "pressable":
        return "pointer" if line["pointer"] == "default" else None
    if line["is"] == "switched_off":
        return "off" if line["pointer"] == "hand" else None
    if line["is"] == "text":
        return "caption" if line["can_be_selected"] == "on_a_control" else None
    return "selected" if line["can_be_selected"] == "no" else None


class Seen:
    """What all scenes of one program saw."""

    def __init__(self):
        self.faults = collections.OrderedDict()  # (fault, words, place) -> the scene that saw it first
        self.words = {"no": collections.OrderedDict(), "yes": collections.OrderedDict()}
        self.used = set()

    def add(self, scene, text, program, rows):
        for line in map(json.loads, filter(None, text.splitlines())):
            words, place, fault = line["words"], line["at"], fault_of(line)
            if line["is"] == "text":
                self.words["no" if line["can_be_selected"] == "no" else "yes"].setdefault((words, place), scene)
            if not fault:
                continue
            fits = [row for row in rows if fnmatch.fnmatchcase(program, row[0]) and row[1] == fault
                    and fnmatch.fnmatchcase(words, row[2]) and fnmatch.fnmatchcase(place, row[3])]
            self.used.update(fits)
            if not fits:
                self.faults.setdefault((fault, words, place), scene)

    def why(self):
        """The faults in words, those of one place together."""
        said = []
        if self.words["yes"] and not self.words["no"]:
            said.append("frame: every word of it can be selected (libs/app-identity, with_a_frame)")
        places = collections.OrderedDict()
        for (fault, words, place), scene in self.faults.items():
            places.setdefault((fault, place), []).append((words, scene))
        for (fault, place), found in sorted(places.items(), key=lambda item: item[0]):
            more = f" and {len(found) - 1} more like it" if len(found) > 1 else ""
            said.append(f"{fault}: {found[0][0]!r}{more} {FAULTS[fault]}: {place} ({found[0][1]})")
        return said

    def table(self):
        parts = [("faults", self.why())]
        parts += [(title, [f"{words}   [{place}]   {scene}" for (words, place), scene in self.words[can].items()])
                  for title, can in (("frame", "no"), ("content", "yes"))]
        return "\n".join(line for title, lines in parts for line in (f"== {title}: {len(lines)}", *lines, ""))


def verdicts(files, out, every_scene):
    """[(label, word, passed, failed, why)]: one for each program; `files` are (program, scene, the file of its lines)."""
    rows = right(RIGHT.read_text(encoding="utf-8"))
    programs = collections.OrderedDict()
    for program, scene, file in files:
        if file.is_file():
            programs.setdefault(program, Seen()).add(scene, file.read_text(encoding="utf-8"), program, rows)
    found = []
    for program, seen in programs.items():
        (out / f"{program}.txt").write_text(seen.table(), encoding="utf-8")
        why = seen.why()
        more = [f"and {len(why) - SHOWN} more: {out / (program + '.txt')}"] if len(why) > SHOWN else []
        found.append((f"interface/{program}", "RED" if why else "ok", int(not why), len(why), why[:SHOWN] + more))
    used = set().union(*(seen.used for seen in programs.values())) if programs else set()
    old = [row for row in rows if row not in used]
    if every_scene and old:
        found.append(("interface/right", "RED", 0, len(old), [f"fits nothing any more, take it out: {' | '.join(row)}" for row in old]))
    return found
