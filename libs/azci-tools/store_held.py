#!/usr/bin/env python3
"""store_held.py: store-held.json, the record of what was uploaded and which build it came from.

  store_held.py add --job JOB --host HOST --commit SHA LIST INGEST_JSON [STORE_HELD]
      Puts the objects of LIST (upload.py --dry-run --list, made from the built files) into STORE_HELD. Each tool gets "build": the job, its host, the
      commit it was built from, the sha256 of its ingest.json and the sha256 that ingest.json gives the file. A tool that INGEST_JSON does not name
      as passed is refused.
  store_held.py leave-out LIST_TEXT
      Takes the lines of the tools of tools-gone.json out of LIST_TEXT, and no others, and says the count and the digest of the text that is left.
      A line with another digest than the one named there is refused.
  store_held.py prove LIST_TEXT [--previous LIST_TEXT] [--held STORE_HELD] [--key FILE]
      Refuses the text of a tools list that names a tool nobody can trace. A tool or module of the previous list with the same digest is good (the
      newest file of tools-list/ by default; the release key has to have signed it, FILE.sig beside it). Any other needs a row in STORE_HELD with that
      digest, and a tool also needs its build. The index of the store proves nothing here: it says what is there, not where it came from. The
      variables of a tool, which azci fills with secrets, have to be the ones of tools.json. A digest of tools-withdrawn.json is refused in every
      case, unless its line is the one that says it is withdrawn. A tool of the previous list may be missing only when tools-gone.json names it with this
      digest or tools-withdrawn.json does, and the line that tools-gone.json gives in its place has to be there.
      A tool has one build for a guest on the list, besides the lines that say they are withdrawn.
Exit codes: 0 good, 1 refused, 2 usage or an unreadable file.
"""
import argparse
import hashlib
import json
import pathlib
import re
import sys

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import check_tools_list_signed as lists  # noqa: E402
import release_check  # noqa: E402

BUILD_KEYS = {"job", "host", "commit", "ingest_sha256", "file_sha256"}


def totals(objects):
    """(plain bytes, stored bytes) of the objects, each digest once, as upload.py --dry-run counts them."""
    once = {o["digest"]: o for o in objects}.values()
    return sum(o["size"] for o in once), sum(o["stored"] for o in once)


def add(held, listed, ingest_bytes, job, host, commit):
    """held with the objects of listed in it, or a ValueError."""
    if not re.fullmatch(r"[A-Za-z0-9_-]{1,64}", job) or not re.fullmatch(r"[A-Za-z0-9._-]{1,64}", host):
        raise ValueError("a job and a host are letters, digits, - and _")
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise ValueError(f"{commit!r} is not a commit of 40 hex digits")
    built = [t for t in json.loads(ingest_bytes)["tools"] if t["ok"]]
    ingest = hashlib.sha256(ingest_bytes).hexdigest()
    new = []
    for o in listed["objects"]:
        if o["key"][0] == "tools":
            name, version, target = o["key"][1:4]
            # the engine says 7.6.0 of itself and has a version for its patches in the store (7.6.0-p23); a tool that is built again from the same
            # source has its revision there (9.12-r3)
            own = {version, re.sub(r"-p[0-9]+$" if name == "wasmer" else r"-r[0-9]+$", "", version)}
            named = [t for t in built if t["name"] == name and t["version"] in own]
            # one ingest.json can have the engine for several kinds of machine
            tool = next((t for t in named if t.get("target") == target), None) or (named[0] if len(named) == 1 else None)
            if tool is None:
                raise ValueError(f"{o['key'][1]} {o['key'][2]}: ingest.json does not say that it was built and passed its smoke test")
            if tool["size"] != o["size"]:
                raise ValueError(f"{o['key'][1]} {o['key'][2]}: ingest.json is of another build, its file has {tool['size']} bytes and the uploaded one {o['size']}")
            o = {**o, "build": {"job": job, "host": host, "commit": commit, "ingest_sha256": ingest, "file_sha256": tool["sha256"]}}
        new.append(o)
    keys = {tuple(o["key"]) for o in new}
    objects = sorted(new + [o for o in held["objects"] if tuple(o["key"]) not in keys], key=lambda o: o["key"])
    plain, stored = totals(objects)
    return {**held, "objects": objects, "plain_bytes": plain, "stored_bytes": stored}


def withdrawn_digests(file=HERE / "tools-withdrawn.json"):
    """{digest: reason} of the tools that are not to come back."""
    return {entry["digest"]: entry["reason"] for entry in json.loads(file.read_text())["withdrawn"]}


def declared_variables(file=HERE / "tools.json"):
    """{tool: the variables it may read} as this repository says it."""
    return {t["name"]: set(t.get("env", [])) for t in json.loads(file.read_text())["tools"]}


def untraced(text, previous, held, denied=None, declared=None):
    """One line for each tool or module of the list text that neither the previous list nor a build in held accounts for, and for each tool that
    asks for other variables than tools.json says (a tool that is no row there may ask for none)."""
    _, tools, modules = lists.parse_tools_list(text)
    _, old_tools, old_modules = lists.parse_tools_list(previous)
    rows = {tuple(o["key"]): o for o in held["objects"]}
    problems = []
    for key, names in sorted(lists.tool_variables(text).items()):
        if names != (declared or {}).get(key[0], set()) and not key[2].startswith(lists.WITHDRAWN):
            problems.append(f"{' '.join(key)}: the list gives it the variables {sorted(names)}, tools.json says {sorted((declared or {}).get(key[0], set()))}")
    for key, digest in sorted(tools.items()):
        if digest in (denied or {}):
            if not key[2].startswith(lists.WITHDRAWN):
                problems.append(f"{' '.join(key)}: withdrawn, not to be signed again: {denied[digest]}")
            del tools[key]
    for kind, now, before in (("tools", tools, old_tools), ("artifacts", modules, old_modules)):
        for key, digest in sorted(now.items()):
            if before.get(key) == digest:
                continue
            row, name = rows.get((kind, *key)), " ".join(key)
            if row is None:
                problems.append(f"{name}: no row in store-held.json, it is known from the index of the store only")
            elif row["digest"] != digest:
                problems.append(f"{name}: the list has {digest[:23]}..., store-held.json has {row['digest'][:23]}...")
            elif kind == "tools" and not (isinstance(row.get("build"), dict) and BUILD_KEYS <= set(row["build"]) and all(row["build"].values())):
                problems.append(f"{name}: store-held.json does not say which build made it")
    return problems


def leave_out(text, gone):
    """The text without the lines of the tools in gone, or a ValueError."""
    kept = []
    for line in text.splitlines(keepends=True):
        entry = gone.get(tuple(line.split()[1:4])) if line.startswith("tool ") else None
        if entry is None:
            kept.append(line)
        elif entry["digest"] != line.split()[4]:
            raise ValueError(f"{' '.join(line.split()[1:4])}: the list has {line.split()[4][:23]}..., tools-gone.json names {entry['digest'][:23]}...")
    return "".join(kept)


def lost(text, previous, gone, denied):
    """One line for each tool of the previous list that this text does not have and that no record names, for each tool that is said to be gone and
    is still there, and for each whose place nothing takes."""
    _, tools, _ = lists.parse_tools_list(text)
    _, before, _ = lists.parse_tools_list(previous)
    problems = []
    for key, digest in sorted(before.items()):
        if key[2].startswith(lists.WITHDRAWN) and digest not in denied:
            problems.append(f"{' '.join(key)}: the last signed list says it is withdrawn, and tools-withdrawn.json does not name it any more")
        if key in tools or key[2].startswith(lists.WITHDRAWN) or digest in denied or (key in gone and gone[key]["digest"] == digest):
            continue
        problems.append(f"{' '.join(key)}: the last signed list has it, this one does not, and tools-gone.json does not name it with this digest")
    for key, entry in sorted(gone.items()):
        if key in tools:
            problems.append(f"{' '.join(key)}: tools-gone.json says it is gone, and it is on the list")
        if tuple(entry["instead"].split()) not in tools:
            problems.append(f"{' '.join(key)}: it is gone, and {entry['instead']}, which takes its place, is not on the list")
    return problems


def doubled(text):
    """One line for each tool with more than one build for a guest: azci copies every build of a name that the list has, and a machine gets the
    old one too. A line that says it is withdrawn does not count."""
    _, tools, _ = lists.parse_tools_list(text)
    builds = {}
    for name, version, target in sorted(tools):
        if target.startswith("wasm32-wasix"):
            builds.setdefault(name, []).append(f"{version} {target}")
    return [f"{name}: {' and '.join(found)} are on the list, the old one belongs into tools-gone.json" for name, found in builds.items() if len(found) > 1]


def main(argv=None):
    parser = argparse.ArgumentParser(description="The record of the uploaded tools and their builds.")
    verbs = parser.add_subparsers(dest="verb", required=True)
    one = verbs.add_parser("add")
    for flag in ("--job", "--host", "--commit"):
        one.add_argument(flag, required=True)
    one.add_argument("list", type=pathlib.Path)
    one.add_argument("ingest", type=pathlib.Path)
    one.add_argument("held", type=pathlib.Path, nargs="?", default=HERE / "store-held.json")
    two = verbs.add_parser("prove")
    two.add_argument("text", type=pathlib.Path)
    two.add_argument("--previous", type=pathlib.Path, default=None)
    two.add_argument("--held", type=pathlib.Path, default=HERE / "store-held.json")
    two.add_argument("--key", default=None, help="file with the release public key (default: the one of the live install script; its id is checked either way)")
    three = verbs.add_parser("leave-out")
    three.add_argument("text", type=pathlib.Path)
    args = parser.parse_args(argv)
    try:
        if args.verb == "leave-out":
            text = args.text.read_text()
            left = leave_out(text, lists.left_off())
            args.text.write_text(left)
            count = [sum(line.startswith("tool ") for line in t.splitlines()) for t in (text, left)]
            print(f"{args.text}: {count[0] - count[1]} lines of tools-gone.json left out, {count[1]} tool lines; sha384:{hashlib.sha384(left.encode()).hexdigest()}")
            return 0
        held = json.loads(args.held.read_text())
        if args.verb == "add":
            now = add(held, json.loads(args.list.read_text()), args.ingest.read_bytes(), args.job, args.host, args.commit)
            args.held.write_text(json.dumps(now, indent=1, sort_keys=True) + "\n")
            print(f"{args.held}: {len(now['objects'])} objects, {len(now['objects']) - len(held['objects'])} new")
            return 0
        previous = args.previous or lists.latest_local_list(HERE / "tools-list")
        release_check.verify(release_check.release_key(args.key), previous.read_bytes(), pathlib.Path(f"{previous}.sig").read_bytes())
        problems = untraced(args.text.read_text(), previous.read_text(), held, withdrawn_digests(), declared_variables())
        problems += lost(args.text.read_text(), previous.read_text(), lists.left_off(), withdrawn_digests())
        problems += doubled(args.text.read_text())
    except release_check.Refused as why:
        print(f"store_held: {previous} is not the last signed list: {why}", file=sys.stderr)
        return 1
    except (OSError, ValueError, KeyError, TypeError) as why:
        print(f"store_held: {type(why).__name__}: {why}", file=sys.stderr)
        return 1 if args.verb in ("add", "leave-out") and isinstance(why, ValueError) and not isinstance(why, json.JSONDecodeError) else 2
    if problems:
        print(f"store_held: {len(problems)} of the list cannot be traced to a build, are lost or stand there twice, so it is not to be signed:", *problems, sep="\n  ", file=sys.stderr)
        return 1
    print(f"every new tool and module of {args.text} is traced to a build, and no line is lost without a reason (against {previous.name})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
