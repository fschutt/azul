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
Both sites are public; nothing of ours goes there but the names and versions. NVD answers five questions in 30 seconds, so a whole run takes about ten
minutes. Exit codes: 0 it ran to its end, whatever it found (with --strict: 1 when it found something); 2 wrong use, or a file that cannot be read.
"""
import argparse
import datetime
import json
import pathlib
import re
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
NVD = "https://services.nvd.nist.gov/rest/json/cves/2.0?"
NUMBERS = r"\d+(?:[._]\d+)*"


def order(version):
    return [int(n) for n in re.findall(r"\d+", version)]


def sources(tool):
    """(address, version or None) of each release that the row is built from."""
    out = [(tool["base"]["repo"], tool["base"].get("ref"))] if "base" in tool else []
    out += [(tool[k]["url"], None) for k in ("source", "archive") if isinstance(tool.get(k), dict) and "url" in tool[k]]
    out += [(dep["url"], None) for dep in tool.get("deps", [])]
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
    """({(project, version): {project, tools}}, [what nobody can ask for])."""
    found, unknown = {}, []
    for tool in tools:
        name = tool["name"]
        if tool["get"] == "no" or name in table["not_asked"] or isinstance(tool.get("sysroot"), dict):
            continue
        projects = [{**next(p for p in table["projects"] if p["name"] == own["project"]), "version": own["version"]} for own in table["tools"].get(name, [])]
        asked_for = name in table["tools"]
        for url, version in [] if asked_for else sources(tool):
            project = project_of(url, version, table["projects"])
            asked_for = asked_for or project is not None
            if project is None:
                unknown.append(f"{name}: tools-age.json has no project for {url}")
            elif not project.get("old_on_purpose"):
                projects.append(project)
        if not asked_for and not any(u.startswith(f"{name}: ") for u in unknown):
            unknown.append(f"{name}: no source with a version in its row, and tools-age.json does not name it")
        for project in projects:
            found.setdefault((project["name"], project["version"]), {**project, "tools": []})["tools"].append(name)
    return found, unknown


def ask(url):
    """The text at an address; three tries."""
    for attempt in range(3):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": "tool-check/1"}), timeout=60) as answer:
                return answer.read().decode("utf-8", "replace")
        except OSError:
            if attempt == 2:
                raise
            time.sleep(8)


def newer(project):
    """[(version, date)] of the releases after ours in the line that we follow: the first of them and the newest, with the days they came out."""
    follow = lambda v: order(v) > order(project["version"]) and re.match(re.escape(project.get("line", "")) + r"(\.|$)" if project.get("line") else "", v)
    if "listing" in project:
        rows = re.findall(rf">{re.escape(project['name'])}-({NUMBERS})\.tar\.[a-z0-9]+<.*?(\d{{4}}-\d\d-\d\d)", ask(project["listing"]))
        dates = {v: d for v, d in rows if follow(v)}
        chosen = sorted(dates, key=order)
        return [(v, dates[v]) for v in dict.fromkeys(chosen[:1] + chosen[-1:])]
    run = lambda *a: subprocess.run(["git", *a], capture_output=True, text=True, timeout=180, check=True).stdout
    tags = {}
    for tag in re.findall(r"refs/tags/(.+)$", run("ls-remote", "--tags", "--refs", project["git"]), re.M):
        number = re.fullmatch(project["tag"], tag)
        if number:
            version = ".".join(g for g in number.groups() if g).replace("_", ".")
            if follow(version) and (len(order(version)) > 1 or len(order(project["version"])) == 1):  # 696 is no version after 0.700
                tags[version] = tag
    chosen, out = sorted(tags, key=order), []
    for version in dict.fromkeys(chosen[:1] + chosen[-1:]):
        with tempfile.TemporaryDirectory() as folder:
            run("init", "-q", "--bare", folder)
            run("-C", folder, "fetch", "-q", "--depth=1", "--filter=tree:0", project["git"], f"refs/tags/{tags[version]}")
            out.append((version, run("-C", folder, "log", "-1", "--format=%cs", "FETCH_HEAD").strip()))
    return out


def advisories(project, least):
    """[(score, id)] of the advisories that NVD names for this version, the worst first."""
    vendor, product = project["cpe"].split(":")
    version, _, update = project["version"].partition("-")
    asked = f"cpe:2.3:a:{vendor}:{product}:{project.get('cpe_version', version)}:{update or '*'}:*:*:*:*:*:*"
    out = []
    for row in json.loads(ask(NVD + urllib.parse.urlencode({"cpeName": asked, "resultsPerPage": 500}) + "&isVulnerable"))["vulnerabilities"]:
        metrics = row["cve"].get("metrics", {})
        score = max((m.get("cvssData", {}).get("baseScore", 0) for kind in metrics.values() for m in kind), default=0)
        if score >= least:
            out.append((score, row["cve"]["id"]))
    return sorted(out, reverse=True)


def mended(tools, table):
    """{(tool, advisory)} whose patch is in the row today: an entry whose patch is gone counts for nothing. And {(project, version, advisory)} of
    those that NVD names for a version that has the mend already."""
    patches = {t["name"]: {p["file"].rsplit("/", 1)[-1] for p in t.get("patches", [])} for t in tools}
    in_release = {(e["project"], e["version"], e["id"]) for e in table["in_release"]}
    return {(e["tool"], e["id"]) for e in table["mended"] if e["patch"] in patches.get(e["tool"], ())} | in_release


def judge(project, fixed, today, days, least, pause):
    """The lines about one version."""
    who = f"{project['name']} {project['version']} ({', '.join(sorted(set(project['tools'])))})"
    lines = []
    try:
        after = newer(project)
        if after and (today - datetime.date.fromisoformat(after[0][1])).days > days:
            lines.append(("BEHIND", f"{who}: {after[0][0]} is out since {after[0][1]}, the newest is {after[-1][0]} of {after[-1][1]}"))
    except (OSError, subprocess.SubprocessError, ValueError) as why:
        lines.append(("UNKNOWN", f"{who}: its releases could not be read: {type(why).__name__}"))
    if project.get("line_ends") and today > datetime.date.fromisoformat(project["line_ends"]):
        lines.append(("LINE ENDS", f"{who}: the line {project.get('line')} ended on {project['line_ends']}"))
    if "cpe" not in project:
        return lines
    try:
        ours = lambda i: (project["name"], project["version"], i) in fixed or all((t, i) in fixed for t in project["tools"])
        open_ones = [(s, i) for s, i in advisories(project, least) if not ours(i)]
        if open_ones:
            lines.append(("ADVISORY", f"{who}: {len(open_ones)} of {least} or more, the worst are {', '.join(f'{i} ({s})' for s, i in open_ones[:4])}"))
    except (OSError, ValueError, KeyError) as why:
        lines.append(("UNKNOWN", f"{who}: NVD did not answer: {type(why).__name__}"))
    time.sleep(pause)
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
        found, unknown = collect([t for t in tools if not only or t["name"] in only], table)
    except (OSError, ValueError, KeyError, StopIteration) as why:
        print(f"tools_age: {type(why).__name__}: {why}", file=sys.stderr)
        return 2
    lines = [("UNKNOWN", line) for line in unknown]
    fixed, today = mended(tools, table), datetime.date.today()
    for project in (found[key] for key in sorted(found)):
        lines += judge(project, fixed, today, args.days, args.score, 6.5)
    if args.json:
        print(json.dumps([{"kind": kind, "text": text} for kind, text in lines], indent=1))
    else:
        for kind in ("ADVISORY", "LINE ENDS", "BEHIND", "UNKNOWN"):
            for text in (t for k, t in lines if k == kind):
                print(f"{kind:9} {text}")
        no_name = sorted({p["name"] for p in found.values() if "cpe" not in p})
        print(f"{len(found)} versions asked for, {len(lines)} lines; without a name in NVD, so not asked there: {', '.join(no_name) or 'none'}")
    return 1 if args.strict and lines else 0


if __name__ == "__main__":
    sys.exit(main())
