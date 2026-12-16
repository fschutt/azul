#!/usr/bin/env python3
"""What a workflow really lacks: the table of the missing things, from the output of missing_probe.sh.

    python3 -I libs/azci/analysis/really_missing.py <folder of missing_probe.sh> [--name rust.amd64]... [--all-rows]

Reads `<name>.json` (azci check --json) and `function-names.txt` in the folder. For each file it joins, by the key of the job:
the programs, actions and runners that are not ok (`blockers`), what each job needs besides them (`ready.jobs`), and what its apt
packages are by their files (`apt_deep.jobs`). It writes one row for each really missing thing and, for each row, the jobs and steps it
blocks, its class, and how many jobs are freed if only that row is solved.

What it measures and what it judges. The counts are read from the output of the run. The class of a row and the sentence "how" come from
the tables CLASSES and HOW below: that is a judgement of whoever wrote the table, not a measurement, and the output says so. A name that
the tables do not know is written as "unclassified" so that nothing leaves the table unseen.

Reader gaps. A word that a script defines as a function (it is in function-names.txt) and a builtin of the shell that an older reading did
not know (`kill`) are not programs of any machine. They are listed apart, and they do not block a job.

Python 3.9 or later, the standard library only.
"""
import json
import sys
from collections import defaultdict
from pathlib import Path

# the programs that install packages: the deep reading of the apt packages stands in for them
APT_INSTALLERS = {"apt-get", "apt", "add-apt-repository"}

# builtins of bash that an older reader did not know (the reader knows them since `azci shell: kill and the other job builtins`)
SHELL_BUILTINS = {"kill", "bg", "fg", "disown", "caller", "help", "suspend", "logout"}

# the roles of an apt package (apt_index.rs, Role::name) that are solved by the store or by data, and those that are not
SOLVED_ROLES = {"data", "store tools", "metapackage"}
HEADERS_ROLE = "link-only candidate"
STANDING_SOLVED = ("data and store tools only", "store, data and link-only candidates")

# class letters
#   a  a tool we can add to the store (the sentence "how" says how)
#   b  a package that is plain data or headers (add the files to the store as data)
#   c  a package or program that is native: it needs the machine (a display, a browser, a debugger, a service, a library a program loads)
#   d  an operating system we do not have: Windows, macOS, iOS, Android emulator
#   p  a step that publishes or talks to the forge's own services: by the rule of 12.6 it is never offloaded
#   r  a reader gap of azci itself (fixed in the reader, not a thing that is missing)
#   ?  not classified
CLASS_NAMES = {
    "a": "a tool to add to the store",
    "b": "plain data or headers",
    "c": "native",
    "d": "an operating system we do not have",
    "r": "reader gap",
    "p": "a publish step (it stays where the secret is)",
    "?": "unclassified",
}

# program name -> class; the judgement of the table, by name
CLASSES = {
    # a: a program a store tool can be made of
    "unzip": "a", "zip": "a", "perl": "a", "gem": "a", "ruby": "a", "azul-doc": "a", "gh": "a", "openssl": "a", "ninja": "a",
    "make": "a", "patch": "a", "xz": "a", "bzip2": "a", "7z": "a", "7za": "a", "file": "a", "tree": "a", "xxd": "a", "od": "a",
    "bc": "a", "m4": "a", "bison": "a", "flex": "a", "cmake": "a", "pkg-config": "a", "gpg": "a", "gpg2": "a", "ssh-keygen": "a",
    "createrepo_c": "a", "dpkg-deb": "a", "dpkg-scanpackages": "a", "nfpm": "a", "luarocks": "a", "cpanm": "a", "php": "a",
    "lua": "a", "luajit": "a", "go": "a", "gofmt": "a", "java": "a", "javac": "a", "javap": "a", "gradle": "a", "mvn": "a",
    "dotnet": "a", "nuget": "a", "npm": "a", "npx": "a", "yarn": "a", "pnpm": "a", "pip": "a", "pip3": "a", "twine": "a",
    "cargo-vet": "a", "cargo-deny": "a", "cargo-audit": "a", "cargo-llvm-cov": "a", "cargo-nextest": "a", "grcov": "a",
    "sccache": "a", "rustup": "a", "rustfmt": "a", "clippy-driver": "a", "wasm-pack": "a", "wasm-bindgen": "a",
    "gcc": "a", "g++": "a", "cc": "a", "c++": "a", "ar": "a", "ld": "a", "strip": "a", "objdump": "a", "nm": "a", "ranlib": "a",
    "rsync": "a", "scp": "a", "ssh": "a", "sftp": "a", "nc": "a", "dig": "a", "sqlite3": "a", "convert": "c", "magick": "c",
    "ocaml": "a", "ocamlfind": "a", "dune": "a", "fpc": "a", "gfortran": "a", "dmd": "a", "nim": "a", "zig": "a", "swiftc": "a",
    "tesseract": "c", "pdftotext": "c", "pdftoppm": "c", "pdfunite": "c",
    # a: more programs a store tool can be made of
    "cargo-miri": "a", "cargo-fuzz": "a", "cargo-geiger": "a", "cargo-ndk": "a", "rust-analyzer": "a", "fc-cache": "a", "fc-match": "a",
    "shasum": "a", "numfmt": "a", "readelf": "a", "zstd": "a", "xmllint": "a", "cabal": "a", "cobc": "a", "scalac": "a", "scala-cli": "a",
    "kotlinc": "a", "julia": "a", "racket": "a", "odin": "a", "sbcl": "a", "crystal": "a", "gnatmake": "a", "gprbuild": "a",
    "gst": "a", "fbc": "a", "a68g": "a", "redc": "a", "cs": "a", "opam": "a", "v": "a", "createrepo": "a", "createrepo_c": "a",
    # c: native by its nature (it reads or changes the machine, or it is another system's package manager)
    "ps": "c", "free": "c", "mkswap": "c", "swapon": "c", "fallocate": "c", "apk": "c", "pacman": "c", "apt-get": "c", "apt": "c",
    # d: an operating system we do not have
    "java_home": "d", "vm_stat": "d", "cygpath": "d", "PlistBuddy": "d", "idb": "d", "system_profiler": "d",
    "udevadm": "c", "dnf": "c",
    # c: native by its nature
    "docker": "c", "podman": "c", "xvfb-run": "c", "Xvfb": "c", "xdpyinfo": "c", "xrandr": "c", "xclip": "c", "xdotool": "c",
    "gdb": "c", "lldb": "c", "strace": "c", "ltrace": "c", "perf": "c", "valgrind": "c", "sudo": "c", "systemctl": "c", "service": "c",
    "ufw": "c", "iptables": "c", "sshd": "c", "chrome": "c", "google-chrome": "c", "chromium": "c", "firefox": "c", "chromedriver": "c",
    "playwright": "c", "adb": "c", "emulator": "c", "avdmanager": "c", "sdkmanager": "c", "apt-cache": "c", "dpkg": "c",
    "dpkg-query": "c", "update-alternatives": "c", "ldconfig": "c", "ldd": "c", "modprobe": "c", "mount": "c", "umount": "c",
    "losetup": "c", "mkfs": "c", "chroot": "c", "unshare": "c", "nsenter": "c", "setcap": "c", "dbus-daemon": "c", "dbus-launch": "c",
    "pulseaudio": "c", "ffmpeg": "c", "ffprobe": "c", "qemu-system-x86_64": "c", "qemu-img": "c", "cross": "c", "wine": "c",
    # d: an operating system we do not have
    "brew": "d", "codesign": "d", "xcrun": "d", "xcodebuild": "d", "ditto": "d", "install_name_tool": "d", "security": "d",
    "hdiutil": "d", "lipo": "d", "otool": "d", "plutil": "d", "pkgutil": "d", "productbuild": "d", "productsign": "d", "notarytool": "d",
    "spctl": "d", "defaults": "d", "sw_vers": "d", "sysctl": "d", "launchctl": "d", "osascript": "d", "pbcopy": "d", "open": "d",
    "iconutil": "d", "sips": "d", "xcode-select": "d", "simctl": "d", "choco": "d", "powershell": "d", "pwsh": "d", "msbuild": "d",
    "signtool": "d", "reg": "d", "wmic": "d", "cmd": "d", "cl": "d", "link": "d", "nmake": "d", "vswhere": "d", "7z.exe": "d",
}

# an action or a runner that is not a program: the name as the finding writes it
ACTION_CLASSES = {
    "browser-actions/setup-chrome": "c",
    "actions/setup-java": "a", "actions/setup-dotnet": "a", "actions/setup-go": "a", "ruby/setup-ruby": "a", "mlugg/setup-zig": "a",
    "fwilhe2/setup-kotlin": "a", "haskell-actions/setup": "a", "ocaml/setup-ocaml": "a", "crystal-lang/install-crystal": "a",
    "dlang-community/setup-dlang": "a", "msys2/setup-msys2": "d", "docker/setup-buildx-action": "c", "docker/login-action": "c",
    "docker/build-push-action": "c", "android-actions/setup-android": "d", "maxim-lobanov/setup-xcode": "d",
    "reactivecircus/android-emulator-runner": "d", "gradle/actions/setup-gradle": "a",
    "Bogdanp/setup-racket": "a", "coursier/setup-action": "a", "jiro4989/setup-nim-action": "a", "julia-actions/setup-julia": "a",
    "laytan/setup-odin": "a", "compnerd/gha-setup-swift": "a", "swift-actions/setup-swift": "a",
    "denoland/setup-deno": "a", "oven-sh/setup-bun": "a", "ilammy/msvc-dev-cmd": "d", "nttld/setup-ndk": "c", "pypa/cibuildwheel": "c",
    # a step that publishes, or talks to the forge's own services: it stays where the secret and the identity are (12.6)
    "KSXGitHub/github-actions-deploy-aur": "p", "pypa/gh-action-pypi-publish": "p", "rust-lang/crates-io-auth-action": "p",
    "actions/deploy-pages": "p", "actions/configure-pages": "p", "actions/upload-pages-artifact": "p",
}

# the jobs that test the native DLL from the runtime of a language (rust.yml: "The board tests the DLL artifact"): what they need of a
# language is a runtime that loads a native shared library, which a WASM program cannot do
NATIVE_JOBS = {"e2e_native", "e2e_native_expensive"}

# an apt package that is the program of the same name, or another name (the row is then the program, not the package)
APT_PROGRAM = {
    "tree": "tree", "unzip": "unzip", "perl": "perl", "cpanminus": "cpanm", "luarocks": "luarocks", "php-cli": "php", "lua5.1": "lua",
    "lua5.4": "lua", "luajit": "luajit", "golang-go": "go", "ocaml": "ocaml", "ocaml-dune": "dune", "ruby": "ruby",
    "createrepo-c": "createrepo_c", "nfpm": "nfpm", "openssl": "openssl", "gfortran": "gfortran", "gdb": "gdb", "lldb": "lldb",
    "xvfb": "Xvfb", "make": "make", "ufw": "ufw", "openssh-server": "sshd", "poppler-utils": "pdfunite", "dpkg-dev": "dpkg-deb",
}
# an apt package whose class is a judgement that the role of the deep reading does not give
APT_CLASSES = {
    "ca-certificates": ("b", "the certificate files are data; update-ca-certificates is a shell script"),
    "libffi-platypus-perl": ("c", "a Perl module that loads libffi at run time"),
    "musl-tools": ("c", "a C compiler driver for musl: the store's clang can target musl, not read here"),
    "gcc-aarch64-linux-gnu": ("c", "a native cross compiler for another CPU of Linux"),
    "gcc-arm-linux-gnueabihf": ("c", "a native cross compiler for another CPU of Linux"),
    "gcc-i686-linux-gnu": ("c", "a native cross compiler for another CPU of Linux"),
    "clang-18": ("a", "the store has clang; whether it is version 18 and has the runtime libraries: not read"),
    "libclang-rt-18-dev": ("b", "the sanitizer runtime libraries of clang 18: library files, linked into native programs"),
}

# how a row of class a would be added, one sentence each. This is the judgement of the table: none of it was tried here, except where the
# sentence names the file of libs/azci-tools/tools.json that says so.
HOW = {
    "unzip": "Info-ZIP unzip 6.0 is plain C: build it with wasixcc as jq and awk are built",
    "zip": "Info-ZIP zip is plain C: the same",
    "perl": "perl 5 with wasixcc (no WASIX build is known; the first try is the stock source with its Configure for wasm32)",
    "gem": "needs Ruby: no Ruby for WASM is known (the row of ruby/setup-ruby says so); the call is `gem install` of a local file",
    "ruby": "no Ruby for WASM is known; ruby.wasm is built for the browser and for WASI, so a WASIX build is the first try",
    "azul-doc": "our own Rust program: build it with the store's rustc and cargo; tools.json says it was not tried, with C code in some dependencies",
    "gh": "does not build for WASI (tools.json lists the stops); a shim over curl and jq for the few subcommands the jobs call",
    "openssl": "no wasmer/openssl package (tools.json); build the stock source with wasixcc",
    "ninja": "no wasmer/ninja package (tools.json); plain C++, build with wasixcc",
    "make": "GNU make 4.4 with wasixcc; the one call of our CI builds a native object, so it also needs a native C compiler",
    "patch": "tools.json: our CI never calls patch, git apply does the work",
    "xz": "liblzma is plain C: build with wasixcc",
    "tree": "a small C program: build with wasixcc",
    "file": "plain C with a magic file: build with wasixcc",
    "php": "php-cli with wasixcc, or the Wasmer registry package php",
    "lua": "lua 5.4 is plain C: build with wasixcc",
    "gpg": "gnupg with wasixcc; libgcrypt needs a patch for WASIX (a guess)",
    "createrepo_c": "a C program with glib, libxml2, rpm: a guess, hard",
    "nfpm": "a Go program: needs Go for WASM, which is not known",
    "ssh": "OpenSSH client with wasixcc; a job has no network by default, so the use is the question",
    "rsync": "plain C: build with wasixcc; the same network question",
    "gcc": "a C compiler for WASM that compiles for the host does not exist: clang from the store compiles for WASM only",
    "clippy-driver": "a component of the Rust toolchain (rustup component clippy); the store's rustc has no clippy: add the component to the rustc tool",
    "cargo-miri": "a component of the Rust toolchain; miri interprets MIR and needs the rustc libraries: add the component to the rustc tool (tools.json: miri is no)",
    "cargo-deny": "a Rust program installed by cargo install: build it with the store's cargo; it pulls C code (ring), not tried",
    "cargo-fuzz": "a Rust program installed by cargo install; it drives libFuzzer of a native rustc: the job needs a native toolchain whatever we add",
    "cargo-geiger": "a Rust program installed by cargo install: build it with the store's cargo; not tried",
    "cargo-ndk": "a Rust program installed by cargo install: build it with the store's cargo; the job then needs the Android NDK (native)",
    "rust-analyzer": "a Rust program; a binary of the rustup component: add the component to the rustc tool, or build it with the store's cargo",
    "fc-cache": "fontconfig is plain C with expat and freetype: build with wasixcc; our rust-fontconfig reads the font folders itself, so a shim that does nothing may do (a guess)",
    "fc-match": "the same package as fc-cache",
    "shasum": "a Perl script; the sha1sum and sha256sum of coreutils do the same: a shim over them, if the store's coreutils has them (not read)",
    "numfmt": "a program of GNU coreutils; the store's coreutils may not have it (not read)",
    "readelf": "binutils is plain C: build with wasixcc, or llvm-readelf of the store's clang if it ships one (not read)",
    "strip": "llvm-strip of the store's clang if it ships one; binutils strip otherwise (not read)",
    "zstd": "plain C: build with wasixcc",
    "xmllint": "libxml2 is plain C: build with wasixcc",
    "dune": "OCaml is not known for WASM",
    "go": "no Go toolchain for WASM is known",
    "zig": "zig is a single static binary but it is a native program: no WASM build is known",
    "dotnet": "no .NET runtime for WASM is known",
    "mvn": "Maven is Java: no Java for WASM is known",
    "gradle": "Gradle is Java: no Java for WASM is known",
    "java": "no Java runtime for WASM is known",
    "swiftc": "no Swift compiler for WASM is known",
    "grcov": "tools.json: reads native coverage data, not tried",
    "luarocks": "a Lua program: needs Lua first",
    "ocamlfind": "OCaml is not known for WASM",
    "cpanm": "a Perl program: needs Perl first",
    "dpkg-deb": "a program of dpkg, plain C with zlib and xz: build with wasixcc",
    "dpkg-scanpackages": "a Perl script of dpkg-dev: needs Perl first",
    "bc": "plain C: build with wasixcc",
}

# a package role of the deep reading (Role::name) -> class
ROLE_CLASSES = {
    "data": "b",
    "link-only candidate": "b",
    "store tools": "a",
    "run-time library": "c",
    "some programs missing": "a",
    "native programs": "c",
    "metapackage": "?",
    "unknown": "?",
}


def read_document(path):
    """The JSON document of the output file; the lines before the first line that starts with `{` are progress lines."""
    text = Path(path).read_text(encoding="utf-8", errors="replace")
    start = text.find("\n{")
    if text.startswith("{"):
        start = 0
    elif start >= 0:
        start += 1
    else:
        raise ValueError(f"{path}: no JSON document")
    document, _ = json.JSONDecoder().raw_decode(text[start:])
    return document


def class_of(kind, what):
    """The class letter of a program, action or runner."""
    if kind == "runner":
        name = what.split()[-1] if what.split() else what
        if name.startswith(("windows", "macos")):
            return "d"
        if what.startswith("container"):
            return "c"
        return "?"
    if kind == "action":
        return ACTION_CLASSES.get(what, "?")
    program = what.rsplit("/", 1)[-1]
    return CLASSES.get(program, "?")


def unread_reason(kind, what, note):
    """Why the reader cannot judge a name, or None: it is made up at run time, made by an earlier step, or in another checkout."""
    if what == "@":
        return "a line of a Windows cmd script (a step with shell: cmd)"
    if what in ("i", "i++"):
        return "the head of a for (( ... )) loop: read as commands before shell.rs was fixed (the fix is not in this probe)"
    if "$" in what or what == "eval":
        return "the program is made up when the script runs"
    if "not in the checkout" in note:
        return "made by an earlier step, or relative to another folder"
    if "another checkout" in note:
        return "the action is in another checkout"
    if "reusable workflow" in note:
        return "a reusable workflow: its jobs are in the file read with --called"
    return None


class Row:
    def __init__(self, name, kind, cls, how):
        self.name, self.kind, self.cls, self.how = name, kind, cls, how
        self.jobs = set()
        self.steps = 0
        self.note = ""


def analyse(document, functions, shell_gap_names):
    """The rows, and for each job what it still needs. Returns (rows, jobs, gaps)."""
    ready = document.get("ready", {}).get("jobs", {})
    blockers = document.get("blockers", {})
    deep = {j["job"]: j for j in document.get("apt_deep", {}).get("jobs", [])}
    notes = {(w["kind"], w["what"]): w.get("note", "") for w in document.get("wanted", [])}
    rows = {}
    gaps = defaultdict(set)
    unread = defaultdict(set)
    jobs = {}

    def row(name, kind, cls, how=""):
        key = (kind, name)
        if key not in rows:
            rows[key] = Row(name, kind, cls, how)
        return rows[key]

    for job, info in ready.items():
        needs = set()
        for b in blockers.get(job, []):
            kind, what = b["kind"], b["what"]
            if kind == "program":
                program = what.rsplit("/", 1)[-1]
                if program in APT_INSTALLERS:
                    if job in deep:
                        continue
                    r = row(program + " (the packages are not read)", kind, "?", "run azci check on a machine that reaches the package mirror")
                    needs.add(r)
                    r.jobs.add(job)
                    r.steps += b["steps"]
                    continue
                if program in shell_gap_names:
                    gaps[("builtin", program)].add(job)
                    continue
                if program in functions:
                    gaps[("function", program)].add(job)
                    continue
            note = notes.get((kind, what), "")
            reason = unread_reason(kind, what, note)
            if kind == "program" and what.startswith("target/release/") and what.rsplit("/", 1)[-1] in CLASSES:
                # a program of our own that a step of the job builds: the row is the program
                what = what.rsplit("/", 1)[-1]
            if reason:
                unread[(what, reason)].add(job)
                continue
            cls = class_of(kind, what)
            r = row(what, kind, cls, HOW.get(what.rsplit("/", 1)[-1], ""))
            r.note = note
            r.jobs.add(job)
            r.steps += b["steps"]
            needs.add(r)
        entry = deep.get(job)
        if entry:
            for package in entry.get("packages", []):
                role = package["role"]
                if role in SOLVED_ROLES:
                    continue
                name = package["package"]
                if name in APT_PROGRAM:
                    program = APT_PROGRAM[name]
                    r = row(program, "program", CLASSES.get(program, "?"), HOW.get(program, ""))
                    if not r.note:
                        r.note = f"also installed as the apt package {name}"
                elif name in APT_CLASSES:
                    cls, how = APT_CLASSES[name]
                    r = row("apt: " + name, "package", cls, how)
                else:
                    r = row("apt: " + name, "package", ROLE_CLASSES.get(role, "?"), HOW.get(name, role))
                if job not in r.jobs:
                    r.steps += 1
                r.jobs.add(job)
                needs.add(r)
            if entry.get("dynamic"):
                unread[("apt: a list made up when the job runs", "the package names are not known before the job runs")].add(job)
        network = {n for n in info.get("network", []) if not (n.startswith("apt-get ") or n.startswith("apt ")) or job not in deep}
        jobs[job] = {
            "needs": needs,
            "after": set(info.get("after", [])),
            "network": network,
            "secrets": set(info.get("secrets", [])),
            "context": set(info.get("context", [])),
            "tools": info.get("tools", ""),
            "ready_shallow": bool(info.get("ready")),
            "state": info.get("state", ""),
        }
    for r in rows.values():
        if r.cls in ("a", "?") and r.kind != "package" and r.jobs and r.jobs <= NATIVE_JOBS:
            r.cls = "c"
            r.how = "only the jobs that test the native DLL from a language runtime need it: a WASM program cannot load a native library"
    return rows, jobs, gaps, unread


def tools_clear(job):
    return not job["needs"]


def ready_now(job):
    """No missing thing, and no network, secret or context (a wait for other jobs is allowed: their outputs are assumed)."""
    return tools_clear(job) and not (job["network"] or job["secrets"] or job["context"])


def table(rows, jobs, limit):
    out = []
    for r in rows.values():
        alone = [j for j in r.jobs if jobs[j]["needs"] == {r}]
        ready_alone = [j for j in alone if not (jobs[j]["network"] or jobs[j]["secrets"] or jobs[j]["context"])]
        out.append((len(alone), len(r.jobs), r, len(ready_alone)))
    out.sort(key=lambda t: (-t[0], -t[1], t[2].name))
    lines = [f"{'what':<40} {'class':<5} {'jobs':>5} {'steps':>6} {'freed alone':>12} {'of them ready':>14}  how / note"]
    for freed, count, r, ready_alone in out[:limit]:
        text = r.how or r.note
        lines.append(f"{r.name[:40]:<40} {r.cls:<5} {count:>5} {r.steps:>6} {freed:>12} {ready_alone:>14}  {text[:150]}")
    if len(out) > limit:
        lines.append(f"and {len(out) - limit} more rows (--all-rows)")
    return lines


def greedy(rows, jobs, steps):
    """The rows in the order that frees the most jobs next, each time over what the earlier rows freed."""
    solved = set()
    order = []
    remaining = {k: r for k, r in rows.items()}
    done = 0
    for _ in range(steps):
        best = None
        for key, r in remaining.items():
            solved_now = solved | {r}
            freed = sum(1 for j in jobs.values() if j["needs"] and j["needs"] <= solved_now) - done
            if best is None or freed > best[0] or (freed == best[0] and len(r.jobs) > len(best[2].jobs)):
                best = (freed, key, r)
        if best is None or best[0] <= 0:
            break
        solved.add(best[2])
        remaining.pop(best[1])
        done += best[0]
        order.append((best[2], best[0], done))
    return order


def report(name, document, functions, shell_gap_names, limit):
    rows, jobs, gaps, unread = analyse(document, functions, shell_gap_names)
    total = len(jobs)
    lines = [f"== {name}: {document.get('file', '')}, {total} jobs ({document.get('jobs', {}).get('expanded', '?')} after the matrices), "
             f"{document.get('jobs', {}).get('steps', '?')} steps, {document.get('tools', {}).get('count', '?')} tools in the list"]
    shallow_ready = sum(1 for j in jobs.values() if j["ready_shallow"])
    shallow_after = sum(1 for j in jobs.values() if j["state"].startswith("ready after"))
    clear = sum(1 for j in jobs.values() if tools_clear(j))
    ready = sum(1 for j in jobs.values() if ready_now(j))
    gap_jobs = {job for found in gaps.values() for job in found}
    unread_jobs = {job for found in unread.values() for job in found}
    clear_read = sum(1 for k, j in jobs.items() if tools_clear(j) and k not in unread_jobs)
    ready_read = sum(1 for k, j in jobs.items() if ready_now(j) and k not in unread_jobs)
    lines.append(f"ready as the plain check counts it: {shallow_ready} ready, {shallow_after} ready after; "
                 f"with the reader gaps and the deep apt reading: {clear} jobs have no missing thing, {ready} of them need no network, secret or context")
    lines.append(f"of those, jobs with no name left unread (see the end): {clear_read} have no missing thing, {ready_read} of them need no network, secret or context")
    lines.append(f"reader gaps: {len(gaps)} names in {len(gap_jobs)} jobs "
                 f"({sum(1 for k in gaps if k[0] == 'function')} functions of scripts, {sum(1 for k in gaps if k[0] == 'builtin')} shell builtins)")
    by_class = defaultdict(set)
    for r in rows.values():
        for j in r.jobs:
            by_class[r.cls].add(j)
    lines.append("jobs blocked by a row of the class: " + ", ".join(f"{c} {CLASS_NAMES[c]}: {len(by_class[c])}" for c in sorted(by_class)))
    lines.append("")
    lines.extend(table(rows, jobs, limit))
    lines.append("")
    lines.append("the order that frees the most jobs (each row over the rows before it):")
    for r, freed, done in greedy(rows, jobs, 12):
        lines.append(f"  {r.name[:46]:<46} class {r.cls}  frees {freed:>3} more: {clear + done:>3} of {total} jobs have no missing thing")
    stuck = sorted(j for j, v in jobs.items() if v["needs"] and any(r.cls in ("c", "d", "p") for r in v["needs"]))
    lines.append(f"{len(stuck)} jobs have a row of class c, d or p and stay on a native machine or a forge whatever is added to the store")
    open_jobs = {j: v for j, v in jobs.items() if v["needs"] and all(r.cls in ("a", "b", "?") for r in v["needs"])}
    open_rows = {r for v in open_jobs.values() for r in v["needs"]}
    lines.append(f"all of class a and b solved would free {len(open_jobs)} more jobs (an upper bound: network, secret and context stay); "
                 f"that is {sum(1 for r in open_rows if r.cls == 'a')} rows of class a and {sum(1 for r in open_rows if r.cls == 'b')} of class b, "
                 f"{sum(1 for r in open_rows if r.cls == '?')} unclassified")
    lines.append("")
    if unread:
        lines.append(f"names the reader cannot judge (not rows; they do not block a job here): {len(unread)} names in {len(unread_jobs)} jobs")
        for (word, reason), found in sorted(unread.items(), key=lambda t: (-len(t[1]), t[0][0]))[:12]:
            lines.append(f"  {word[:40]:<40} {len(found):>3} jobs  {reason}")
        lines.append("")
    if gaps:
        lines.append("reader gaps (not rows):")
        for (kind, word), found in sorted(gaps.items(), key=lambda t: (-len(t[1]), t[0][1])):
            lines.append(f"  {kind:<9} {word:<28} {len(found)} jobs")
    return lines


def main(argv):
    folder = None
    names = []
    limit = 30
    args = list(argv)
    while args:
        arg = args.pop(0)
        if arg == "--name":
            names.append(args.pop(0))
        elif arg == "--all-rows":
            limit = 10**9
        elif folder is None:
            folder = Path(arg)
        else:
            raise SystemExit("usage: really_missing.py <folder> [--name NAME]... [--all-rows]")
    if folder is None:
        raise SystemExit("usage: really_missing.py <folder> [--name NAME]... [--all-rows]")
    if not names:
        names = sorted(p.stem for p in folder.glob("*.json"))
    functions = set()
    function_file = folder / "function-names.txt"
    if function_file.is_file():
        functions = {line.strip() for line in function_file.read_text(encoding="utf-8", errors="replace").splitlines() if line.strip()}
    # a function name that is also the name of a program of the table is not taken for a function
    functions -= set(CLASSES)
    # a builtin the reading of this file did not know: only the names that the reader of the run knew nothing of
    for name in names:
        document = read_document(folder / f"{name}.json")
        for line in report(name, document, functions, SHELL_BUILTINS, limit):
            print(line)
        print()


if __name__ == "__main__":
    main(sys.argv[1:])
