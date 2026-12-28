#!/usr/bin/env python3
"""tools_age.py: which programs and libraries of the tool store are old. It says it and stops nothing.

  tools_age.py [--days 90] [--score 7.0] [--only NAME[,NAME]] [--json] [--strict]

It reads the sources of tools.json (the release of each tool and of each library that is built into it) and tools-age.json, which says what an address
cannot: where a project keeps its releases, which line of versions we follow, its name in the database of advisories (NVD), and which advisory a patch of
ours mends or does not concern the version that we have. For each version it asks two things:
  BEHIND     a newer version of the same line has been out for more than --days
  ADVISORY   NVD names an advisory with --score or more for this version, and no patch of the row mends it
  LINE ENDS  the makers do not mend this line of versions any more
  UNKNOWN    a question had no answer, or a tool has no address to ask: this is no "all right"
It does not see an advisory that NVD has not tied to a version yet (weeks can pass), nor what a project mends without an advisory: for a program that talks to
strangers, look into its git too.
Both sites are public; nothing of ours goes there but the names and versions. NVD answers five questions in 30 seconds, so a whole run takes about fifteen
minutes. Exit codes: 0 it ran to its end, whatever it found (with --strict: 1 when it found something); 2 wrong use, or a file that cannot be read.
"""
import argparse
import datetime
import http.client
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
NVD = "https://services.nvd.nist.gov/rest/json/"
PAUSE = 6.5  # NVD answers five questions in 30 seconds
NUMBERS = r"\d+(?:[._]\d+)*"


def order(version):
    return [int(n) for n in re.findall(r"\d+", version)]


def sources(tool):
    """(address, version or None) of each release that the row is built from."""
    out = [(tool["base"]["repo"], tool["base"].get("ref"))] if "base" in tool else []
    out += [(tool[k]["url"], None) for k in ("source", "archive") if isinstance(tool.get(k), dict) and "url" in tool[k]]
    out += [(url, None) for dep in tool.get("deps", []) for key, url in dep.items() if key == "url" or key.endswith("_url")]
    publisher = tool.get("publisher", {})
    return out + ([(publisher["source_url"], publisher.get("upstream_version"))] if publisher.get("source_url") else [])


def project_of(url, version, projects):
    """What tools-age.json says about this address, or what a release of GitHub or GNU says by itself: {name, version, git and tag, or listing}, or None."""
    for project in projects:
        found = re.search(project["url"], url) if "url" in project else None
        if found:
            groups = [g for g in found.groups() if g is not None]
            return {**project, "version": ".".join(str(int(g)) if len(groups) > 1 else g for g in groups).replace("_", ".") or version}
    if found := re.match(r"https://(?:codeload\.)?github\.com/([^/]+/[^/]+?)(?:\.git)?(?:/(?:releases/download|archive/refs/tags|tar\.gz/refs/tags)/([^/]+?)(?:\.tar\.gz)?(?:/.*)?)?$", url):
        tag = found[2] or version or ""
        number = re.search(NUMBERS + "$", tag)
        if number:
            known = next((p for p in projects if p["name"] == found[1]), {})
            return {"name": found[1], "git": f"https://github.com/{found[1]}", "tag": re.escape(tag[: number.start()]) + f"({NUMBERS})", **known, "version": number[0].replace("_", ".")}
    if found := re.match(rf"(https://ftp\.gnu\.org/gnu/([^/]+)/)\2-({NUMBERS})\.tar", url):
        known = next((p for p in projects if p["name"] == found[2]), {})
        return {"name": found[2], "listing": found[1], "cpe": f"gnu:{found[2]}", **known, "version": found[3]}
    return None


def collect(tools, table):
    """({(project, version): {project, tools}}, [what nobody can ask for], [what is left out, and why])."""
    found, unknown, left_out = {}, [], []
    for tool in tools:
        name = tool["name"]
        if tool["get"] == "no":
            continue  # it is not in the store
        if name in table["not_asked"] or isinstance(tool.get("sysroot"), dict):
            left_out.append(f"{name} ({table['not_asked'].get(name, 'the C library of our fork')})")
            continue
        projects = [{**next(p for p in table["projects"] if p["name"] == own["project"]), **own} for own in table["tools"].get(name, [])]
        asked_for = name in table["tools"]
        for url, version in [] if asked_for else sources(tool):
            project = project_of(url, version, table["projects"])
            asked_for = asked_for or project is not None
            if project is None:
                unknown.append(f"{name}: tools-age.json has no project for {url}")
            elif project.get("old_on_purpose"):
                left_out.append(f"{project['name']} ({project['old_on_purpose']})")
            else:
                projects.append(project)
        if not asked_for and not any(u.startswith(f"{name}: ") for u in unknown):
            unknown.append(f"{name}: no source with a version in its row, and tools-age.json does not name it")
        for project in projects:
            found.setdefault((project["name"], project["version"]), {**project, "tools": []})["tools"].append(name)
    return found, unknown, left_out


def ask(url, body=None):
    """The text at an address; three tries. An answer that breaks off is no answer."""
    for attempt in range(3):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, body, {"User-Agent": "tool-check/1", **({"Content-Type": "application/json"} if body else {})}), timeout=60) as answer:
                return answer.read().decode("utf-8", "replace")
        except (OSError, http.client.HTTPException) as why:
            if attempt == 2:
                raise OSError(f"{type(why).__name__}: {why}") from why
            time.sleep(8)


def git(*args):
    """No login of this machine goes to a site that has lost a repository and asks for one."""
    env = {**os.environ, "GIT_TERMINAL_PROMPT": "0", "GIT_ASKPASS": "true", "SSH_ASKPASS": "true"}
    return subprocess.run(["git", "-c", "credential.helper=", *args], capture_output=True, text=True, timeout=180, check=True, env=env).stdout


def day_of_tag(address, tag):
    with tempfile.TemporaryDirectory() as folder:
        git("init", "-q", "--bare", folder)
        git("-C", folder, "fetch", "-q", "--depth=1", "--filter=tree:0", address, f"refs/tags/{tag}")
        return git("-C", folder, "log", "-1", "--format=%cs", "FETCH_HEAD").strip()


def releases(project):
    """{version: its day, or how to ask for it}: all that the makers show."""
    if "listing" in project:
        rows = re.findall(rf">{re.escape(project['name'])}-({NUMBERS})\.tar\.[a-z0-9]+<.*?(\d{{4}}-\d\d-\d\d)", ask(project["listing"]))
        return {version: lambda day=day: day for version, day in rows}
    if "registry" in project:
        query = json.dumps({"query": "query($name:String!){getPackage(name:$name){versions{version createdAt}}}", "variables": {"name": project["registry"]}})
        rows = json.loads(ask("https://registry.wasmer.io/graphql", query.encode()))["data"]["getPackage"]["versions"]
        return {row["version"]: lambda day=row["createdAt"][:10]: day for row in rows if re.fullmatch(NUMBERS, row["version"])}
    out = {}
    for tag in re.findall(r"refs/tags/(.+)$", git("ls-remote", "--tags", "--refs", project["git"]), re.M):
        number = re.fullmatch(project["tag"], tag)
        if number:
            out[".".join(g for g in number.groups() if g).replace("_", ".")] = lambda tag=tag: day_of_tag(project["git"], tag)
    return out


def newer(project):
    """[(version, date)] of the releases after ours in the line that we follow: the first of them and the newest, with the days they came out."""
    ours, line = project["version"], project.get("line", "")
    in_line = lambda v: not line or re.match(re.escape(line) + r"(\.|$)", v)
    if not in_line(ours):
        raise ValueError(f"it is not of the line {line} that tools-age.json follows")
    shown = releases(project)
    if not any(in_line(v) for v in shown):
        raise ValueError("no release was found where tools-age.json looks for them")
    # a list that stopped, or tags in a new form: what it shows says nothing about what came after ours
    if "no_release" not in project and not any(order(v) == order(ours) for v in shown):
        raise ValueError("the releases that are shown there do not have ours")
    # 696 is no version after 0.700
    after = sorted((v for v in shown if in_line(v) and order(v) > order(ours) and (len(order(v)) > 1 or len(order(ours)) == 1)), key=order)
    return [(v, shown[v]()) for v in dict.fromkeys(after[:1] + after[-1:])]


def advisories(project, least):
    """[(score, id)] of the advisories that NVD names for this version, the worst first; None is one without a score yet. No list: NVD does not know the program."""
    vendor, product = project["cpe"].split(":")
    # NVD has 9.9p1 as 9.9 and p1, but 7.1.2-37 of ImageMagick is one number there: asked for as 7.1.2, it has the holes of every release before
    version, _, update = (project["version"], "", "") if project.get("cpe_whole") else project["version"].partition("-")
    asked = f"cpe:2.3:a:{vendor}:{product}:{project.get('cpe_version', version)}:{update or '*'}:*:*:*:*:*:*"
    rows = json.loads(ask(NVD + "cves/2.0?" + urllib.parse.urlencode({"cpeName": asked, "resultsPerPage": 500}) + "&isVulnerable"))["vulnerabilities"]
    if not rows:
        time.sleep(PAUSE)
        known = ask(NVD + "cpes/2.0?" + urllib.parse.urlencode({"cpeMatchString": f"cpe:2.3:a:{vendor}:{product}", "resultsPerPage": 1}))
        return [] if json.loads(known)["totalResults"] else None
    out = []
    for row in rows:
        scores = [m["cvssData"]["baseScore"] for kind in row["cve"].get("metrics", {}).values() for m in kind if "baseScore" in m.get("cvssData", {})]
        if not scores or max(scores) >= least:
            out.append((max(scores, default=None), row["cve"]["id"]))
    return sorted(out, key=lambda one: (one[0] is None, -(one[0] or 0), one[1]))


def mended(tools, table):
    """{(tool, advisory)} whose patch is in the row today: an entry whose patch is gone counts for nothing. And {(project, version, advisory)} of
    those that NVD names for a version that has the mend already."""
    patches = {t["name"]: {p["file"].rsplit("/", 1)[-1] for p in t.get("patches", []) + t.get("build_patches", [])} for t in tools}
    in_release = {(e["project"], e["version"], e["id"]) for e in table["in_release"]}
    return {(e["tool"], e["id"]) for e in table["mended"] if e["patch"] in patches.get(e["tool"], ())} | in_release


def judge(project, fixed, today, days, least):
    """The lines about one version."""
    who = f"{project['name']} {project['version']} ({', '.join(sorted(set(project['tools'])))})"
    lines = []
    try:
        after = newer(project)
        if after and (today - datetime.date.fromisoformat(after[0][1])).days > days:
            lines.append(("BEHIND", f"{who}: {after[0][0]} is out since {after[0][1]}, the newest is {after[-1][0]} of {after[-1][1]}"))
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError) as why:
        lines.append(("UNKNOWN", f"{who}: whether there is a newer release: {why}"))
    if project.get("line_ends") and today > datetime.date.fromisoformat(project["line_ends"]):
        lines.append(("LINE ENDS", f"{who}: the line {project.get('line')} ended on {project['line_ends']}"))
    if "cpe" not in project:
        return lines + [("NO NAME", project["name"])]
    try:
        ours = lambda i: (project["name"], project["version"], i) in fixed or all((t, i) in fixed for t in project["tools"])
        said = advisories(project, least)
        open_ones = [(score, i) for score, i in said or [] if not ours(i)]
        if said is None:
            lines.append(("NO NAME", project["name"]))
        if open_ones:
            worst = ", ".join(f"{i} ({'no score yet' if score is None else score})" for score, i in open_ones[:4])
            lines.append(("ADVISORY", f"{who}: {len(open_ones)} of {least} or more or without a score, the first are {worst}"))
    except (OSError, ValueError, KeyError) as why:
        lines.append(("UNKNOWN", f"{who}: whether it has advisories: {why}"))
    time.sleep(PAUSE)
    return lines


def main(argv=None):
    parser = argparse.ArgumentParser(description="Which programs of the tool store are old.")
    parser.add_argument("--days", type=int, default=90)
    parser.add_argument("--score", type=float, default=7.0)
    parser.add_argument("--only", default="", help="names of tools, with commas")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--strict", action="store_true", help="exit 1 when something was found")
    args = parser.parse_args(argv)
    try:
        tools = json.loads((HERE / "tools.json").read_text())["tools"]
        table = json.loads((HERE / "tools-age.json").read_text())
        only = set(filter(None, args.only.split(",")))
        if only - {t["name"] for t in tools}:
            raise ValueError(f"no such tool: {', '.join(sorted(only - {t['name'] for t in tools}))}")
        found, unknown, left_out = collect([t for t in tools if not only or t["name"] in only], table)
    except (OSError, ValueError, KeyError, StopIteration) as why:
        print(f"tools_age: {type(why).__name__}: {why}", file=sys.stderr)
        return 2
    lines = [("UNKNOWN", line) for line in unknown]
    fixed, today = mended(tools, table), datetime.date.today()
    for project in (found[key] for key in sorted(found)):
        lines += judge(project, fixed, today, args.days, args.score)
    no_end = sorted({f"{p['name']} {p['line']}" for p in found.values() if "line" in p and "line_ends" not in p})
    if args.json:
        print(json.dumps({"asked": len(found), "lines": [{"kind": kind, "text": text} for kind, text in lines], "lines_without_an_end": no_end, "not_asked": sorted(set(left_out))}, indent=1))
    else:
        for kind in ("ADVISORY", "LINE ENDS", "BEHIND", "UNKNOWN"):
            for text in (t for k, t in lines if k == kind):
                print(f"{kind:9} {text}")
        said = sum(kind != "NO NAME" for kind, _ in lines)
        names = lambda one: ", ".join(sorted(set(one))) or "none"
        print(f"{len(found)} versions asked for, {said} lines")
        print(f"NVD has no name for: {names(text for kind, text in lines if kind == 'NO NAME')}")
        print(f"followed in one line whose end nobody has entered: {names(no_end)}")
        print(f"not asked: {names(left_out)}")
        print("not seen: an advisory that NVD has not tied to a version yet")
    return 1 if args.strict and any(kind != "NO NAME" for kind, _ in lines) else 0


if __name__ == "__main__":
    sys.exit(main())
