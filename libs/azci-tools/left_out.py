#!/usr/bin/env python3
"""left_out.py: what our own recipes switch off, compared with what the rows of tools.json say about it.

  left_out.py              every fault, one line each; exit 1 when there is one
  left_out.py show NAME    what the tool NAME leaves out and why, as a person reads it
  left_out.py switches     every switch of every recipe with the place where it stands

Why: a program of the store that lacks something reports it in its own words. `git send-email` ends with "git: 'send-email' is not a git command", and a reader
takes that for a limit of WebAssembly, although our recipe says NO_PERL=1. So each switch in a recipe is named in its row, with a reason that this script can test:

  "left_out": [{"what": "git send-email, git add -p of old scripts: all commands in Perl",   what a user misses, in plain words
                "setting": ["NO_PERL=1"],                                                     the switches as they stand in the recipe (more forms: below)
                "kind": "Time",                                                               one of Kind, below
                "since": "2026-12-22",                                                        the day of the decision, or of the last look at it
                "waits_for": "row:perl"}]                                                     what ends the reason; null when it does not end by itself

A setting is a switch, any other piece of text of the recipe, a file of the row's patches ("ninja/patches/0001-wasi-no-getloadavg.patch"), "get: no" for a program that
the store does not have, or "not given: --with-libxml" for an option that would add something and is not used. Each is looked up: an entry whose switch is out goes too.

`waits_for` has one of three forms, and each is looked up:
  file-locks.patch    a patch of the engine (wasmer-bugs/) or of the C library (wasix-libc/patches/). It is there once the row wasmer, or the newest row wasix-sysroot-*, names it.
  case:NAME           a case of regress/cases that is known to fail (`known_gap`). It is there once the case has no known_gap any more.
  row:NAME[@VERSION]  a program of the store, from that version on.
When it is there, the reason is over and the check is red until the switch is out. A rebuild takes time, so the entry may then carry
  "out_by": {"day": "2027-01-10", "who": "ENGINE"}
and the check is red from that day on. Optional everywhere: "why", one sentence; RealLimit must have it.

A recipe that several rows use (curl-wasix/build.sh makes the library in git too) is explained once, in the row that it belongs to.
A recipe without a row (mariadb-wasix, stalwart) has the same list in a file left_out.json beside it. Switches that only shape the build, such as
--disable-dependency-tracking, stand once for all recipes in build-only-switches.json, each with its reason.
"""
import datetime
import enum
import json
import pathlib
import re
import sys
import typing

try:
    import tomllib
except ModuleNotFoundError:  # Python 3.10: the same parser under its older name
    import tomli as tomllib

HERE = pathlib.Path(__file__).resolve().parent
NOT_TRIED_DAYS = 14
OUT_BY_DAYS = 31


class Kind(enum.Enum):
    """Why something is left out."""

    REAL_LIMIT = "RealLimit"  # it cannot work in the engine, whatever we build: machine code made at run time, a window without a screen
    SIZE = "Size"  # it works, and would make the download larger for something few people use
    TIME = "Time"  # it works, and costs a build that nobody has made yet
    ENGINE_GAP = "EngineGap"  # our engine or our C library lacks something today
    NOT_TRIED = "NotTried"  # nobody has looked; may stand for 14 days


class Reason(enum.Enum):
    """What `waits_for` says today."""

    STAYS = "stays"  # it waits for nothing that can come
    OPEN = "open"  # what it waits for is not there yet
    OVER = "over"  # it is there: the switch goes out
    UNREADABLE = "unreadable"  # it names something that does not exist


# ---- the switches of a recipe -------------------------------------------------------------------------------------------------------------------------------

NAME = r"[A-Za-z][A-Za-z0-9_]*"
VALUE = r"(?:\"[^\"]*\"|[^\s\"')]+)"
ANYWHERE = re.compile(
    r"(?<![\w$./-])(?:"
    r"--no-default-features"
    r"|--(?:disable|without)-[A-Za-z0-9+_][A-Za-z0-9+_.-]*"
    r"|--(?:with|enable)-[A-Za-z0-9+_-]+=no\b"
    r"|--with-out-ext=" + VALUE +
    r"|(?:-D)?" + NAME + r"=(?:OFF|FALSE|no|n/a)(?![\w/])"
    r"|(?:-D)?(?:NO|OMIT|WITHOUT|DISABLE)_[A-Z0-9_]+=" + VALUE +
    r"|-D(?:NO|OMIT|WITHOUT|DISABLE)_[A-Z0-9_]+"
    r"|(?:-D)?[A-Z][A-Z0-9_]*_(?:ONLY|OMIT|DISABLE|NO)_[A-Z0-9_]+=" + VALUE +
    r"|-D[A-Z][A-Z0-9_]*_(?:ONLY|OMIT|DISABLE|NO)_[A-Z0-9_]+"
    r"|(?:-D)?[A-Z][A-Z0-9_]*TARGETS[A-Z0-9_]*=" + VALUE + r")"
)
TOML_OFF = re.compile(r"^\s*([a-z][a-z-]* = (?:false|\[\])|targets = \"[^\"]+\")\s*$")
CONFIGURE = re.compile(r"configure|OFF_SSL=\(", re.I)
CONFIGURE_ONLY = re.compile(r"(?<![\w$./-])(?:no-[a-z][a-z0-9-]*|--no-[a-z][a-z0-9-]*)(?![\w=])")
LOOP = re.compile(r"for (\w+) in ([^;$]+); do (.*)")
OWN = re.compile(r"(?:-D)?AZCI_|AZCI_")
ARM = re.compile(r"^([A-Za-z0-9_*|-]+)\)")
VARIABLE = re.compile(r"=\$\{?(\w+)\}?$")
CALL = re.compile(r"\$(?:\{?AZCI_TOOLS(?:_DIR)?\}?|\{?HERE\}?)/([\w./-]+\.sh)\"?((?:[ \t]+[A-Za-z0-9_.-]+)*)")


def without_comment(line):
    """The line without a comment at its end. A # inside quotes, or in the middle of a word, is no comment."""
    for m in re.finditer(r"(?:^|\s)#", line):
        before = line[: m.start()]
        if before.count('"') % 2 == 0 and before.count("'") % 2 == 0:
            return before
    return line


def logical_lines(text):
    """(number, line) of a shell script: no comments, and a line that ends in a backslash joined with the next one."""
    out, held, start = [], "", 0
    for number, line in enumerate(text.splitlines(), 1):
        line = without_comment(line)
        start = start if held else number
        if line.endswith("\\"):
            held += line[:-1] + " "
            continue
        out.append((start, held + line))
        held = ""
    return out + ([(start, held)] if held else [])


def switches_of_line(line):
    """The switches of one line, in order. A loop that writes one switch for each name counts once for each name."""
    loop = LOOP.search(line)
    if loop and f"${loop[1]}" in loop[3]:
        head, tail = line[: loop.start()], ""
        body = [re.sub(r"\$" + loop[1] + r"\b", one, loop[3]) for one in loop[2].split()]
        return [s for part in [head, *body, tail] for s in switches_of_line(part)]
    found = [m.group(0).strip('"') for m in ANYWHERE.finditer(line)]
    found += [m.group(1) for m in [TOML_OFF.match(line)] if m]
    found += CONFIGURE_ONLY.findall(line) if CONFIGURE.search(line) else []
    return [s for s in found if not OWN.match(s)]


def arms(text):
    """The names of the arms of the outermost `case`: `tar)`, `grep)`."""
    return {name for line in text.splitlines() for m in [ARM.match(line)] if m for name in m[1].split("|")}


class Found(typing.NamedTuple):
    """One switch where it stands. `own` is false in a script that another script of the row starts (git-wasix starts curl-wasix/build.sh)."""

    switch: str
    place: str
    own: bool


def switches_of_script(path, words, folder=HERE, seen=None, own=True):
    """The switches of a script that is started with these words, and of the scripts that it starts itself. In a script with one arm for each program
    (gnu-wasix/build.sh tar) only the arm counts that the words name; an arm that no word names belongs to another caller."""
    seen = set() if seen is None else seen
    key = (path, tuple(words))
    if key in seen or not path.is_file():
        return []
    seen.add(key)
    text, out, arm = path.read_text(encoding="utf-8"), [], None
    known = arms(text)
    named = known & set(words)
    for number, line in logical_lines(text):
        m = ARM.match(line)
        if m and set(m[1].split("|")) <= known:
            arm = set(m[1].split("|"))
        if line.startswith("esac"):
            arm = None
        if arm is not None and named and not arm & named:
            continue
        for s in switches_of_line(line):
            behind = VARIABLE.search(s)
            value = re.search(rf"^{behind[1]}=\"?([^\"\n]*)\"?$", text, re.M) if behind else None
            out.append(Found(s[: behind.start() + 1] + value[1] if value else s, f"{path.relative_to(folder)}:{number}", own))
        for called in CALL.finditer(line):
            base = folder if "AZCI_TOOLS" in called[0] else path.parent
            target = (base / called[1]).resolve()
            if target != path and folder in target.parents:
                out += switches_of_script(target, called[2].split(), folder, seen, own=False)
    return out


def lines_of_row(row):
    """The lines that a row builds with, as text: `build`, the script of a perl tree, the arguments of cargo and the flags of Go."""
    build = row.get("build", [])
    lines = [build] if isinstance(build, str) else list(build)
    lines += [f'bash "$AZCI_TOOLS_DIR/{row["perl_tree"]["build"]}"'] if "perl_tree" in row else []
    return lines + [" ".join(row.get("cargo", {}).get("args", [])), " ".join(row.get("go", {}).get("flags", []))]


def switches_of_row(row, folder=HERE):
    """The switches of everything that a row builds with, those of the scripts that its lines start too."""
    out, seen = [], set()
    by_script = {}
    for line in lines_of_row(row):
        out += [Found(s, "tools.json", True) for s in switches_of_line(line)]
        for called in CALL.finditer(line):
            by_script.setdefault(called[1], []).extend(called[2].split())
    for script, words in by_script.items():
        out += switches_of_script((folder / script).resolve(), words, folder.resolve(), seen)
    return out


# ---- what a reason waits for --------------------------------------------------------------------------------------------------------------------------------


class Store:
    """What the engine, the C library, the cases and the rows of this commit have."""

    def __init__(self, tools, folder=HERE):
        self.rows = {t["name"]: t for t in tools["tools"]}
        lines = [t for t in tools["tools"] if t["name"].startswith("wasix-sysroot-")]
        newest = max(lines, key=lambda t: number_of(t["name"]), default={})
        named = [*self.rows.get("wasmer", {}).get("patches", []), *newest.get("patches", [])]
        self.there = {pathlib.PurePosixPath(p["file"]).name for p in named}
        self.known = self.there | {p.name for sub in ("wasmer-bugs", "wasix-libc/patches") for p in (folder / sub).rglob("*.patch")}
        self.cases = folder / "regress" / "cases"

    def look(self, waits_for):
        """(Reason, a sentence) for one waits_for."""
        if waits_for is None:
            return Reason.STAYS, ""
        if waits_for.endswith(".patch"):
            if waits_for in self.there:
                return Reason.OVER, f"{waits_for} is in the engine or in the C library"
            return (Reason.OPEN, "") if waits_for in self.known else (Reason.UNREADABLE, f"there is no patch {waits_for} below wasmer-bugs or wasix-libc/patches")
        what, _, name = waits_for.partition(":")
        if what == "case":
            file = self.cases / name / "case.toml"
            if not re.fullmatch(r"[\w.-]+", name) or not file.is_file():
                return Reason.UNREADABLE, f"there is no case {name} below regress/cases"
            gap = tomllib.loads(file.read_text(encoding="utf-8")).get("known_gap")
            return (Reason.OPEN, "") if gap else (Reason.OVER, f"the case {name} passes: it has no known_gap")
        if what == "row":
            name, _, version = name.partition("@")
            row = self.rows.get(name)
            if row is None and not version:
                return Reason.UNREADABLE, f"tools.json has no row {name}"
            here = row is not None and row["get"] != "no" and (not version or number_of(row["version"]) >= number_of(version))
            return (Reason.OVER, f"the store has {name} {row['version']}") if here else (Reason.OPEN, "")
        return Reason.UNREADABLE, f"waits_for is a file name that ends in .patch, case:NAME, row:NAME[@VERSION] or null, not {waits_for!r}"


def number_of(text):
    return [int(n) for n in re.findall(r"\d+", text)]


# ---- the comparison -----------------------------------------------------------------------------------------------------------------------------------------


def day_of(text):
    try:
        return datetime.date.fromisoformat(text) if isinstance(text, str) else None
    except ValueError:
        return None


def faults_of_entry(entry, store, today):
    """What is wrong with one entry of left_out by itself."""
    must, may = {"what", "setting", "kind", "since", "waits_for"}, {"why", "out_by"}
    if not isinstance(entry, dict) or not must <= set(entry) <= must | may:
        return [f"an entry has {', '.join(sorted(must))} and may have {', '.join(sorted(may))}: {str(entry)[:120]}"]
    out, label = [], repr(entry["what"])
    if not isinstance(entry["what"], str) or len(entry["what"]) < 8:
        out.append(f"{label}: `what` says in plain words what a user misses")
    if not isinstance(entry["setting"], list) or not entry["setting"] or not all(isinstance(s, str) and s for s in entry["setting"]):
        out.append(f"{label}: `setting` is a list of switches as they stand in the recipe")
    kind = next((k for k in Kind if k.value == entry["kind"]), None)
    if kind is None:
        return out + [f"{label}: kind is one of {', '.join(k.value for k in Kind)}, not {entry['kind']!r}"]
    since = day_of(entry["since"])
    if since is None or since > today:
        return out + [f"{label}: since is a day that has been, as 2026-12-22, not {entry['since']!r}"]
    match kind:
        case Kind.REAL_LIMIT:
            if not entry.get("why"):
                out.append(f"{label}: a RealLimit says in `why` what cannot work")
            if entry["waits_for"] is not None:
                out.append(f"{label}: a RealLimit waits for nothing; with waits_for it is an EngineGap")
        case Kind.ENGINE_GAP:
            if entry["waits_for"] is None:
                out.append(f"{label}: an EngineGap names the patch or the case that ends it (waits_for)")
        case Kind.NOT_TRIED:
            if (today - since).days > NOT_TRIED_DAYS:
                out.append(f"{label}: not tried since {since}, more than {NOT_TRIED_DAYS} days: try it, or say why it stays out")
        case Kind.SIZE | Kind.TIME:
            pass
    reason, sentence = store.look(entry["waits_for"])
    out_by = entry.get("out_by")
    match reason:
        case Reason.UNREADABLE:
            out.append(f"{label}: {sentence}")
        case Reason.OVER:
            day = day_of(out_by.get("day")) if isinstance(out_by, dict) and set(out_by) == {"day", "who"} and out_by["who"] else None
            if day is None:
                out.append(f"{label}: the reason is over, {sentence}. Take {' '.join(entry['setting'])} out of the recipe and this entry with it, or say who does it by when (out_by: day, who)")
            elif day < today:
                out.append(f"{label}: the reason is over, {sentence}, and {out_by['who']} was to take {' '.join(entry['setting'])} out by {day}")
            elif (day - today).days > OUT_BY_DAYS:
                out.append(f"{label}: out_by is at most {OUT_BY_DAYS} days ahead, not {day}")
        case Reason.OPEN | Reason.STAYS:
            if out_by is not None:
                out.append(f"{label}: out_by belongs to a reason that is over; what this waits for is not there yet")
    return out


class Recipe(typing.NamedTuple):
    """A row, or a recipe without a row, with everything that is compared."""

    label: str
    row: dict
    found: list
    entries: list
    patches: set
    text: str

    def named(self):
        return {s for e in self.entries if isinstance(e, dict) and isinstance(e.get("setting"), list) for s in e["setting"] if isinstance(s, str)}


def compare(recipe, elsewhere, build_only, store, today):
    """The faults of one recipe. elsewhere: {place: the switches there that some row names}, for the scripts that several rows use."""
    out = [fault for entry in recipe.entries for fault in faults_of_entry(entry, store, today)]
    named, places = recipe.named(), {}
    for one in recipe.found:
        places.setdefault(one.switch, []).append(one)
    for switch, where in places.items():
        for one in where:
            folder = one.place.split("/")[0]
            harmless = any(o["switch"] == switch and folder in o.get("in", [folder]) for o in build_only)
            if switch not in named and not harmless and (one.own or switch not in elsewhere.get(one.place, ())):
                out.append(f"{switch} ({one.place}) is in no entry of left_out: say what a user misses by it, or name it in build-only-switches.json")
                break
    for setting in sorted(named):
        option = setting.removeprefix("not given: ")
        if option != setting:
            if option in recipe.text:
                out.append(f"left_out says that {option} is not given, and the recipe has it: the entry goes")
        elif setting != "get: no" and setting not in places and setting not in recipe.patches and setting not in recipe.text:
            out.append(f"left_out names {setting}, and neither the recipe nor the row's patches have it: the switch is out, so the entry goes too")
    whole = [e for e in recipe.entries if isinstance(e, dict) and e.get("setting") == ["get: no"]]
    if (recipe.row.get("get") == "no") != (len(whole) == 1):
        out.append('a row with get no, and only such a row, has one entry of left_out with the setting "get: no": the program as a whole')
    return [f"{recipe.label}: {fault}" for fault in out]


def recipes(tools, folder=HERE):
    """Every row, every row.json that is prepared beside its recipe, and every recipe with no row at all."""
    rows = [(f"tools.json {t['name']}", t) for t in tools["tools"]]
    rows += [(str(f.relative_to(folder)), json.loads(f.read_text(encoding="utf-8"))) for f in sorted(folder.glob("*/row.json"))]
    used = set()
    for label, t in rows:
        found = switches_of_row(t, folder)
        scripts = {called[1] for line in lines_of_row(t) for called in CALL.finditer(line)} | {f.place.split(":")[0] for f in found if "/" in f.place}
        used |= scripts
        text = "\n".join([*lines_of_row(t), *((folder / s).read_text(encoding="utf-8") for s in sorted(scripts) if (folder / s).is_file())])
        patches = {p["file"].removeprefix("libs/azci-tools/") for key in ("patches", "build_patches", "crate_patches", "module_patches") for p in t.get(key, [])}
        yield Recipe(label, t, found, t.get("left_out", []), patches, text)
    for script in sorted(folder.glob("*/build*.sh")):
        name, own = str(script.relative_to(folder)), script.parent / "left_out.json"
        found = switches_of_script(script, [], folder)
        if name not in used and (found or own.is_file()):
            entries = json.loads(own.read_text(encoding="utf-8"))["left_out"] if own.is_file() else []
            yield Recipe(name, {}, found, entries, set(), script.read_text(encoding="utf-8"))


def check(tools, folder=HERE, today=None):
    """Every fault of this commit, and how many switches and entries were compared."""
    today = today or datetime.date.today()
    store, every, out = Store(tools, folder), list(recipes(tools, folder)), []
    build_only = json.loads((folder / "build-only-switches.json").read_text(encoding="utf-8"))["switches"]
    elsewhere = {}
    for recipe in every:
        named = recipe.named()
        for one in recipe.found:
            if one.switch in named:
                elsewhere.setdefault(one.place, set()).add(one.switch)
    for recipe in every:
        out += compare(recipe, elsewhere, build_only, store, today)
    met = {(one.switch, one.place.split("/")[0]) for recipe in every for one in recipe.found}
    for one in build_only:
        if not {"switch", "why"} <= set(one) <= {"switch", "why", "in"} or not one["why"]:
            out.append(f"build-only-switches.json: an entry has switch, why and may have in (folders): {one}")
            continue
        for folder_name in one.get("in", [None]):
            if not any(switch == one["switch"] and folder_name in (None, where) for switch, where in met):
                out.append(f"build-only-switches.json: {one['switch']} is not in the recipes of {folder_name or 'any folder'} any more")
    return out, sum(len({f.switch for f in r.found}) for r in every), sum(len(r.entries) for r in every)


def shown(row):
    """The lines that `azci tools show NAME` can print as they are."""
    words = {Kind.REAL_LIMIT: "cannot work in the engine", Kind.SIZE: "left out for its size", Kind.TIME: "not built yet", Kind.ENGINE_GAP: "our engine lacks something for it",
             Kind.NOT_TRIED: "not tried yet"}
    for e in row.get("left_out", []):
        waits = f", waits for {e['waits_for']}" if e["waits_for"] else ""
        yield f"{e['what']}: {words[Kind(e['kind'])]} ({' '.join(e['setting'])}, since {e['since']}{waits})" + (f". {e['why']}" if e.get("why") else "")


def main(args):
    tools = json.loads((HERE / "tools.json").read_text(encoding="utf-8"))
    match args:
        case []:
            faults, count, listed = check(tools)
            for fault in faults:
                print("FAIL", fault)
            print(f"left_out.py: {count} switches of recipes and {listed} entries of left_out compared, {len(faults)} faults")
            return 1 if faults else 0
        case ["show", name]:
            row = next((t for t in tools["tools"] if t["name"] == name), None)
            if row is None:
                print(f"left_out.py: tools.json has no row {name}", file=sys.stderr)
                return 2
            print("\n".join(shown(row)) or f"{name}: its row names no part that is left out")
            return 0
        case ["switches"]:
            for recipe in recipes(tools):
                for one in recipe.found:
                    print(f"{recipe.label}\t{one.switch}\t{one.place}")
            return 0
        case _:
            print(__doc__, file=sys.stderr)
            return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
