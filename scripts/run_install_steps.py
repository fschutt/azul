#!/usr/bin/env python3
"""Run the install steps azul.rs DOCUMENTS for one language on one platform,
exactly as a user would type them, and require the resulting program to start,
render one frame headless and exit.

    run_install_steps.py --api api.json --lang haskell --platform linux \
        --base https://azul.rs --version 0.2.0 [--variant linux-apt] \
        [--release-base URL] [--workdir DIR] [--own-home]

WHY: every language's routes live in api.json (installation.languages.<lang>.
install[], one entry per dropdown option on the frontpage: "Linux (apt)",
"pip (Linux / macOS)", "Windows (Scoop)") and are rendered on the frontpage.
Nothing ever executed them. The e2e matrix builds the examples from the
repo's own codegen tree, which proves the binding — not the documented
download-and-build route. This script takes the PUBLISHED api.json (curl'd
from the site), interpolates $HOSTNAME / $VERSION the way the frontpage does,
writes each route's command steps into one shell script (so `cd` persists,
like a terminal), writes `code` steps that carry a `file` target to that file
at that point in the sequence, and runs it with AZ_BACKEND=headless and
AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER=1 in the environment. The last documented
command starts the app. The shipped libazul has no e2e scripting engine (`dist`
in dll/Cargo.toml), so `AZ_E2E` would do nothing and the app would wait for
ever. What the shipped library does: lay out, render one frame, log "a frame
rendered, exiting 0" and exit 0. That is the pass condition. The counter e2e
runs against the debug build in the e2e jobs of rust.yml.

Which routes run: without --variant, every route whose `os` lists --platform
and that has no `container` (a route marked `container: fedora:40` assumes a
distribution the plain runner is not; the post-release `distros` job runs it
inside that image with --variant). Each route runs in its own directory; the
script fails if any of them fails, and says which.

Unix steps run under bash (`sudo` is shimmed to a no-op when already root, so
the apt steps work in a container). The Windows steps of the site are written
for cmd.exe (`cl /I. ...`, `hello-world.exe`, `%VAR%`). They run under cmd.exe,
and every command that is not a cmd builtin goes through `call`, so a `.cmd`
shim (scoop, npm, mvn) returns to the script. `refreshenv` rebuilds PATH from
the registry and drops what the compiler setup of the runner put there: the PATH
from before it is appended again. A route that uses bash syntax (`$PWD`,
`printf`, `NAME=value command`) runs under Git Bash, with path conversion off
and the working directory on PATH.

Before a release: `--base` and `--release-base` name a web server in front of a
release folder made from today's code (the second one stands for the files of the
GitHub Release), so the lines run against what is going to be published.

The programs of others that a route starts report nothing to their makers (QUIET
below). `--own-home` gives each route a home and caches inside its own directory;
use it on every machine that is not thrown away afterwards.
"""
import argparse, json, os, re, shutil, subprocess, sys, tempfile

# The output of a route has arrows and box characters; a Windows console encodes stdout as cp1252 and the first one ended
# the script with UnicodeEncodeError before the route's result was printed.
for stream in (sys.stdout, sys.stderr):
    stream.reconfigure(encoding="utf-8", errors="replace")

ap = argparse.ArgumentParser()
ap.add_argument("--api", required=True)
ap.add_argument("--lang", required=True)
ap.add_argument("--platform", required=True, choices=["linux", "macos", "windows"])
ap.add_argument("--variant", help="run only this route (its `id` in api.json), container routes included")
ap.add_argument("--base", default="https://azul.rs")
ap.add_argument("--version", required=True)
ap.add_argument("--release-base", help="stands for the files of the GitHub Release")
ap.add_argument("--workdir")
ap.add_argument("--own-home", action="store_true", help="HOME and all caches inside the directory of the route")
ap.add_argument("--timeout", type=int, default=1200)
a = ap.parse_args()

doc = json.load(open(a.api, encoding="utf-8"))
inst = doc["installation"] if "installation" in doc else next(iter(doc.values()))["installation"]
cfg = inst["languages"].get(a.lang)
if not cfg:
    sys.exit(f"::error::no install steps for language {a.lang!r} in {a.api}")
routes = cfg.get("install") or []
if a.variant:
    selected = [v for v in routes if v["id"] == a.variant]
    if not selected:
        sys.exit(f"::error::{a.lang} documents no route {a.variant!r} (has: {', '.join(v['id'] for v in routes)})")
    if a.platform not in selected[0]["os"]:
        sys.exit(f"::error::{a.lang}/{a.variant} is documented for {', '.join(selected[0]['os'])}, not {a.platform}")
else:
    applicable = [v for v in routes if a.platform in v["os"]]
    if not applicable:
        sys.exit(f"::error::{a.lang} documents no {a.platform} steps")
    selected = [v for v in applicable if not v.get("container")]
    for v in applicable:
        if v.get("container"):
            print(f"::notice::{a.lang}/{v['id']}: assumes {v['container']}; run with --variant {v['id']} inside that image")
    if not selected:
        sys.exit(f"::error::{a.lang}: every {a.platform} route assumes a container; nothing to run on this runner")

base = a.base.rstrip("/")
def interp(s):
    return (s.replace("$$HOSTNAME$$", base).replace("$$VERSION$$", a.version)
             .replace("%HOSTNAME%", base).replace("%VERSION%", a.version)
             .replace("${VERSION}", a.version)
             .replace("$HOSTNAME", base).replace("$VERSION", a.version))

# The files of the GitHub Release, from the staging server when one is named.
RELEASE = f"https://github.com/fschutt/azul/releases/download/{a.version}"
if a.release_base:
    _interp = interp
    def interp(s):
        return _interp(s).replace(RELEASE, a.release_base.rstrip("/"))

# Reports, telemetry, audits and update questions of the tools that the routes start. V sends a report by itself
# when the C compiler fails; `dotnet` counts its commands; `npm install` sends the list of the packages.
QUIET = {
    "DO_NOT_TRACK": "1", "V_C_ERROR_BUG_REPORT_DISABLED": "1", "DOTNET_CLI_TELEMETRY_OPTOUT": "1", "DOTNET_NOLOGO": "1",
    "POWERSHELL_TELEMETRY_OPTOUT": "1", "POWERSHELL_UPDATECHECK": "Off", "HOMEBREW_NO_ANALYTICS": "1", "GOTELEMETRY": "off",
    "npm_config_audit": "false", "npm_config_fund": "false", "npm_config_update_notifier": "false",
    "BUN_ENABLE_CRASH_REPORTING": "0", "DENO_NO_UPDATE_CHECK": "1",
}

def own_home(work):
    """A home of the route: HOME, and the caches that do not follow it (a Java program takes the home of the account)."""
    home = os.path.join(work, ".home")
    os.makedirs(os.path.join(home, "tmp"), exist_ok=True)
    env = {"HOME": home, "TMPDIR": os.path.join(home, "tmp"), "JAVA_TOOL_OPTIONS": f"-Duser.home={home} -Djna.tmpdir={home}/tmp"}
    for name, sub in (("XDG_CACHE_HOME", ".cache"), ("XDG_CONFIG_HOME", ".config"), ("XDG_DATA_HOME", ".local/share"), ("CARGO_HOME", ".cargo"),
                      ("GRADLE_USER_HOME", ".gradle"), ("DOTNET_CLI_HOME", ""), ("NUGET_PACKAGES", ".nuget/packages"), ("GOPATH", "go"),
                      ("GOCACHE", ".cache/go-build"), ("DENO_DIR", ".deno"), ("npm_config_cache", ".npm"), ("OPAMROOT", ".opam"),
                      ("COURSIER_CACHE", ".cache/coursier")):
        env[name] = os.path.join(home, sub) if sub else home
    # rustup looks for its toolchains in the home, too: they stay where they are
    env["RUSTUP_HOME"] = os.environ.get("RUSTUP_HOME") or os.path.join(os.path.expanduser("~"), ".rustup")
    # a toolchain that was set up before the run (opam's switch) stays the one that is used
    return {k: v for k, v in env.items() if not (k == "OPAMROOT" and os.environ.get("OPAMROOT"))}

FRAME_MARKER = "a frame rendered, exiting 0"
CMD_BUILTINS = {"set", "if", "for", "echo", "cd", "chdir", "copy", "ren", "rename", "mkdir", "md", "rd", "rmdir", "del", "erase", "type",
                "exit", "setlocal", "endlocal", "rem", "call", "pushd", "popd", "move", "cls", "title", "start", "(", "@echo"}
BASH_ISMS = re.compile(r"\$PWD|\$\(|(^|\s)printf\s|^[A-Za-z_][A-Za-z_0-9]*=\S+\s+\S|\bexport\s", re.M)
root = a.workdir or tempfile.mkdtemp(prefix=f"azul-{a.lang}-")
os.makedirs(root, exist_ok=True)

def run_route(v):
    steps = v["steps"]
    work = os.path.join(root, v["id"]) if len(selected) > 1 or a.workdir else root
    os.makedirs(work, exist_ok=True)
    stage = os.path.join(work, ".steps")
    os.makedirs(stage, exist_ok=True)

    cmds = [interp(s["content"]) for s in steps if s["type"] == "command"]
    win = a.platform == "windows"
    use_cmd = win and not any(BASH_ISMS.search(c) for c in cmds)

    lines = []
    if use_cmd:
        lines += ["@echo on", "setlocal", 'set "AZ_PATH0=%PATH%"']
    else:
        lines += ["#!/usr/bin/env bash", "set -euo pipefail"]
        if win:
            lines += ['export PATH=".:$PATH"']
        if not win:
            # The installers of a tool (scala-cli, uv, ...) put it in one of these directories and say "log out and log
            # back in": the login shell of a user has them on its PATH, this script is not one.
            # `COURSIER_BIN_DIR` is where a runner that set coursier up puts what `cs install` and the scala-cli script write.
            # The script of scala-cli ends with a line that appends its own directory to the PATH of the profile files.
            lines += ['export PATH="${COURSIER_BIN_DIR:+$COURSIER_BIN_DIR:}$HOME/.local/share/coursier/bin:$HOME/Library/Application Support/Coursier/bin:$HOME/.local/bin:$HOME/.cache/scalacli/local-repo/bin/scala-cli:$HOME/Library/Caches/ScalaCli/local-repo/bin/scala-cli:$PATH"']
        lines += [
                  # root in a container: the documented `sudo` is a no-op.
                  'sudo() { if [ "$(id -u)" = 0 ]; then "$@"; else command sudo "$@"; fi; }',
                  "export -f sudo 2>/dev/null || true"]
    n = 0
    for s in steps:
        t, content = s["type"], interp(s["content"])
        if t == "text":
            lines.append(("echo " + json.dumps("[doc] " + content)) if not use_cmd else "rem " + content.replace("\n", " ")[:200])
        elif t == "code":
            f = s.get("file")
            if not f:
                lines.append(f"echo {json.dumps('[doc] (code shown, not a file) ' + content[:80])}" if not use_cmd else "rem code step")
                continue
            n += 1
            src = os.path.join(stage, f"code{n}")
            open(src, "w", encoding="utf-8", newline="\n").write(content + "\n")
            d = os.path.dirname(f)
            if use_cmd:
                if d: lines.append(f'if not exist "{d}" mkdir "{d}"')
                lines.append(f'copy /y "{src}" "{f}" >nul || exit /b 1')
            else:
                if d: lines.append(f"mkdir -p {json.dumps(d)}")
                lines.append(f"cp {json.dumps(src)} {json.dumps(f)}")
            lines.append(f"echo [doc] wrote {f}")
        elif t == "command":
            if use_cmd:
                # A `.cmd` shim (scoop, npm, mvn) ends the script that runs it without `call`.
                first = (content.split() or [""])[0].lower()
                lines.append(content if first in CMD_BUILTINS else "call " + content)
                if "refreshenv" in content:
                    lines.append('set "PATH=%PATH%;%AZ_PATH0%"')
                lines.append("if errorlevel 1 exit /b 1")
            else:
                lines.append(content)

    script = os.path.join(work, "run.cmd" if use_cmd else "run.sh")
    open(script, "w", encoding="utf-8", newline="\r\n" if use_cmd else "\n").write("\n".join(lines) + "\n")
    print(f"=== {a.lang} / {a.platform} / {v['id']} ({v['label']}): {len(cmds)} documented commands, in {work}")
    print("\n".join(f"    $ {c}" for c in cmds))
    sys.stdout.flush()

    env = dict(os.environ, **QUIET, AZ_BACKEND="headless", AZ_LOG="info", AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER="1")
    if a.own_home:
        env.update(own_home(work))
    if win:
        env["MSYS_NO_PATHCONV"] = "1"
    if use_cmd:
        argv = ["cmd.exe", "/c", script]
    else:
        bash = shutil.which("bash") or "/bin/bash"
        argv = [bash, script]
    try:
        p = subprocess.run(argv, cwd=work, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=a.timeout)
        out = p.stdout.decode("utf-8", "replace"); rc = p.returncode
    except subprocess.TimeoutExpired as ex:
        out = (ex.stdout or b"").decode("utf-8", "replace"); rc = 124
    clean = re.sub(r"\x1b\[[0-9;]*m", "", out)
    print(clean[-12000:])
    ok = rc == 0 and FRAME_MARKER in clean
    if ok:
        print(f"::notice::{a.lang}/{v['id']}: the documented steps build the program and it renders a frame headless")
    else:
        print(f"::error::{a.lang}/{v['id']}: the documented steps FAILED (exit {rc}; {'a frame rendered' if FRAME_MARKER in clean else 'no frame rendered'})")
    sys.stdout.flush()
    return ok

results = {v["id"]: run_route(v) for v in selected}
failed = [k for k, ok in results.items() if not ok]
if failed:
    sys.exit(f"::error::{a.lang}/{a.platform}: {len(failed)} of {len(results)} documented route(s) FAILED: {', '.join(failed)}")
print(f"::notice::{a.lang}/{a.platform}: all {len(results)} documented route(s) build a program that renders a frame headless")
