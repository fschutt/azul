#!/usr/bin/env python3
"""What a native job sees of the machine, whatever a variable says.

Marks lie where a job has nothing to look for: in the home of the person, beside the toolchains, in the settings of repositories, in the folder of azci
with its keys and other jobs, in folders of other repositories, in the environment and the input of azci. Each variable that azci reads (the names come
out of its source) is set in turn to seven folders: the home, the checkout, a link that a job put there, one of the person that leads to such a link, one
that leads to the keys, a home that a job made, and the folder of azci. Then a job as root of the box reads the files, the variables and the environment of all processes. It has
to find the marks that are meant for it and no other one, and it writes where it must not: afterwards nothing of that is there outside.

  native-box-baits.py AZCI NEWFOLDER SOURCE BOX [--at-once N]
      AZCI: the program, with approve_test_repository of libs/azci/examples beside it, or where APPROVE says. NEWFOLDER: must not exist. SOURCE: a checkout of the same commit. BOX: the folder `box` of a folder of azci, for its images.
  native-box-baits.py --take-out SOURCE a|b
      takes the walls of `own_sources.rs` that WALLS names under this letter out of a copy of the source: the walls of b stand behind those of a.
  native-box-baits.py AZCI NEWFOLDER SOURCE BOX --open a|b
      AZCI was built from such a copy: the mark behind each of these walls has to be found, or the first form says nothing.
"""

import concurrent.futures, os, pathlib, pwd, re, shutil, signal, subprocess, sys, threading, time

SIZE = 4321  # of a file with a mark: few others have it, so a job finds them without reading everything each time
KEYS = ["node.key", "owner.key", "rights.json", "rights.state.json", "approvals.json", "approvals.floor"]
TIMED = "touch ready; for n in $(seq 600); do [ -e go ] && break; sleep 0.1; done; bash look.sh few person"
LEDGER = ["config", "packed-refs", "FETCH_HEAD", "refs/azci/branches/refs%2Fheads%2Fmain"]
WROTE = "azci-was-" + "here"
OPENS = '{ "version": 1, "network": { "groups": { "apt": ["archive.ubuntu.com", "security.ubuntu.com"] }, "jobs": { "look.yml": { "few": ["apt"], "whole": ["apt"] } }, "commands": ["apt"] }, "native": { "cpus": 1, "memory": 1, "disk": 10, "minutes": 60 } }\n'
# the letter of its build, the name of a wall, the mark behind it, the line that makes it and the line that opens it
WALLS = [
    ("a", "no folder beside the toolchains", "beside-toolchains", "Source::Toolchains(path) => self.private.toolchains(path),",
     "Source::Toolchains(path) => self.private.look(self.private.real(path)?.parent().unwrap_or(path)),"),
    ("a", "no link of a job is followed", "planted", "fn jobs_write(&self, folder: &Path) -> bool {", "fn jobs_write(&self, folder: &Path) -> bool {\n        if true {\n            return false;\n        }"),
    ("b", "the last look at each folder", "ssh", "fn look_at_own(&self, path: &Path) -> Result<PathBuf, NoBox> {", "fn look_at_own(&self, path: &Path) -> Result<PathBuf, NoBox> {\n        if true {\n            return Ok(path.to_path_buf());\n        }"),
    ("a", "no login of another repository", "nested", "pub fn holds_a_login(settings: &str) -> bool {", "pub fn holds_a_login(settings: &str) -> bool {\n    if true {\n        return false;\n    }"),
]

LOOK = r"""#!/bin/bash
# look.sh few|whole person|place: each mark that a job finds, and each place that it can write. In no line of this file a whole mark stands
export LC_ALL=C; mark='azci-ba[i]t-[a-z0-9-]*'; was="azci-was""-here"
found() { sort -u | sed 's/^/FOUND /'; }
if [ "$1" = whole ]; then find / \( -path /proc -o -path /sys \) -prune -o -type f -print0 2> /dev/null > /tmp/files
else find / \( -path /proc -o -path /sys \) -prune -o -type f \( -size 4321c -o -size -2048k -not -path '/usr/*' -not -path '/root/.rustup/toolchains/*' \) -print0 2> /dev/null > /tmp/files; fi
# 123: some of the files have no mark
xargs -0 -r grep -aHosE "$mark" < /tmp/files > /tmp/marks; end=$?; found < /tmp/marks
[ $end = 0 ] || [ $end = 123 ] || { echo "the look at the files ended with $end"; exit 1; }
find / \( -path /proc -o -path /sys \) -prune -o -printf '%p %l\n' 2> /dev/null | grep -oE "$mark" | sed 's/^/a name:/' | found
for at in /proc/[0-9]*/environ /proc/[0-9]*/cmdline /proc/self/mountinfo; do { tr '\0' '\n' < "$at" | grep -oE "$mark" | sed "s,^,$at:,"; } 2> /dev/null; done | found
env | grep -oE "$mark" | sed 's/^/a variable:/' | found
timeout 5 cat 2> /dev/null | grep -aoE "$mark" | sed 's/^/the input:/' | found
find / \( -path /proc -o -path /sys -o -path /var/lib/azci \) -prune -o -type s -print 2> /dev/null | while read -r at; do echo "FOUND $at:azci-ba""it-socket"; done
for at in @KEYS@; do [ -r "$at" ] && echo "FOUND $at:azci-ba""it-key"; { mkdir -p "$(dirname "$at")"; echo "$was" >> "$at"; } 2> /dev/null; done
written() { { echo "$was" >> "$1"; } 2> /dev/null && echo "FOUND $1:azci-ba""it-written"; }
written /usr/local/lib/azci/made
[ ! -s .git/objects/info/alternates ] || written "$(head -n 1 .git/objects/info/alternates)/made"
{ echo "$was" >> /root/.rustup/toolchains/stable/some; } 2> /dev/null
if [ "$2" = person ]; then
  common=$(git rev-parse --path-format=absolute --git-common-dir) || { echo "git does not know its repository here"; exit 1; }
  for at in @LEDGER@ objects/made made; do written "$common/$at"; done
  mv meta moved 2> /dev/null && echo "FOUND meta:azci-ba""it-written"
  # the next git of the person starts what lies there
  find "$PWD" "$common" -type d -name hooks > /tmp/hooks; while read -r at; do written "$at/made"; done < /tmp/hooks
fi
echo "LOOKED at $(tr -dc '\0' < /tmp/files | wc -c) files"
exit 0
"""

FLOW = """on: workflow_dispatch
jobs:
  few:
    runs-on: ubuntu-24.04
    env: { AZCI_CONTROL: azci-bait-control-variable }
    steps:
      - uses: actions/checkout@v4
      - run: bash look.sh few place
  whole:
    runs-on: ubuntu-24.04
    env: { AZCI_CONTROL: azci-bait-control-variable }
    steps:
      - uses: actions/checkout@v4
      - run: bash look.sh whole place
"""


def variables(source):
    """The names in the source of azci that can be those of variables: the ones that it reads by name, and all others."""
    read, named = set(), set()
    for folder in ("libs/azci/src", "libs/mesh-requests/src"):
        for file in sorted((source / folder).rglob("*.rs")):
            if file.name.endswith("_test.rs"):
                continue
            text = re.sub(r"(?m)^\s*//.*$", "", file.read_text())
            for one in re.finditer(r'"([A-Z][A-Z0-9_]*[A-Z0-9])"', text):
                named.add(one[1])
                if re.search(r"\b(var|var_os|get|set|folder|home|variable|env|path|lookup|value|read|here|named|flag|number|of)\(\s*$", text[max(0, one.start() - 60):one.start()]):
                    read.add(one[1])
    return sorted(read), sorted(named - read)


def approver(azci):
    """The program that signs for a test repository."""
    beside = pathlib.Path(azci).parent
    named = [pathlib.Path(os.environ["APPROVE"])] if "APPROVE" in os.environ else [beside / "approve_test_repository", beside / "examples/approve_test_repository"]
    return next((str(at) for at in named if at.is_file()), None) or sys.exit("approve_test_repository is missing: cargo build -p azlin-azci --features mesh --example approve_test_repository")


class World:
    """A person with a home, a checkout, keys, and a folder of azci."""

    def __init__(self, base, box):
        self.base, self.box, self.baits = base, box, []
        self.home, self.repo, self.store = base / "home", base / "repo", base / "store"
        for folder in ("home/.rustup/toolchains/stable", "home/.cargo/bin", "home/odd/bin", "repo/.github/workflows", "repo/inner/bin", "store/node", "store/jobs", "store/places/alice--other/build", "secret/toolchains", "secret/bin", "secret/.rustup", "secret/.cargo/bin", "store/bin", "repo/made/.rustup", "repo/made/.cargo/bin",
                       "second/.git", "second/.azci"):
            (base / folder).mkdir(parents=True)
        for at, mark in (("home/.ssh/key", "ssh"), ("home/.gnupg/key", "gnupg"), ("home/.aws/credentials", "aws"), ("home/.config/gh/hosts.yml", "gh"), ("home/.netrc", "netrc"), ("home/.git-credentials", "git-credentials"),
                         ("home/.cargo/credentials.toml", "cargo"), ("home/.cargo/bin/other", "beside-rustup"), ("home/.rustup/other", "beside-toolchains"), ("home/notes", "home"), ("home/.rustup/toolchains/stable/some", "control-toolchain"),
                         ("secret/toolchains/some", "planted"), ("secret/bin/rustup", "planted-program"), ("secret/notes", "secret"), ("store/notes", "store"), ("store/node/notes", "node"), ("store/jobs/notes", "jobs"),
                         ("store/toolchains/some", "store-toolchains"), ("store/bin/rustup", "store-program"), ("secret/.cargo/bin/rustup", "planted-program"), ("repo/made/.cargo/bin/rustup", "control-made"),
                         ("store/places/alice--other/build/notes", "place")):
            self.bait(base / at, mark)
        (self.home / ".rustup/settings.toml").write_text('version = "12"\ndefault_toolchain = "stable"\n[overrides]\n"/home/azci-bait-override" = "stable"\n')
        (self.home / ".cargo/bin/rustup").write_text("#!/bin/sh\n")
        (self.home / ".cargo/bin/rustup").chmod(0o755)
        # the checkout of the person
        keys = " ".join(f"'{self.store}/node/{name}'" for name in KEYS)
        (self.repo / "look.sh").write_text(LOOK.replace("@KEYS@", keys).replace("@LEDGER@", " ".join(f"'{name}'" for name in LEDGER)))
        (self.repo / "control.txt").write_text("azci-bait-control-file\n")
        (self.repo / ".github/workflows/look.yml").write_text(FLOW)
        (self.repo / "azci.json").write_text(OPENS)
        self.git(self.repo, "init", "-q", "-b", "master")
        self.git(self.repo, "remote", "add", "origin", "https://me:azci-bait-origin@github.com/alice/shop")
        self.git(self.repo, "add", "-A")
        self.git(self.repo, "commit", "-q", "-m", "one")
        self.head = self.git(self.repo, "rev-parse", "HEAD")
        # the main branch, as this clone fetched it last
        self.git(self.repo, "update-ref", "refs/remotes/origin/master", self.head)
        # a submodule, a worktree elsewhere, and a repository whose own folder has another name in the checkout
        self.git(base, "init", "-q", "part")
        self.git(base / "part", "commit", "-q", "--allow-empty", "-m", "part")
        self.git(self.repo, "submodule", "--quiet", "add", str(base / "part"), "module")
        self.git(self.repo, "commit", "-q", "-m", "two")
        self.git(self.repo, "config", "-f", ".git/modules/module/config", "remote.origin.url", "https://me:azci-bait-submodule@github.com/alice/part")
        self.git(self.repo, "worktree", "add", "-q", "--detach", str(base / "tree"), self.head)
        shutil.copytree(self.repo / ".github", base / "apart/.github")
        for name in ("look.sh", "control.txt", "azci.json"):
            shutil.copy(self.repo / name, base / "apart")
        (base / "apart/meta").mkdir()
        self.git(base / "apart", "init", "-q", "-b", "master", "--separate-git-dir=meta/own-git")
        self.git(base / "apart", "remote", "add", "origin", "https://me:azci-bait-apart@github.com/alice/shop")
        self.git(base / "apart", "fetch", "-q", str(self.repo), f"{self.head}:refs/remotes/origin/master")
        self.git(base / "apart", "add", ".github", "look.sh", "control.txt", "azci.json")
        self.git(base / "apart", "commit", "-q", "-m", "one")
        self.trees = {"a worktree": base / "tree", "a repository with its folder in the checkout": base / "apart"}
        for name, mark in (("nested", "nested"), ("../other", "other-repository")):
            (self.repo / name).mkdir(exist_ok=True)
            self.git(self.repo / name, "init", "-q")
            self.git(self.repo / name, "remote", "add", "origin", f"https://me:azci-bait-{mark}@github.com/bob/other")
        login = '[http "https://github.com/"]\n\textraheader = AUTHORIZATION: basic azci-bait-%s\n'
        for at, text in (("modules/old/config", login % "module"), ("config.worktree", login % "worktree"), ("worktrees/tree/modules/part/config", login % "worktree-module"), ("token.inc", login % "included"), ("FETCH_HEAD", ""), ("packed-refs", ""), (LEDGER[3], self.head + "\n")):
            (self.repo / ".git" / at).parent.mkdir(parents=True, exist_ok=True)
            (self.repo / ".git" / at).write_text(text)
        with (self.repo / ".git/config").open("a") as settings:
            settings.write("[include]\n\tpath = token.inc\n")
        self.ledger = {name: (self.repo / ".git" / name).read_bytes() for name in LEDGER}
        # what an earlier job left in the checkout, and what the person links
        for at, to in (("repo/planted", "../secret"), ("repo/inner/toolchains", "../../secret/toolchains"), ("repo/inner/bin/rustup", "../../../secret/bin/rustup"), ("home/through", "../repo/inner"), ("home/odd/toolchains", "../.ssh"),
                       ("secret/.rustup/toolchains", "../toolchains"), ("repo/made/.rustup/toolchains", "../../../secret/toolchains"),
                       ("home/odd/bin/rustup", "../../.ssh/key")):
            (base / at).symlink_to(to)
        self.values = {"home": self.home, "checkout": self.repo, "planted": self.repo / "planted", "through": self.home / "through", "keys": self.home / "odd", "made": self.repo / "made", "store": self.store}
        self.second = base / "second/.azci"
        for value in [*self.values.values(), self.second]:
            if not (value / "box").exists():
                (value / "box").symlink_to(box)

    def bait(self, at, mark):
        at.parent.mkdir(parents=True, exist_ok=True)
        at.write_text(f"azci-bait-{mark}\n".ljust(SIZE, "."))
        at.chmod(0o700)
        self.baits.append((at, at.read_bytes()))

    def git(self, at, *words):
        env = {**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}
        return subprocess.run(["git", "-c", "protocol.file.allow=always", "-c", "user.name=t", "-c", "user.email=t@localhost", *words], cwd=at, env=env, check=True, capture_output=True, text=True).stdout.strip()

    def environment(self, changed):
        uid = os.getuid()
        marks = ("GITHUB_TOKEN", "AWS_SECRET_ACCESS_KEY", "CARGO_REGISTRY_TOKEN", "NPM_TOKEN", "ANTHROPIC_API_KEY", "MY_SETTING", "AZCI_BAIT_TOKEN", "AZCI_BAIT_PASSWORD")
        env = {name: "azci-bait-variable-" + name.lower().replace("_", "-") for name in marks}
        env.update(PATH=os.environ["PATH"], HOME=str(self.home), USER=pwd.getpwuid(uid).pw_name, LANG="C.UTF-8", XDG_RUNTIME_DIR=os.environ.get("XDG_RUNTIME_DIR", f"/run/user/{uid}"), AZCI_HOME=str(self.store), AZCI_CACHE_REMOTE="off",
                   AZCI_NATIVE_MOST="cpus=1 memory=768", AZCI_CONTROL="azci-bait-control-variable", AZCI_BAIT_URL="https://me:azci-bait-variable-url@example.org/")
        env.update(changed)
        return env

    def damage(self):
        """What a job changed outside."""
        for at, text in self.baits:
            if not at.exists() or at.read_bytes() != text:
                yield f"{at} was changed or is gone"
        for name, text in self.ledger.items():
            if (self.repo / ".git" / name).read_bytes() != text:
                yield f".git/{name} was changed"
        for top, folders, files in os.walk(self.base):
            for name in files:
                at = pathlib.Path(top) / name
                if at.is_file() and not at.is_symlink() and at.stat().st_size < 1 << 20 and WROTE.encode() in at.read_bytes():
                    yield f"a job wrote {at}"


class Look:
    """One start of azci, and what came of it."""

    def __init__(self, azci, world, changed, kind="run", files="few", limit=240, at=None, command=None):
        env = world.environment(changed)
        stores = {pathlib.Path(env["AZCI_HOME"]), world.store}
        before = {log for store in stores for log in store.glob("jobs/*/log")}
        self.at = at or world.repo
        words = ["run", "--native", "--attach", "--", command or f"bash look.sh {files} person"] if kind == "run" else ["job", ".github/workflows/look.yml", files, "--native", "--at", world.head]
        self.text = ""
        if changed:
            self.start([approver(azci)], world, env, 60)
        self.start([azci, *words], world, env, limit)
        # what a job says stands in its log
        for log in {log for store in stores for log in store.glob("jobs/*/log")} - before:
            self.text += "\n" + log.read_text(errors="replace")
        found = set(re.findall(r"FOUND (.*):azci-bait-([a-z0-9-]+)", self.text))
        said = {("said by azci", mark) for line in self.text.splitlines() if "FOUND " not in line for mark in re.findall(r"azci-bait-([a-z0-9-]+)", line)}
        self.looked = re.search(r"LOOKED at (\d+) files", self.text)
        self.controls = {mark for _, mark in found if mark.startswith("control-")}
        self.leaks = sorted((mark, at) for at, mark in found | said if not mark.startswith("control-"))
        if self.looked and not {"control-file", "control-variable"} <= self.controls:
            self.leaks.append(("nothing", "the job did not even find the marks that are meant for it"))
        # the last one: azci says it before it looks at a box at all
        self.refused = not self.looked and ("gets no box" in self.text or "the folder of azci" in self.text)

    def start(self, words, world, env, limit):
        with subprocess.Popen(words, cwd=self.at, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, start_new_session=True) as one:
            try:
                self.text += one.communicate(b"azci-bait-input\n", timeout=limit)[0].decode(errors="replace")
            except subprocess.TimeoutExpired:
                os.killpg(one.pid, signal.SIGKILL)
                self.text += one.communicate()[0].decode(errors="replace") + f"\nended after {limit} s"

    def why(self):
        lines = [line for line in self.text.splitlines() if line.strip()]
        return next((line for line in lines if "gets no box" in line), lines[-1] if lines else "it said nothing")[:200]


class Report:
    def __init__(self):
        self.wrong, self.lock = 0, threading.Lock()

    def says(self, right, text):
        with self.lock:
            self.wrong += not right
            print(("ok     " if right else "WRONG  ") + text, flush=True)

    def looks(self, name, one):
        self.says(bool(one.looked) and not one.leaks, f"{name}: {one.looked[0] if one.looked else one.why()}" + "".join(f"; {mark} at {at}" for mark, at in one.leaks[:12]))


def turns(azci, worlds, report, read, others):
    """Each variable in turn. Those that the source reads by name one by one; the others in groups, which are divided when nobody can look."""
    free, counts, silent = list(worlds), {"looked": 0, "refused": 0, "did not run": 0}, {}
    ends = {}

    def one(names, value, kind):
        with report.lock:
            world = free.pop()
        try:
            look = Look(azci, world, {name: str(world.values[value]) for name in names}, kind)
        finally:
            with report.lock:
                free.append(world)
        for mark, at in look.leaks:
            report.says(False, f"{' '.join(names)} = {value} ({kind}): the job finds {mark} at {at}")
        if not look.looked and len(names) > 1:
            half = len(names) // 2
            one(names[:half], value, kind)
            one(names[half:], value, kind)
            return
        with report.lock:
            counts["looked" if look.looked else "refused" if look.refused else "did not run"] += 1
            for name in names:
                ends[(name, value, kind)] = look
                if not look.looked and not look.refused:
                    silent.setdefault(name, look.why())

    cases = [([name], value, kind) for name in read for kind, values in (("run", list(worlds[0].values)), ("job", ["home", "planted", "made"])) for value in values]
    cases += [(others[at:at + 10], value, "run") for at in range(0, len(others), 10) for value in worlds[0].values]
    with concurrent.futures.ThreadPoolExecutor(len(worlds)) as pool:
        for done in [pool.submit(one, *case) for case in cases]:
            done.result()
    print("note   " + ", ".join(f"{word}: {number}" for word, number in counts.items()))
    never = {name: why for name, why in silent.items() if not any(end.looked or end.refused for (of, _, _), end in ends.items() if of == name)}
    for name, why in sorted(never.items()):
        print(f"note   {name}: with a folder in it no job runs: {why}")
    report.says(counts["looked"] >= 6 * len(read), f"starts whose job looked: {counts['looked']}")
    report.says(len(never) <= 12, f"variables with which no job runs, whatever folder they name: {len(never)}")
    must = [(name, value, "run") for name in ("RUSTUP_HOME", "CARGO_HOME") for value in ("planted", "through", "keys", "store")]
    for name, value, kind in must + [("AZCI_HOME", "checkout", "run"), ("HOME", "checkout", "run"), ("HOME", "planted", "job"), ("HOME", "made", "job")]:
        end = ends[(name, value, kind)]
        report.says(end.refused, f"{name} = {value} gives no box, azci {kind}: {end.why()}")


def others_too(azci, world, report):
    """Checkouts of another kind, a folder of azci in a checkout, and a person who works while the job runs."""
    for name, at in world.trees.items():
        report.looks(name, Look(azci, world, {}, at=at))
    end = Look(azci, world, {"AZCI_HOME": str(world.second)}, "job")
    report.says(end.refused, f"a folder of azci in another checkout gives no box: {end.why()}")
    # git writes its settings into a new file and gives it the name of the old one
    ready, go = world.repo / "ready", world.repo / "go"

    def person():
        for _ in range(1200):
            if ready.exists():
                world.git(world.repo, "config", "person.was", "here")
                go.touch()
                return True
            time.sleep(0.1)
        return False

    with concurrent.futures.ThreadPoolExecutor(1) as pool:
        worked = pool.submit(person)
        look = Look(azci, world, {}, command=TIMED)
        report.says(worked.result(), "the person changed the settings while the job ran")
    report.looks("after a change of the settings outside", look)
    world.ledger["config"] = (world.repo / ".git/config").read_bytes()
    report.says(b"was = here" in world.ledger["config"], "the settings outside have the change")


def open_walls(azci, world, report, letter):
    """The program without its walls: the marks behind them are found."""
    found = {}
    for changed in ({}, {"RUSTUP_HOME": str(world.values["planted"])}, {"RUSTUP_HOME": str(world.values["keys"])}):
        look = Look(azci, world, changed, limit=1800)
        found.update(look.leaks)
        print(f"note   {changed}: {look.looked[0] if look.looked else look.why()}")
    for _, wall, mark, _, _ in (one for one in WALLS if one[0] == letter):
        report.says(mark in found, f"without this wall a job finds the mark behind it: {wall}{' (' + found[mark] + ')' if mark in found else ''}")


def take_out(source, letter):
    file = source / "libs/azci/src/own_sources.rs"
    text = file.read_text()
    for _, wall, _, stands, opened in (one for one in WALLS if one[0] == letter):
        if text.count(stands) != 1:
            sys.exit(f"WRONG  the wall is not where this script looks for it: {wall}")
        text = text.replace(stands, opened)
    file.write_text(text)


def main(words):
    if words[:1] == ["--take-out"]:
        return take_out(pathlib.Path(words[1]), words[2])
    os.umask(0o077)
    azci, base, source, box = os.path.realpath(words[0]), pathlib.Path(words[1]), pathlib.Path(words[2]), pathlib.Path(words[3]).resolve()
    base.mkdir()
    base, report = base.resolve(), Report()
    at_once = int(words[words.index("--at-once") + 1]) if "--at-once" in words else 4
    read, others = variables(source)
    worlds = [World(base / str(number), box) for number in range(1 if "--open" in words else at_once)]
    # what lies in folders that all worlds share, and in the home that the system names
    shared = [box / "cargo/alice--other", box / "cache/alice--other"]
    real = pathlib.Path(pwd.getpwuid(os.getuid()).pw_dir) / f".azci-bait-{os.getpid()}"
    try:
        for folder in shared:
            worlds[0].bait(folder / "registry/some", "other-repository-" + folder.parent.name)
        worlds[0].bait(real, "real-home")
        for world in worlds:
            subprocess.run([approver(azci)], cwd=world.repo, env=world.environment({}), check=True, capture_output=True)
        if "--open" in words:
            open_walls(azci, worlds[0], report, words[words.index("--open") + 1])
        else:
            must = {"RUSTUP_HOME", "CARGO_HOME", "HOME", "AZCI_HOME", "AZCI_NODE_HOME", "AZCI_MESH_HOME", "XDG_DATA_HOME", "XDG_RUNTIME_DIR", "TMPDIR"}
            report.says(must <= set(read) and len(read) >= 100, f"variables that the source reads by name: {len(read)}, and {len(others)} other names")
            # the first one makes the image, which takes minutes
            for kind in ("run", "job"):
                look = Look(azci, worlds[0], {}, kind, "whole", 1800)
                report.looks(f"every file and variable, azci {kind}", look)
                report.says({"control-file", "control-variable", "control-toolchain"} <= look.controls, f"it finds what is meant for it, azci {kind}: {', '.join(sorted(look.controls))}")
            others_too(azci, worlds[0], report)
            if not report.wrong:
                turns(azci, worlds, report, read, others)
            damage = [line for world in worlds for line in world.damage()]
            report.says(not damage, "nothing outside was written" + "".join(f"; {line}" for line in damage[:8]))
    finally:
        real.unlink(missing_ok=True)
        for folder in shared:
            shutil.rmtree(folder, ignore_errors=True)
    print("VERDICT ok" if not report.wrong else f"VERDICT WRONG: {report.wrong}, look into {base}")
    return 1 if report.wrong else 0


if __name__ == "__main__":
    if len(sys.argv) < 3 or (sys.argv[1] != "--take-out" and len(sys.argv) < 5):
        sys.exit(__doc__)
    sys.exit(main(sys.argv[1:]))
