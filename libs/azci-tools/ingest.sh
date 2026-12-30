#!/usr/bin/env bash
# ingest.sh [name ...]: for each tool of tools.json that is available (all, or the named ones):
# fetch its WASIX package or build it, run its smoke test under wasmer, record its sha256.
#
# Writes $AZCI_OUT (default <repo>/azci-out): files/<tool> and ingest.json (what upload.py reads).
# Exit 1 when a tool failed.
#
# Each result carries its provenance: the base it came from and our patches on top, from
# tools.json. A build applies the patches in order and stops when one no longer applies.
# "build_patches" of a row are the ones that its own build script applies: they are only recorded here.
# When upstream has released a fix, delete its entry in tools.json and build again.
#
# A "build" tool needs cargo. On the development Mac, run this on a runner:
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/ingest.sh' \
#       --artifacts $'azci-out/ingest.json\nazci-out/files/*.tar.gz\nazci-out/files/*.wasm'
# The patched Wasmer is a native program, one build per kind of machine:
#   scripts/remote.sh run <branch> macos-15 'bash libs/azci-tools/ingest.sh wasmer' \
#       --artifacts $'azci-out/ingest.json\nazci-out/files/wasmer-*'
#
# The environment: the script starts itself again with the variables of the list KEPT below and with no other. A build therefore gives the same tool on every
# machine: CFLAGS or RUSTFLAGS of the person who starts it do not get into it, and a build script of somebody else finds no token there.
# The engine is the one that tools.json pins for this machine (engine_pin.py loads it from the tools store). WASMER=<path> names a file that is there already, and
# it has to be the same one. To try another engine, set AZCI_ENGINE_TRIAL=1 beside WASMER; upload.py sends no tool of such a run.
# AZCI_PLATFORM=<key> takes the pins of another machine (linux_amd64, linux_aarch64 or darwin_arm64).
# AZCI_JOBS=<n> sets the parallel jobs of the C builds (default: the processors of the machine), for a machine that others share.
# AZCI_WORK (default /work) is where a build happens. The source tree is mounted there at run time.
# A package of a third party (a row with "publisher" in tools.json) runs its smoke test without network, as root in a new network namespace
# (`sudo -n unshare -n`, which a runner of GitHub has), with a Wasmer folder of its own. The result says "offline": true. Where that is not possible the
# smoke test runs with the network and the result says "offline": false, and upload.py refuses it. AZCI_NETLESS=0 turns the namespace off.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
# The variables that a build may see. PATH finds git, cargo, make and the C compiler of the machine; HOME, CARGO_HOME and RUSTUP_HOME find the Rust toolchains.
# A new switch of this script or of a build script needs its name here, or the script reads it as empty.
KEPT="PATH HOME USER LOGNAME TMPDIR CARGO_HOME RUSTUP_HOME WASMER WASMER_DIR WASMER_CACHE_DIR AZCI_OUT AZCI_WORK AZCI_JOBS AZCI_PLATFORM AZCI_TARGET AZCI_SYSROOTS
  AZCI_NETLESS AZCI_DOWNLOAD_PAUSE AZCI_ENGINE_TRIAL AZCI_REPO_COMMIT AZCI_REPO_BRANCH"
if [ "${1:-}" != --clean-env ]; then
  kept=()
  for name in $KEPT; do
    [ -z "${!name:-}" ] || kept+=("$name=${!name}")
  done
  exec env -i "${kept[@]}" LC_ALL=C TZ=UTC GIT_TERMINAL_PROMPT=0 "$BASH" "$HERE/ingest.sh" --clean-env "$@"
fi
shift
umask 022
OUT="${AZCI_OUT:-$REPO/azci-out}"
mkdir -p "$OUT/files" "$OUT/tmp"

pin() { python3 -c 'import json,sys; d=json.load(open(sys.argv[1]));
for k in sys.argv[2].split("."): d=d[k]
print(d)' "$HERE/tools.json" "$1"; }

. "$HERE/pins.sh" # the Wasmer and the wasixcc of this machine: azci_platform, azci_has_pin, azci_pin, azci_check_sha
AZCI_HOST="$(azci_platform)" # the key of this computer, for the build inputs that are programs
export AZCI_HOST

# engine [name ...]: does the selection hold a tool that runs under wasmer? (A tool with a
# "base" is a native program and does not, unless it has "cargo" or "go": a Rust or Go program for WASIX. The CA file does not run at all.)
engine() { python3 -c 'import json,sys; n = sys.argv[2:]
sys.exit(not any(t["get"]!="no" and "ca" not in t and ("base" not in t or "cargo" in t or "go" in t) and (not n or t["name"] in n) for t in json.load(open(sys.argv[1]))["tools"]))' "$HERE/tools.json" "$@"; }

ENGINE=null # what engine_pin.py says about the engine of this run, for ingest.json; null when no tool of the selection runs under one
if engine "$@"; then
  if [ -n "${WASMER:-}" ]; then
    ENGINE="$(python3 -I "$HERE/engine_pin.py" ${AZCI_ENGINE_TRIAL:+--trial} "$WASMER")"
  else
    ENGINE="$(python3 -I "$HERE/engine_pin.py" --into "$OUT/engine")"
  fi
  WASMER="$(python3 -I -c 'import json,sys; print(json.loads(sys.argv[1])["path"])' "$ENGINE")"
  # its cache and its settings, without the wasmer.toml of the user (that file can hold a login)
  export WASMER_DIR="${WASMER_DIR:-$OUT/wasmer-dir}"
  mkdir -p "$WASMER_DIR" "$OUT/engine/bin"
  "$WASMER" --version
  ln -sfn "$WASMER" "$OUT/engine/bin/wasmer" # a build script that starts `wasmer` gets this one
  PATH="$OUT/engine/bin:$PATH"
  export PATH
fi
export WASMER="${WASMER:-}"

# needs <key> [name ...]: does the selection hold a tool to build that has this key?
needs() { python3 -c 'import json,os,sys; k, n = sys.argv[2], sys.argv[3:]
skipped = k in ("wasix_program", "cargo", "crate") and os.environ.get("AZCI_SKIP_WASIX_RUST")
sys.exit(skipped or not any(t["get"]=="build" and k in t and (not n or t["name"] in n) for t in json.load(open(sys.argv[1]))["tools"]))' "$HERE/tools.json" "$@"; }

# pin_lines [name ...]: the lines of patched sysroots ("wasixcc_pin") that the tools to build in the selection take, one per line
pin_lines() { python3 -c 'import json,sys; n = sys.argv[2:]
print("\n".join(sorted({t["wasixcc_pin"] for t in json.load(open(sys.argv[1]))["tools"] if t["get"]=="build" and "wasixcc_pin" in t and (not n or t["name"] in n)})))' "$HERE/tools.json" "$@"; }

# wasix_rust [name ...]: does the selection hold a Rust program for WASIX? "crate" and "wasix_program" are programs of this checkout, "cargo" is a program of others.
wasix_rust() { needs crate "$@" || needs cargo "$@" || needs wasix_program "$@"; }

# The compiler for these rows is pinned for Linux on both processors. A run that names no tool skips the rows on another machine and prints that; a run
# that names such a tool stops with exit 2, so a named build ends only with its tool.
if wasix_rust "$@" && ! azci_has_pin wasix_build; then
  [ "$#" -gt 0 ] && { echo "the WASIX toolchain archive is not pinned for $(uname -sm)" >&2; exit 2; }
  echo "ingest: the Rust programs for WASIX are skipped on $(uname -sm): no toolchain archive is pinned for it (name a row to get an error)" >&2
  export AZCI_SKIP_WASIX_RUST=1
fi

if needs crate "$@" || needs source "$@" || needs cargo "$@" || needs perl_tree "$@" || needs sysroot "$@" || needs go "$@" || needs go_toolchain "$@"; then
  export AZCI_WORK="${AZCI_WORK:-/work}"
  # only root may make a folder at the top; sudo that asks for a password is not used, because this run may have no person beside it
  [ -w "$AZCI_WORK" ] || mkdir -p "$AZCI_WORK" 2> /dev/null || { sudo -n mkdir -p "$AZCI_WORK" && sudo -n chown "$(id -u)" "$AZCI_WORK"; } \
    || { echo "ingest: $AZCI_WORK cannot be made. As root: install -d -o $(id -un) $AZCI_WORK. Or name another folder: AZCI_WORK=$HOME/azci-work" >&2; exit 2; }
fi

# A program of this checkout for wasm32-wasip1 (luajit-syntax, gpg-sign) needs that target in the toolchain that builds the crate: the target is added to
# the toolchain that rustup picks inside libs/azci-tools, which is the one that cargo picks in each crate folder.
if needs program "$@"; then
  command -v rustup >/dev/null || { echo "rustup is missing: a program of this checkout is built for wasm32-wasip1 and needs its target" >&2; exit 2; }
  (cd "$HERE" && rustup target add wasm32-wasip1)
fi

# A Rust program for WASIX is built by plain cargo with the rustc of the pinned archive (azci_wasix_rust in pins.sh compares its sha256 before it unpacks it).
# `cargo wasix download-toolchain` is not used: it takes what lies under the name of a tag, and the tools that this compiler makes get our signature.
# The build scripts run on this machine and need a linker.
if wasix_rust "$@"; then
  if ! command -v ld.lld >/dev/null && ! command -v wasm-ld >/dev/null; then
    if command -v rustc >/dev/null; then
      _azci_sysroot="$(rustc --print sysroot 2>/dev/null || true)"
      _azci_lld_dir="$(find "$_azci_sysroot/lib/rustlib" -type d -name gcc-ld 2>/dev/null | head -n 1 || true)"
      if [ -n "$_azci_lld_dir" ] && { [ -x "$_azci_lld_dir/ld.lld" ] || [ -x "$_azci_lld_dir/wasm-ld" ]; }; then
        export PATH="$_azci_lld_dir:$PATH"
      fi
    fi
  fi
  { command -v ld.lld >/dev/null || command -v wasm-ld >/dev/null; } || { echo "ld.lld or wasm-ld is missing: install the lld package of this distribution, and the run prints its version" >&2; exit 2; }
  { ld.lld --version || wasm-ld --version; } 2>/dev/null | head -n 1
  azci_wasix_rust "$OUT/wasix-toolchain" || exit 2
  "$AZCI_WASIX_RUSTC" --version
fi

# A Go program for WASIX is built with the official Go of "go_build" (the archive of go.dev for this machine, by its sha256). Its standard library
# has no child processes and no outgoing sockets on wasip1; the patches of "go_build" (go-wasip1/) add them on the calls of WASIX. The build of the
# first row applies them (build_go).
if needs go "$@" || needs go_toolchain "$@"; then
  azci_has_pin go_build || { echo "no Go is pinned for this machine ($(uname -sm)): the tools that are written in Go cannot be built here" >&2; exit 2; }
  rm -rf "${OUT:?}/go"
  mkdir -p "$OUT/go"
  fetch_pin go_build "$OUT/go.tar.gz"
  tar -xzf "$OUT/go.tar.gz" -C "$OUT/go"
fi

# A C program needs wasixcc, which brings its own clang and sysroot. The patched Wasmer's
# smoke test compiles a reproduction with it (on a machine that has a wasixcc pin: Linux x86_64, Linux aarch64, macOS arm64).
need_cc=0
{ needs source "$@" || wasix_rust "$@" || needs perl_tree "$@" || needs sysroot "$@"; } && need_cc=2 # the build of a tool needs it
[ "$need_cc" = 0 ] && azci_has_pin wasixcc && needs wasixcc "$@" && need_cc=1 # only its own smoke test
if [ "$need_cc" != 0 ]; then
  if ! azci_has_pin wasixcc; then
    echo "no wasixcc pinned for this machine ($(uname -sm)): the tools that are built from C or Rust cannot be built here" >&2
    exit 2
  fi
  mkdir -p "$OUT/wasixcc/dl" "$OUT/wasixcc/bin"
  fetch_pin wasixcc "$OUT/wasixcc/wasixcc.tar.gz"
  tar -xzf "$OUT/wasixcc/wasixcc.tar.gz" -C "$OUT/wasixcc/dl"
  "$(find "$OUT/wasixcc/dl" -type f -name wasixccenv | head -n 1)" install-executables "$OUT/wasixcc/bin"
  PATH="$OUT/wasixcc/bin:$PATH"
  # its clang, binaryen and sysroots from pinned release assets, not `wasixccenv download-all` (which takes the newest release of each)
  . "$HERE/pin_wasixcc.sh"
  azci_pin_wasixcc "$OUT/wasixcc/toolchain"
  # a row with "wasixcc_pin": "<line>" (azlin1, azlin2, ...) builds against the sysroots of that line (the store rows wasix-sysroot-<line>); the
  # others keep the release ones
  for line in $(pin_lines "$@"); do azci_pin_wasixcc_line "$line" "$OUT/wasixcc/$line"; done
fi

INGEST_ENGINE="$ENGINE" OUT="$OUT" HERE="$HERE" REPO="$REPO" python3 - "$@" <<'PY'
import contextlib, functools, gzip, hashlib, http.client, importlib.util, io, json, os, pathlib, re, shlex, shutil, signal, subprocess, sys, tarfile, tempfile, threading, time
import urllib.request

HERE, REPO, OUT = (pathlib.Path(os.environ[k]) for k in ("HERE", "REPO", "OUT"))
WASMER = os.environ["WASMER"]
ENGINE = json.loads(os.environ.pop("INGEST_ENGINE"))  # taken out, so that no build sees it
spec = json.loads((HERE / "tools.json").read_text())
wanted = sys.argv[1:]


NPM_TIME = 499162500  # 1985-10-26 08:15:00 UTC: the time that npm gives every file of a package


def fix_times(folder):
    """A package file keeps the time of every file and folder in it. A folder that was just made has the time of now, so two builds of one package gave
    two files (run 49320621129: six folder times and the two 32-byte hashes that cover them). Every entry gets the time that npm gives its files."""
    for root, dirs, files in os.walk(folder):
        for name in dirs + files:
            os.utime(os.path.join(root, name), (NPM_TIME, NPM_TIME), follow_symlinks=False)
    os.utime(folder, (NPM_TIME, NPM_TIME))


def data_filter(member, path):
    """tarfile.data_filter, with the target of a relative symlink read from the folder of the link. Python 3.10.12 (Ubuntu 22.04) reads it from the
    folder it unpacks to, and refuses links that stay inside it (perl-cross: cnf/diffs/cperl-5.24.0/... -> ../perl5-5.22.3/...)."""
    if not member.issym():
        return tarfile.data_filter(member, path)
    target = os.path.normpath(os.path.join(os.path.dirname(member.name), member.linkname))
    if os.path.isabs(member.linkname) or os.path.isabs(target) or target.split(os.sep)[0] == "..":
        raise RuntimeError(f"{member.name!r} links to {member.linkname!r}, which is outside of the unpacked folder")
    return tarfile.tar_filter(member, path)


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


class TookTooLong(RuntimeError):
    """A program did not end within its time limit, and it was stopped."""


KEEP = 16 << 20  # the bytes of an output that are kept: the last ones, where the error of a build is


def command(args, timeout=1800, check=False, text=False, **more):
    """Runs a program without input and returns its exit status, stdout and stderr, as subprocess.run does. Both outputs are read at the same time, so a
    program that writes much to one of them goes on, and the last 16 MB of each are kept. The program gets a session of its own: when it takes longer than
    `timeout` seconds, it is stopped together with every process that it started (a build line is a bash that has started make and compilers).
    With check=True another status than 0 raises an error with the end of the output."""
    said = " ".join(map(str, args))[:200]
    p = subprocess.Popen(args, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True, **more)
    kept = bytearray(), bytearray()

    def read(stream, into):
        for block in iter(lambda: stream.read1(1 << 16), b""):
            into += block
            if len(into) > 2 * KEEP:
                del into[:-KEEP]

    readers = [threading.Thread(target=read, args=pair, daemon=True) for pair in zip((p.stdout, p.stderr), kept)]
    for one in readers:
        one.start()
    try:
        p.wait(timeout)
    except subprocess.TimeoutExpired:
        with contextlib.suppress(ProcessLookupError, PermissionError):
            os.killpg(p.pid, signal.SIGKILL)
        p.wait()
        raise TookTooLong(f"no end after {timeout} s, stopped: {said}") from None
    for one in readers:
        one.join(30)  # a process that the program left behind can keep its output open: what was read until then is taken
    out, err = (bytes(b[-KEEP:]) for b in kept)
    if check and p.returncode:
        raise RuntimeError(f"exit {p.returncode}: {said}\n{(out + err).decode('utf-8', 'replace')[-4000:]}")
    if text:
        out, err = out.decode("utf-8", "replace"), err.decode("utf-8", "replace")
    return subprocess.CompletedProcess(args, p.returncode, out, err)


def run(args, timeout=900):
    """(ok, output) of one command; a timeout is a failure."""
    try:
        p = command(args, timeout=timeout)
    except TookTooLong:
        return False, f"timeout after {timeout} s"
    return p.returncode == 0, (p.stdout + p.stderr).decode("utf-8", "replace")


def run_exit(args, want):
    """Like run, but ok when the command ends with exit code `want`."""
    try:
        p = command(args, timeout=900)
    except TookTooLong:
        return False, "timeout after 900 s"
    return p.returncode == want, (p.stdout + p.stderr).decode("utf-8", "replace")


_NETLESS = []  # one entry once netless() has looked: a prefix, or None


def netless():
    """The prefix that takes the network from a command: sudo, a new network namespace and a Wasmer folder of its own (the files that root writes must not
    land in the cache of the user). None where this machine cannot do it, or AZCI_NETLESS=0."""
    if not _NETLESS:
        prefix = None
        if os.environ.get("AZCI_NETLESS") != "0" and shutil.which("unshare") and shutil.which("sudo") \
                and command(["sudo", "-n", "unshare", "-n", "true"]).returncode == 0:
            home = tempfile.mkdtemp(prefix="azci-netless-")
            prefix = ["sudo", "-n", "unshare", "-n", "--", "env", f"WASMER_DIR={home}", f"WASMER_CACHE_DIR={home}/cache", f"HOME={home}",
                      f"PATH={os.environ.get('PATH', '')}"]
        _NETLESS.append(prefix)
    return _NETLESS[0]


@functools.lru_cache(maxsize=None)
def without_network():
    """The prefix for a step that builds foreign code: its sources were compared with their digests before, and what it would load now nobody compared.
    So the step gets a network of its own with nothing in it, and stays the user that it is. (netless() is for a smoke test, which may run as root; a
    build may not, because some configure scripts and the owner of a file in an archive depend on the user.)
    A machine that has no network already needs no prefix. One that cannot take it away stops the build."""
    if NETWORKS.is_dir() and {n.name for n in NETWORKS.iterdir()} <= {"lo"}:
        return []
    user, group = str(os.getuid()), str(os.getgid())
    for way in (["sandbox-exec", "-p", "(version 1)(allow default)(deny network*)"],  # macOS
                ["unshare", "--map-current-user", "--net", "--"],  # Ubuntu 24.04 allows a user namespace only to root
                ["sudo", "-n", "-E", "unshare", "--net", "--", "setpriv", "--reuid", user, "--regid", group, "--init-groups", "--"]):
        if shutil.which(way[0]) and command([*way, "true"]).returncode == 0:
            return way
    raise RuntimeError("this machine cannot take the network from a build: neither a user namespace (unshare) nor sudo without a password is allowed here")


def fetch_crates(folder, env):
    """Loads the crates of the Cargo.lock in `folder`; cargo compares each with its checksum there and runs none of them. `env` then says that there is no network."""
    p = command(["cargo", "fetch", "--locked"], cwd=folder, env=env, timeout=1800)
    if p.returncode:
        print((p.stdout + p.stderr).decode("utf-8", "replace")[-4000:], flush=True)
        raise RuntimeError("cargo fetch --locked failed")
    env["CARGO_NET_OFFLINE"] = "true"


def build_step(args, env, **more):
    """command() for a step that builds foreign code, without the network. sudo sets a PATH of its own, so `env` gives it back."""
    prefix = without_network()
    return command([*prefix, *(["env", f"PATH={env['PATH']}"] if prefix[:1] == ["sudo"] else []), *args], env=env, **more)


NETWORKS = pathlib.Path("/sys/class/net")  # Linux names the networks of this machine here

DOWNLOAD_TRIES = 5  # a source is fetched once per run; one answer of a mirror that fails must not lose the whole row


def get_bytes(url, path):
    """The bytes at url into path. A failure is tried again after 2, 4, 8 and 16 seconds (the pause doubles; AZCI_DOWNLOAD_PAUSE sets the first one, at most 10 seconds),
    and every failed try is printed with its reason, so that the log says why a row was lost. The last failure is raised."""
    try:
        pause = min(float(os.environ.get("AZCI_DOWNLOAD_PAUSE", "2")), 10.0)
    except ValueError:
        pause = 2.0
    for attempt in range(1, DOWNLOAD_TRIES + 1):
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "azci-ingest"})
            with urllib.request.urlopen(req, timeout=300) as r, open(path, "wb") as f:
                shutil.copyfileobj(r, f)
            return
        except (OSError, http.client.HTTPException) as e:
            print(f"download {url}: try {attempt} of {DOWNLOAD_TRIES} failed: {type(e).__name__}: {e}", flush=True)
            if attempt == DOWNLOAD_TRIES:
                raise RuntimeError(f"{url}: the download failed {DOWNLOAD_TRIES} times, the last time with {type(e).__name__}: {e}") from e
            time.sleep(pause * (2 ** (attempt - 1)))


def download(url, path, digest):
    """The file at url, if it has the digest of tools.json: a sha256, or a sha512 as npm gives."""
    kind = "sha512" if len(digest) == 128 else "sha256"

    def got():
        h = hashlib.new(kind)  # not hashlib.file_digest: Ubuntu 22.04 has Python 3.10
        with open(path, "rb") as f:
            for block in iter(lambda: f.read(1 << 20), b""):
                h.update(block)
        return h.hexdigest()

    if not path.exists() or got() != digest:
        get_bytes(url, path)
    if got() != digest:
        raise RuntimeError(f"{url}: {kind} is {got()}, tools.json says {digest}")
    return path


def sysroot_row(t):
    """A row of a line of wasix-libc sysroots (wasix-sysroot-<line>): its "sysroot" is a table. (rustc-cross has a "sysroot" note, a string.)"""
    return isinstance(t.get("sysroot"), dict)


def provenance(t):
    """Where the tool comes from and what we changed on it. No patches means the original."""
    if "go" in t:  # the pinned commit, built with the standard library of the pinned Go release, which has patches of ours too
        pins = spec["go_build"]
        base = dict(t["base"], overlay={"repo": pins["source_url"], "ref": "go" + pins["version"], "commit": None})
    elif "go_toolchain" in t:
        pins = spec["go_build"]
        base = {"repo": pins["source_url"], "ref": "go" + pins["version"], "commit": None}
    elif "base" in t:
        base = t["base"]
    elif "crate" in t or "program" in t or "wasix_program" in t:  # our own crate, built from this checkout
        if os.environ.get("AZCI_REPO_COMMIT"):
            commit = os.environ["AZCI_REPO_COMMIT"].strip()
            if not re.fullmatch(r"[0-9a-f]{40}", commit):
                raise RuntimeError(f"AZCI_REPO_COMMIT is not a commit (40 hex digits): {commit[:60]!r}")
            if (REPO / ".git").exists():
                head = command(["git", "rev-parse", "HEAD"], cwd=REPO, text=True, check=True).stdout.strip()
                if head != commit:
                    raise RuntimeError(f"AZCI_REPO_COMMIT is {commit} and this checkout is at {head}")
            branch = os.environ.get("AZCI_REPO_BRANCH", "HEAD").strip() or "HEAD"
        else:
            git = lambda *a: command(["git", *a], cwd=REPO, text=True, check=True).stdout.strip()
            commit, branch = git("rev-parse", "HEAD"), git("rev-parse", "--abbrev-ref", "HEAD")
        base = {"repo": "https://github.com/fschutt/azul", "ref": commit if branch == "HEAD" else branch, "commit": commit}
    elif sysroot_row(t):  # the tag archive of wasix-libc
        source = t["sysroot"]["source"]
        base = {"repo": source["url"], "ref": source["tag"], "commit": source["commit"]}
    elif "perl_tree" in t:  # the perl release, with perl-cross unpacked over it
        pins = spec["perl_build"]
        base = {"repo": pins["perl_url"], "ref": pins["perl_version"], "commit": None, "overlay": {"repo": pins["cross_url"], "ref": pins["cross_version"], "commit": pins["cross_commit"]}}
    elif "ca" in t:
        base = {"repo": t["ca"]["url"], "ref": t["version"], "commit": None}
    else:  # a release archive, or a ready package, as pinned by its sha256
        base = {"repo": (t.get("source") or t.get("archive") or t)["url"], "ref": t["version"], "commit": None}
    patches = t.get("patches", [])
    for p in t.get("build_patches", []):  # the build script of the row applies these itself (a row that unpacks its sources itself)
        if hashlib.sha384((REPO / p["file"]).read_bytes()).hexdigest() != p["sha384"]:
            raise RuntimeError(f"{p['file']}: it is not the patch that tools.json records")
        patches = patches + [p]
    if "go" in t:  # the modules and the standard library are compiled into the program: their patches change it as its own do
        of_modules = [{**{k: m[k] for k in ("file", "sha384", "upstream")}, "why": f"{m['module']} {m['version']}: {m['why']}"} for m in t.get("module_patches", [])]
        patches = patches + of_modules + spec["go_build"]["patches"]
    if "go_toolchain" in t:
        patches = spec["go_build"]["patches"] + patches
    if patches and not ("go_toolchain" in t or "base" in t or "source" in t or "perl_tree" in t or sysroot_row(t)):
        raise RuntimeError("tools.json gives patches to a tool that is not built from source")
    # a file of ours that goes into a package built from an archive has its own list: it is a file of this project, and a patch changes a program of somebody else
    record = {"base": base, "patches": patches}
    if t.get("crate_patches"):  # crates.io crates of the program's Cargo.lock, patched by build_cargo (patch_crates)
        record["crate_patches"] = [{k: c.get(k, "") for k in ("crate", "version", "file", "sha384", "upstream", "why")} for c in t["crate_patches"]]
    if t.get("added"):
        record["added"] = [{"file": a["file"], "sha384": a["sha384"], "to": a["to"], "why": a["why"]} for a in t["added"]]
    if "publisher" in t:  # a package of a third party: who published it, which license, which upstream source
        record["publisher"] = t["publisher"]
    return record


def apply_patches(t, folder, patches=None):
    """Applies the tool's patches in order (or the given ones). One that no longer fits stops the build."""
    for p in t.get("patches", []) if patches is None else patches:
        path = REPO / p["file"]
        got = hashlib.sha384(path.read_bytes()).hexdigest()
        if got != p["sha384"]:
            raise RuntimeError(f"{p['file']}: its sha384 is {got}, tools.json records {p['sha384']}")
        # The ceiling keeps git from taking a plain folder for part of our repository, where
        # it would skip the patch and report success.
        env = dict(os.environ, GIT_CEILING_DIRECTORIES=str(folder.resolve().parent))
        r = command(["git", "apply", "--verbose", str(path)], cwd=folder, env=env, text=True)
        if r.returncode or "Skipped patch" in r.stderr:
            hint = (f"If upstream has the fix ({p['upstream']}), delete its entry in tools.json."
                    if p["upstream"] else "This patch is ours alone: rebase it on the new base.")
            raise RuntimeError(f"PATCH DOES NOT APPLY: {p['file']} on {t['name']} {t['version']}. {hint}\n{r.stderr}")
        print(f"  applied {p['file']}", flush=True)


def build_native(t):
    """A program for this machine, or for AZCI_TARGET when its build line knows that, from a pinned git commit plus our patches. The lines in "fetch" load
    what the build needs and compare it with its digests; those in "build" run foreign code and have no network (build_step)."""
    base, src = t["base"], OUT / "work" / t["name"]
    if not src.exists():
        command(["git", "clone", "-q", "--depth", "1", "--recurse-submodules", "--shallow-submodules",
                        "--branch", base["ref"], base["repo"], str(src)], check=True)
    git = lambda *a: command(["git", "-C", str(src), *a], text=True, check=True).stdout.strip()
    git("checkout", "-q", "--force", base["commit"])  # undoes the patches of an earlier run
    git("clean", "-fdq")  # and takes away the files they made
    git("submodule", "update", "-q", "--init", "--recursive", "--force")  # and those in a submodule (lib/napi of Wasmer)
    if git("rev-parse", "HEAD") != base["commit"]:
        raise RuntimeError(f"{src} is not at the pinned commit {base['commit']}")
    apply_patches(t, src)
    target = REPO / "target" / f"azci-{t['name']}"
    env = dict(os.environ, CARGO_TARGET_DIR=str(target), AZCI_TOOLS=str(REPO / "libs/azci-tools"))
    for start, line in [(command, line) for line in t.get("fetch", [])] + [(build_step, line) for line in t["build"]]:
        p = start(["bash", "-ec", line], cwd=src, env=env, timeout=3600)
        if p.returncode:
            print((p.stdout + p.stderr).decode("utf-8", "replace")[-4000:], flush=True)
            raise RuntimeError(f"build line failed: {line}")
    rustc = command(["rustc", "-vV"], cwd=src, text=True, check=True).stdout
    t["target"] = os.environ.get("AZCI_TARGET") or next(l.split()[1] for l in rustc.splitlines() if l.startswith("host:"))
    path = OUT / "files" / f"{t['name']}-{t['version']}-{t['target']}"
    shutil.copy(target / t["binary"], path)
    return path


CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"


def lock_packages(text):
    """The [[package]] entries of a Cargo.lock, each as a dict of its keys name, version, source and checksum (Python 3.10 has no tomllib)."""
    return [dict(re.findall(r'^(name|version|source|checksum) = "([^"]*)"$', block, re.M)) for block in text.split("[[package]]")[1:]]


def wasix_env(target, *rustflags):
    """What plain cargo needs to build for WASIX: the rustc of the pinned archive (AZCI_WASIX_RUSTC), the C library and the C compiler of wasixcc, and the
    folder that it writes to. `rustflags`: more flags for rustc. A program with a dependency of crate-type cdylib (rpm-version; pep440_rs of ruff) needs
    "-C", "link-arg=-lc": cargo builds that dependency as a cdylib too, and a cdylib finds the libc of the sysroot only through this flag."""
    sysroot = command(["wasixccenv", "print-sysroot"], text=True, check=True).stdout.split()[-1]
    libc = sorted(pathlib.Path(sysroot).rglob("libc.a"))[0]
    stubs = OUT / "work" / "stubs"  # a program that links `setjmp` as a library: WASIX has it in libc
    stubs.mkdir(parents=True, exist_ok=True)
    if not (stubs / "libsetjmp.a").exists():
        command(["wasixar", "rc", str(stubs / "libsetjmp.a")], check=True)
    flags = ["--cfg", 'target_env="p1"', "-Aexplicit_builtin_cfgs_in_flags", "-L", str(libc.parent), "-L", str(stubs), *rustflags]
    return dict(os.environ, RUSTC=os.environ["AZCI_WASIX_RUSTC"], RUSTC_BOOTSTRAP="1", WASI_SYSROOT=sysroot, CARGO_TARGET_DIR=str(target),
                CC_wasm32_wasmer_wasi="wasixcc", AR_wasm32_wasmer_wasi="wasixar", CARGO_TARGET_WASM32_WASMER_WASI_RUSTFLAGS=" ".join(flags))


def patch_crates(t, src, env):
    """"crate_patches": [{"crate", "version", "file", "sha384", "upstream", "why"}], one crates.io crate of the program's Cargo.lock per entry, changed by
    our patch. build_cargo has loaded every crate of the lock before, and cargo has checked each against its checksum there. Each patched crate's .crate
    file is checked against the lock once more, unpacked next to the checkout, patched, and given to cargo as [patch.crates-io] on its command
    line, so Cargo.toml stays as upstream has it. Returns those cargo arguments."""
    entries = t.get("crate_patches", [])
    if not entries:
        return []
    lock = lock_packages((src / "Cargo.lock").read_text())
    home = pathlib.Path(env.get("CARGO_HOME") or pathlib.Path.home() / ".cargo")
    top = src.parent / (t["name"] + "-crates")  # outside the checkout, or cargo takes a crate for a member of its workspace
    shutil.rmtree(top, ignore_errors=True)
    top.mkdir(parents=True)
    args = []
    for c in entries:
        name, version = c["crate"], c["version"]
        locked = [x for x in lock if x.get("name") == name and x.get("version") == version]
        if len(locked) != 1 or locked[0].get("source") != CRATES_IO or not locked[0].get("checksum"):
            have = ", ".join(x.get("version", "?") for x in lock if x.get("name") == name) or "none"
            raise RuntimeError(f"crate_patches {name} {version}: Cargo.lock has no crates.io entry of that version with a checksum (versions in the lock: {have})")
        crates = sorted(home.glob(f"registry/cache/*/{name}-{version}.crate"))
        good = [f for f in crates if sha256(f) == locked[0]["checksum"]]
        if not good:
            raise RuntimeError(f"crate_patches {name} {version}: no fetched .crate has the lock's sha256 {locked[0]['checksum']} ({len(crates)} found)")
        prefix = f"{name}-{version}/"
        with tarfile.open(good[0], "r:gz") as tar:
            for m in tar.getmembers():
                parts = pathlib.PurePosixPath(m.name).parts
                if not (m.isfile() or m.isdir()) or m.name.startswith("/") or ".." in parts or not (m.name + "/").startswith(prefix):
                    raise RuntimeError(f"crate_patches {name} {version}: the .crate holds {m.name!r}")
            tar.extractall(top)
        dest = top / f"{name}-{version}"
        apply_patches(t, dest, [c])
        args += ["--config", f"patch.crates-io.{name}.path={json.dumps(str(dest))}"]
    return args


def build_cargo(t):
    """A Rust program for WASIX: the pinned commit, our patches, then plain cargo with the rustc of the pinned archive. (cargo wasix would swap crates.io
    for a registry of older crates.) `cargo fetch --locked` loads the crates of the program's own Cargo.lock and compares each with its checksum there;
    the build after it has no network (build_step).
    "cargo": {"args": [cargo arguments], "bin": the program, "rustflags": [more flags for rustc] (optional, see wasix_env)}; "crate_patches" (optional):
    see patch_crates."""
    # outside our repository, or cargo takes the folder for a member of our workspace
    base, src = t["base"], pathlib.Path(os.environ["AZCI_WORK"]) / "cargo" / t["name"]
    if not src.exists():
        src.parent.mkdir(parents=True, exist_ok=True)
        command(["git", "clone", "-q", "--filter=blob:none", base["repo"], str(src)], check=True)
    git = lambda *a: command(["git", "-C", str(src), *a], text=True, check=True).stdout.strip()
    git("checkout", "-q", "--force", base["commit"])
    if git("rev-parse", "HEAD") != base["commit"]:
        raise RuntimeError(f"{src} is not at the pinned commit {base['commit']}")
    git("clean", "-q", "-fd")
    apply_patches(t, src)
    for pin in ("rust-toolchain.toml", "rust-toolchain"):  # the WASIX rustc, not the project's pin
        if (src / pin).exists():
            (src / pin).rename(src / (pin + ".off"))
    env = wasix_env(REPO / "target" / f"azci-{t['name']}", *t["cargo"].get("rustflags", []))
    fetch_crates(src, env)
    patched = patch_crates(t, src, env)
    if not patched:  # a patched crate changes its line in the lock file, so --locked would refuse the build of such a program
        patched = ["--locked"]
    p = build_step(["cargo", "build", "--release", "--target", "wasm32-wasmer-wasi", *patched, *t["cargo"]["args"]], cwd=src, env=env, timeout=3600)
    if p.returncode:
        print((p.stdout + p.stderr).decode("utf-8", "replace")[-4000:], flush=True)
        raise RuntimeError("cargo build failed")
    out = pathlib.Path(env["CARGO_TARGET_DIR"]) / "wasm32-wasmer-wasi" / "release" / (t["cargo"]["bin"] + ".wasm")
    path = OUT / "files" / f"{t['name']}-{t['version']}.wasm"
    shutil.copyfile(out, path)
    if "manifest" in t:  # a package with one command per name, as a multi-call program needs
        work = OUT / "work" / (t["name"] + "-package")
        work.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(out, work / (t["cargo"]["bin"] + ".wasm"))
        (work / "wasmer.toml").write_text("\n".join(t["manifest"]) + "\n")
        fix_times(work)
        path = OUT / "files" / f"{t['name']}-{t['version']}.webc"
        ok, log = run([WASMER, "package", "build", "--out", str(path), str(work)])
        if not ok:
            raise RuntimeError(f"wasmer package build failed: {log[-1500:]}")
    return path


def go_root():
    """The folder of the pinned Go with the patches of "go_build" in its standard library. ingest.sh unpacks it anew for each run; the first row that
    needs it applies the patches."""
    root, done = OUT / "go" / "go", OUT / "go" / "patched"
    if not done.exists():
        pins = spec["go_build"]
        have = (root / "VERSION").read_text().split()[0]
        if have != "go" + pins["version"]:
            raise RuntimeError(f"the Go archive holds {have}, tools.json says go{pins['version']}")
        apply_patches({"name": "go_build", "version": pins["version"]}, root, pins["patches"])
        done.touch()
    return root


def patch_modules(t, folder, work, go, env):
    """"module_patches": [{"module", "version", "file", "sha384", "upstream", "why"}], one module of the program's go.mod per entry, changed by our patch.
    `go mod download` has checked the module against go.sum. A copy of it gets the patch, and a copy of go.mod outside the checkout names that copy, so
    go.mod stays as upstream has it. Returns the arguments of go build for it."""
    entries = t.get("module_patches", [])
    if not entries:
        return []
    top = work / "modules" / t["name"]
    shutil.rmtree(top, ignore_errors=True)
    top.mkdir(parents=True)
    modfile = top / "go.mod"  # go takes the go.sum next to it
    shutil.copyfile(folder / "go.mod", modfile)
    shutil.copyfile(folder / "go.sum", top / "go.sum")
    for i, m in enumerate(entries):
        def ask(*args):
            p = command([go, *args], cwd=folder, env=dict(env, GOPROXY="off"), text=True, timeout=600)
            if p.returncode:
                raise RuntimeError(f"module_patches {m['module']}: go {args[0]}: {(p.stdout + p.stderr)[-600:]}")
            return p.stdout.strip()
        used, _, source = ask("list", "-m", "-f", "{{.Version}} {{.Dir}}", m["module"]).partition(" ")
        if used != m["version"] or not source:
            raise RuntimeError(f"module_patches {m['module']} {m['version']}: go.mod selects {used or 'no version'}")
        copy = top / str(i)
        shutil.copytree(source, copy)
        for root, _, files in os.walk(copy):  # the module cache is read-only
            os.chmod(root, 0o755)
            for name in files:
                os.chmod(os.path.join(root, name), 0o644)
        apply_patches(t, copy, [m])
        # the program carries this path: a relative one gives the same bytes on every machine
        ask("mod", "edit", f"-replace={m['module']}@{m['version']}={os.path.relpath(copy, folder)}", str(modfile))
    return [f"-modfile={modfile}"]


def build_go(t):
    """A Go program for WASIX: the pinned commit, our patches, then `go build` for wasip1 with the Go of "go_build". "go": {"package": the folder of the
    program, "flags": [more flags of go build] (optional; check.py knows the ones allowed), "dir": the folder of its go.mod (optional)};
    "module_patches" (optional): see patch_modules.
    go.sum of the commit pins every module; one that it lacks stops the build (-mod=readonly), and the build itself has no network (build_step).
    The environment is a fixed one (go_env)."""
    base, work = t["base"], pathlib.Path(os.environ["AZCI_WORK"]) / "go"
    src = work / "src" / t["name"]
    root = go_root()
    if not src.exists():
        src.parent.mkdir(parents=True, exist_ok=True)
        command(["git", "clone", "-q", "--filter=blob:none", base["repo"], str(src)], check=True)
    git = lambda *a: command(["git", "-C", str(src), *a], text=True, check=True).stdout.strip()
    git("checkout", "-q", "--force", base["commit"])
    if git("rev-parse", "HEAD") != base["commit"]:
        raise RuntimeError(f"{src} is not at the pinned commit {base['commit']}")
    git("clean", "-q", "-fdx")
    apply_patches(t, src)
    env = go_env(root, work)
    go, folder = str(root / "bin" / "go"), src / t["go"].get("dir", ".")
    path = OUT / "files" / f"{t['name']}-{t['version']}.wasm"

    def step(what, *args, start=command, **more):
        p = start([go, *args], cwd=folder, env=dict(env, **more), timeout=3600)
        if p.returncode:
            print((p.stdout + p.stderr).decode("utf-8", "replace")[-4000:], flush=True)
            raise RuntimeError(f"{what} failed")

    step("go mod download", "mod", "download")
    step("go mod verify", "mod", "verify")
    step("go build", "build", "-trimpath", "-buildvcs=false", *patch_modules(t, folder, work, go, env), *t["go"].get("flags", []), "-o", str(path), t["go"]["package"],
         start=build_step, GOOS="wasip1", GOARCH="wasm", GOPROXY="off")
    return path


def go_env(root, work):
    """The fixed environment of a Go build: no setting of the machine (GOFLAGS, GOPRIVATE, a go.work, another toolchain) reaches it."""
    env = {k: v for k, v in os.environ.items() if not k.startswith(("GO", "CGO_")) }
    env.update(GOROOT=str(root), GOPATH=str(work / "path"), GOCACHE=str(work / "cache"), GOENV="off", GOWORK="off", GOTOOLCHAIN="local", GOFLAGS="-mod=readonly",
               GOPROXY="https://proxy.golang.org", GOSUMDB="sum.golang.org", CGO_ENABLED="0")
    return env


def build_go_toolchain(t):
    """The Go toolchain for WASIX: the source release of go.dev with the patches of "go_build" and of the row, and its commands built for wasip1 by the Go
    of "go_build". "go_toolchain": {"tools": [the commands of pkg/tool]}. The folder src of the package is the one of the source archive, without test files; the
    files that only the release archive has (written by the build of Go) come from there, and a file that both have must be the same in both."""
    pins, work = spec["go_build"], pathlib.Path(os.environ["AZCI_WORK"]) / "go"
    own = work / "toolchain"
    shutil.rmtree(own, ignore_errors=True)
    own.mkdir(parents=True)
    with tarfile.open(download(pins["source_url"], own / "source.tar.gz", pins["source_sha256"])) as tar:
        tar.extractall(own, filter="data")
    source, root = own / "go", own / "goroot"
    apply_patches({"name": t["name"], "version": t["version"]}, source, pins["patches"])
    apply_patches(t, source)
    shutil.copytree(go_root(), root)
    apply_patches(t, root)
    for f in (p for p in (source / "src").rglob("*") if p.is_file()):
        twin = root / f.relative_to(source)
        if twin.exists() and sha256(twin) != sha256(f):
            raise RuntimeError(f"{f.relative_to(source)}: the source archive and the release archive of Go differ")
        if not twin.exists() and "testdata" not in f.parts:
            raise RuntimeError(f"{f.relative_to(source)}: the release archive of Go does not have it")
    tree = own / "tree"
    tools = tree / "pkg" / "tool" / "wasip1_wasm"
    tools.mkdir(parents=True)
    (tree / "bin").mkdir()
    env = dict(go_env(root, work), GOOS="wasip1", GOARCH="wasm", GOPROXY="off", GOFLAGS="")
    for out, link, names in ((tree / "bin", "-s -w -X runtime.defaultGOROOT=/goroot", ["go", "gofmt"]), (tools, "-s -w", t["go_toolchain"]["tools"])):
        p = build_step([str(root / "bin" / "go"), "build", "-trimpath", "-buildvcs=false", f"-ldflags={link}", "-o", str(out) + "/", *("cmd/" + n for n in names)],
                           cwd=root / "src", env=env, timeout=3600)
        if p.returncode:
            print((p.stdout + p.stderr).decode("utf-8", "replace")[-4000:], flush=True)
            raise RuntimeError("go build of the toolchain failed")
    for name in ("src", "lib"):
        shutil.copytree(root / name, tree / name, ignore=shutil.ignore_patterns("testdata", "*_test.go"))
    shutil.copytree(root / "pkg" / "include", tree / "pkg" / "include")
    for name in ("VERSION", "LICENSE", "PATENTS"):
        shutil.copyfile(root / name, tree / name)
    for a in t["added"]:
        data = (REPO / a["file"]).read_bytes()
        if hashlib.sha384(data).hexdigest() != a["sha384"]:
            raise RuntimeError(f"{a['file']}: its sha384 is not the one of tools.json")
        (tree / a["to"]).write_bytes(data)
    path = pack_tree(t, own, tree, "goroot")
    shutil.rmtree(own)
    return path


def smoke_go_toolchain(t, path):
    """A go command must fail when the work it started failed: "smoke": {"cases": <file>}, run by go-wasip1/prove-exit.py, in the engine only."""
    s, scratch = t["smoke"], OUT / "tmp" / t["name"]
    shutil.rmtree(scratch, ignore_errors=True)
    scratch.mkdir(parents=True)
    engine = ["run", "--volume", "{work}:/w", "--volume", "{tmp}:/tmp", "--cwd", "/w"]
    ok, out = run([sys.executable, "-I", str(HERE / "go-wasip1" / "prove-exit.py"), str(HERE / s["cases"]), str(scratch), "--engine", WASMER, *engine, str(path), "--"], timeout=1800)
    print(out[-4000:], flush=True)
    shutil.rmtree(scratch, ignore_errors=True)
    return ok and s["expect"] in out, {"smoke": f"libs/azci-tools/go-wasip1/prove-exit.py libs/azci-tools/{s['cases']} <scratch> --engine wasmer {shlex.join(engine)} {path.name} --"}


def build_program(t):
    """A Rust program of this checkout for wasm32-wasip1: the crate has its own workspace and its own Cargo.lock,
    and cargo builds it with --locked. "program": {"crate": the folder, "bin": the program}."""
    crate = REPO / t["program"]["crate"]
    target = OUT / "work" / ("target-" + t["name"])
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    fetch_crates(crate, env)
    p = build_step(["cargo", "build", "--release", "--locked", "--target", "wasm32-wasip1"], cwd=crate, env=env, timeout=1800)
    if p.returncode:
        print((p.stdout + p.stderr).decode("utf-8", "replace")[-4000:], flush=True)
        raise RuntimeError("cargo build failed")
    out = target / "wasm32-wasip1" / "release" / (t["program"]["bin"] + ".wasm")
    path = OUT / "files" / f"{t['name']}-{t['version']}.wasm"
    shutil.copyfile(out, path)
    return path


def build_wasix_program(t):
    """A Rust program of this checkout for WASIX: the crate has its own workspace and its own Cargo.lock, and cargo
    builds it with --locked in the environment of wasix_env; the C code of its dependencies is compiled by wasixcc. "wasix_program": {"crate": the folder, "bin": the program}."""
    crate = REPO / t["wasix_program"]["crate"]
    target = OUT / "work" / ("target-" + t["name"])
    env = wasix_env(target, "-C", "link-arg=-lc")
    fetch_crates(crate, env)
    p = build_step(["cargo", "build", "--release", "--locked", "--target", "wasm32-wasmer-wasi"], cwd=crate, env=env, timeout=3600)
    if p.returncode:
        print((p.stdout + p.stderr).decode("utf-8", "replace")[-4000:], flush=True)
        raise RuntimeError("cargo build failed")
    out = target / "wasm32-wasmer-wasi" / "release" / (t["wasix_program"]["bin"] + ".wasm")
    path = OUT / "files" / f"{t['name']}-{t['version']}.wasm"
    shutil.copyfile(out, path)
    return path


def smoke_native(t, path):
    """The tool's own smoke script, run on the program that was just built."""
    s, program, scratch = t["smoke"], path, OUT / "tmp" / t["name"]
    runner = pathlib.Path(os.environ.get("AZCI_SYSROOTS", "")) / "bin" / f"run-{t['target'].split('-')[0]}"
    if os.environ.get("AZCI_TARGET") and runner.is_file():  # built for the other processor: qemu-user starts it
        scratch.mkdir(parents=True, exist_ok=True)
        program = scratch / "emulated"
        program.write_text(f"#!/bin/sh\nexec {shlex.quote(str(runner.resolve()))} {shlex.quote(str(path.resolve()))} \"$@\"\n")
        program.chmod(0o755)
    ok, out = run(["bash", str(HERE / s["script"]), str(program), str(scratch)], timeout=1800 if program is path else 7200)
    print(out[-3000:], flush=True)
    return ok and s["expect"] in out, {"smoke": f"bash libs/azci-tools/{s['script']} {path.name} <scratch>"}


def build_sysroot(t):
    """The sysroots of wasix-libc for wasixcc: the pinned tag with our patches, built by the script "sysroot"."build" (wasix-libc/build.sh) with the
    clang of pin_wasixcc.sh, over the release sysroots of that pin. Each sysroot must have its sha256 in "sysroot"."sha256" (two builds in two folders
    gave those bytes). The store keeps one file for a tool, so the file of the row is one tar of the sysroots (wasix-libc/bundle.py, in the order of
    "sha256"), and it must have the sha256 "sysroot"."bundle_sha256", which the pin of the line names."""
    s = t["sysroot"]
    work = pathlib.Path(os.environ["AZCI_WORK"]) / "sysroot" / t["name"]
    if work.exists():
        shutil.rmtree(work)
    (work / "out").mkdir(parents=True)
    source = download(s["source"]["url"], work / "source.tar.gz", s["source"]["sha256"])
    patches = []
    for p in t.get("patches", []):
        path = REPO / p["file"]
        got = hashlib.sha384(path.read_bytes()).hexdigest()
        if got != p["sha384"]:
            raise RuntimeError(f"{p['file']}: its sha384 is {got}, tools.json records {p['sha384']}")
        patches.append(str(path))
    env = dict(os.environ, AZCI_SYSROOT_SOURCE=str(source), AZCI_SYSROOT_PATCHES="\n".join(patches), AZCI_SYSROOT_WORK=str(work),
               AZCI_SYSROOT_OUT=str(work / "out"), AZCI_JOBS=os.environ.get("AZCI_JOBS") or str(min(os.cpu_count() or 2, 8)))
    p = build_step(["bash", str(HERE / s["build"])], env=env, timeout=5400)
    text = (p.stdout + p.stderr).decode("utf-8", "replace")
    print(text[-3000:], flush=True)
    if p.returncode:
        raise RuntimeError("the sysroot build failed")
    wrong = [f"{v} is {sha256(work / 'out' / f'{v}.tar.gz')}, tools.json says {want}" for v, want in s["sha256"].items()
             if sha256(work / "out" / f"{v}.tar.gz") != want]
    if wrong:
        raise RuntimeError("the sysroots are not the pinned bytes: " + "; ".join(wrong))
    path = OUT / "files" / f"{t['name']}-{t['version']}.tar"
    r = command(["python3", "-I", str(HERE / "wasix-libc" / "bundle.py"), str(work / "out"), str(path), t["name"], *s["sha256"]],
                       text=True)
    if r.returncode:
        raise RuntimeError(f"bundle.py failed: {r.stdout[-800:]}{r.stderr[-800:]}")
    if sha256(path) != s["bundle_sha256"]:
        raise RuntimeError(f"the tar of the sysroots is {sha256(path)}, tools.json says {s['bundle_sha256']}")
    shutil.rmtree(work)
    return path


def smoke_sysroot(t, path):
    """The script "sysroot"."smoke" (wasix-libc/smoke.sh) builds programs with wasixcc against the sysroots of the file and runs them under wasmer."""
    script, scratch = t["sysroot"]["smoke"], OUT / "tmp" / t["name"]
    if scratch.exists():
        shutil.rmtree(scratch)
    scratch.mkdir(parents=True)
    ok, out = run(["bash", str(HERE / script), str(path), str(scratch)], timeout=1800)
    print(out[-3000:], flush=True)
    return ok and t["smoke"]["expect"] in out, {"smoke": f"bash libs/azci-tools/{script} {path.name} <scratch>"}


def fetch(t):
    return download(t["url"], OUT / "files" / f"{t['name']}-{t['version']}.webc", t["sha256"])


def build_webc(t):
    """A package made of a published archive ("archive") and our wasmer.toml ("manifest").
    This machine unpacks the archive and packs its files again; the programs of the archive stay closed."""
    work = OUT / "work" / t["name"]
    work.mkdir(parents=True, exist_ok=True)
    a = t["archive"]
    archive = download(a["url"], work / a["url"].rsplit("/", 1)[1], a.get("sha512") or a["sha256"])
    with tarfile.open(archive) as tar:
        tar.extractall(work, filter=data_filter)
    for added in t.get("added", []):  # a file of ours, as its sha384 pins it, goes to the place the manifest reads it from
        source = REPO / added["file"]
        got = hashlib.sha384(source.read_bytes()).hexdigest()
        if got != added["sha384"]:
            raise RuntimeError(f"{added['file']}: its sha384 is {got}, tools.json records {added['sha384']}")
        target = work / added["to"]
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, target)
    (work / "wasmer.toml").write_text("\n".join(t["manifest"]) + "\n")
    fix_times(work)
    path = OUT / "files" / f"{t['name']}-{t['version']}.webc"
    ok, out = run([WASMER, "package", "build", "--out", str(path), str(work)])
    if not ok:
        found = sorted(str(p.relative_to(work)) for p in work.glob("package/*"))
        raise RuntimeError(f"wasmer package build failed: {out[-1500:]}\nin the archive: {found}")
    return path


def build_perl_tree(t):
    """perl for WASIX: the perl release with perl-cross unpacked over it (both pinned in "perl_build"), built by perl-wasix/build.sh with wasixcc and
    installed into a folder, then packed by perl-wasix/pack.py (the same bytes on every run: two packs must give one sha256), and the packed tree with our
    wasmer.toml ("manifest") made into a package. The pin "cpanm_*" of "perl_build" adds the script cpanm to the tree as bin/cpanm."""
    pins = spec["perl_build"]
    work = pathlib.Path(os.environ["AZCI_WORK"]) / "perl"
    work.mkdir(parents=True, exist_ok=True)
    perl = download(pins["perl_url"], work / "perl.tar.gz", pins["perl_sha256"])
    cross = download(pins["cross_url"], work / "perl-cross.tar.gz", pins["cross_sha256"])
    src = work / ("perl-" + pins["perl_version"])
    with tarfile.open(perl) as tar:
        tar.extractall(work, filter=data_filter)
    with tarfile.open(cross) as tar:  # the folder of the archive is named after the commit: its content goes over the perl folder
        for member in tar.getmembers():
            member.name = member.name.split("/", 1)[1] if "/" in member.name else ""
            if member.name:
                tar.extract(member, src, filter=data_filter)
    adds = []
    if "cpanm_url" in pins:
        cpanm = download(pins["cpanm_url"], work / "cpanm.tar.gz", pins["cpanm_sha256"])
        with tarfile.open(cpanm) as tar:
            tar.extractall(work / "cpanm", filter=data_filter)
        adds = ["--add", f"{work / 'cpanm' / ('App-cpanminus-' + pins['cpanm_version']) / 'bin' / 'cpanm'}=bin/cpanm"]
    stage = work / "stage"
    env = dict(os.environ, AZCI_STAGE=str(stage), AZCI_JOBS=os.environ.get("AZCI_JOBS") or str(os.cpu_count() or 2))
    p = build_step(["bash", str(HERE / "perl-wasix" / "build.sh")], cwd=src, env=env, timeout=5400)
    text = (p.stdout + p.stderr).decode("utf-8", "replace")
    if p.returncode:
        print("\n".join([l for l in text.splitlines() if re.search(r"error|undefined", l)][:90]) + "\n----\n" + text[-2500:], flush=True)
        raise RuntimeError("perl build failed")
    wasm = next(l.split(" ", 2)[2] for l in reversed(text.splitlines()) if l.startswith("build.sh: output "))
    return pack_tree(t, work, pathlib.Path(wasm).parent.parent, "perl", adds)


def pack_tree(t, work, tree, top, adds=()):
    """An installed tree as a package: perl-wasix/pack.py packs it twice (the two archives must be the same bytes), the tree with our wasmer.toml
    ("manifest") becomes files/<name>-<version>.webc, and the archive itself files/<name>-<version>-tree.tar.gz (the folder <top> inside)."""
    archives = []
    for i in (1, 2):
        out = work / f"{t['name']}-tree-{i}.tar.gz"
        r = command(["python3", "-I", str(HERE / "perl-wasix" / "pack.py"), "--tree", str(tree), "--top", top, "--out", str(out), *adds],
                           text=True)
        if r.returncode:
            raise RuntimeError(f"pack.py failed: {r.stdout[-800:]}{r.stderr[-800:]}")
        archives.append(out)
        print(f"  {r.stdout.strip()}", flush=True)
    if sha256(archives[0]) != sha256(archives[1]):
        raise RuntimeError(f"two packs of one tree differ: {sha256(archives[0])} {sha256(archives[1])}")
    package = work / "package"
    if package.exists():
        shutil.rmtree(package)
    package.mkdir()
    with tarfile.open(archives[0]) as tar:
        tar.extractall(package, filter=data_filter)
    (package / "wasmer.toml").write_text("\n".join(t["manifest"]) + "\n")
    fix_times(package)
    path = OUT / "files" / f"{t['name']}-{t['version']}.webc"
    ok, out = run([WASMER, "package", "build", "--out", str(path), str(package)])
    if not ok:
        raise RuntimeError(f"wasmer package build failed: {out[-1500:]}")
    shutil.copyfile(archives[0], OUT / "files" / f"{t['name']}-{t['version']}-tree.tar.gz")
    return path


def for_this_computer(dep):
    """A "dep" is one file for every computer (url, sha256), or a program of the build with a file for each (linux_amd64_url, linux_aarch64_url, ...)."""
    if "url" in dep:
        return dep
    key = os.environ["AZCI_HOST"]
    if f"{key}_url" not in dep:
        raise SystemExit(f"a build input is not pinned for this computer ({key or 'unknown'}): {', '.join(k[:-4] for k in dep if k.endswith('_url'))} only")
    return dep | {"url": dep[f"{key}_url"], "sha256": dep[f"{key}_sha256"]}


def unpack_sources(t, work):
    """The pinned "source" archive and the "deps" next to it, unpacked in work; returns their folders, the source first."""
    folders = []
    for s in [t["source"], *map(for_this_computer, t.get("deps", []))]:
        if s.get("unpack") is False:  # a file that the build lines read as it is (a ready package that they patch): its own folder
            folder = work / "file"
            folder.mkdir(exist_ok=True)
            download(s["url"], folder / s["url"].rsplit("/", 1)[1], s["sha256"])
            folders.append(folder)
            continue
        archive = download(s["url"], work / s["url"].rsplit("/", 1)[1], s["sha256"])
        with tarfile.open(archive) as tar:
            top = next(n for n in tar.getnames() if n.strip("./"))  # the folder the archive unpacks to
            tar.extractall(work, filter=data_filter)
        folders.append(work / top.lstrip("./").split("/")[0])
    return folders


def run_build_lines(t, folder, env):
    """The shell lines of "build", in the source folder; the first that fails stops the build with its error lines. One line has 1500 seconds, or
    "build_timeout" seconds."""
    for line in t["build"]:
        p = build_step(["bash", "-ec", line], cwd=folder, env=env, timeout=t.get("build_timeout", 1500))
        if p.returncode:
            text = (p.stdout + p.stderr).decode("utf-8", "replace")
            errors = [l for l in text.splitlines() if re.search(r"error|undefined", l) and "warning" not in l]
            print("\n".join(errors[:90]) + "\n----\n" + text[-2000:], flush=True)
            raise RuntimeError(f"build line failed: {line}")


def build_tree(t):
    """A C program with files it reads at run time (a tree, e.g. bin/ and share/), from its pinned source release, built with wasixcc.
    The shell lines of "build" run in its source folder ("deps" are unpacked next to it) and install the tree into $AZCI_STAGE;
    "tree": {"top": the folder name in the package and the tree archive}. The tree with our wasmer.toml ("manifest") becomes the package."""
    work = pathlib.Path(os.environ["AZCI_WORK"]) / "tree" / t["name"]
    if work.exists():
        shutil.rmtree(work)
    work.mkdir(parents=True)
    folders = unpack_sources(t, work)
    apply_patches(t, folders[0])
    stage = work / "stage"
    stage.mkdir()
    env = dict(os.environ, CC="wasixcc", AR="wasixar", NM="wasixnm", RANLIB="wasixranlib", AZCI_TOOLS_DIR=str(HERE), AZCI_STAGE=str(stage),
               AZCI_JOBS=os.environ.get("AZCI_JOBS") or str(os.cpu_count() or 2))
    run_build_lines(t, folders[0], env)
    if not any(stage.iterdir()):
        raise RuntimeError(f"the build lines left $AZCI_STAGE ({stage}) empty")
    return pack_tree(t, work, stage, t["tree"]["top"])


def build_c(t):
    """A C program from its pinned source release, built with wasixcc. The shell lines of
    "build" run in its source folder; "deps" are unpacked next to it."""
    work = pathlib.Path(os.environ["AZCI_WORK"]) / "c" / t["name"]
    work.mkdir(parents=True, exist_ok=True)
    folders = unpack_sources(t, work)
    apply_patches(t, folders[0])
    env = dict(os.environ, CC="wasixcc", AR="wasixar", NM="wasixnm", RANLIB="wasixranlib", AZCI_TOOLS_DIR=str(HERE))
    run_build_lines(t, folders[0], env)
    if "manifest" in t:  # a program with our wasmer.toml: a package with one command per name (bash and sh)
        package = work / "package"
        if package.exists():
            shutil.rmtree(package)
        package.mkdir()
        shutil.copyfile(folders[0] / t["binary"], package / t["binary"])
        (package / "wasmer.toml").write_text("\n".join(t["manifest"]) + "\n")
        fix_times(package)
        path = OUT / "files" / f"{t['name']}-{t['version']}.webc"
        ok, log = run([WASMER, "package", "build", "--out", str(path), str(package)])
        if not ok:
            raise RuntimeError(f"wasmer package build failed: {log[-1500:]}")
        return path
    suffix = ".webc" if t["binary"].endswith(".webc") else ".wasm"  # a patched package stays a package
    path = OUT / "files" / f"{t['name']}-{t['version']}{suffix}"
    shutil.copyfile(folders[0] / t["binary"], path)
    return path


def smoke_file(t, path):
    """One .webc or .wasm file: it must exit 0 and print what "expect" says."""
    s = t["smoke"]
    flags = list(s.get("flags", []))
    if s.get("mount_source"):
        flags += ["--volume", f"{REPO}:/src"]
    if s.get("mount_self"):  # a program that starts itself: its folder is mounted, and {self} in an argument is its path in the guest
        flags += ["--volume", f"{path.parent}:/self"]
    rest = ["--entrypoint", s["entrypoint"]] if "entrypoint" in s else []
    rest += ["--", *[a.replace("{self}", f"/self/{path.name}") for a in s["args"]]]
    target = path
    if s.get("run_as"):
        # Wasmer gives the program the path of the file as its name. git takes its command from that name and drops a leading "git-":
        # git-2.51.0.wasm became the command "2.51.0.wasm". The smoke test runs a copy that has the name the program expects.
        folder = pathlib.Path(tempfile.mkdtemp(prefix="runas-", dir=os.environ.get("AZCI_WORK")))
        target = folder / s["run_as"]
        shutil.copyfile(path, target)
    if "in" in s:  # files for the program of another row: that one runs, with this package beside it
        other = next(o for o in json.load(open(HERE / "tools.json"))["tools"] if o["name"] == s["in"])
        pin = other if "url" in other else other["source"]  # a package of the registry, or one that we fixed: for this test the published one will do
        target = download(pin["url"], OUT / "tmp" / f"{other['name']}-{other['version']}.webc", pin["sha256"])
        flags += [*other["smoke"].get("flags", []), "--use", str(path)]
    command = [WASMER, "run", *flags, str(target), *rest]
    prefix = netless() if t.get("publisher") else None  # only a package of a third party is proven without network
    if prefix:
        command = [*prefix, *command]
    ok, out = run(command) if "exit" not in s else run_exit(command, s["exit"])
    ok = ok and s["expect"] in out
    if not ok:
        print(out[-2000:])
    shown = [f.replace(str(REPO), "<source>").replace(str(path.parent), "<files>") for f in flags]
    extra = {"smoke": shlex.join(["wasmer", "run", *shown, target.name, *rest])}
    if t.get("publisher"):
        extra["offline"] = prefix is not None
    return ok, extra


def ca_recipe():
    """ca-bundle/make.py as a module: what the row ca-bundle is made of and what is refused in it."""
    found = importlib.util.spec_from_file_location("ca_bundle_make", HERE / "ca-bundle" / "make.py")
    module = importlib.util.module_from_spec(found)
    found.loader.exec_module(module)
    return module


def build_ca(t):
    """The file of certificate authorities: the source by its sha256, without the authorities that the row takes out. It has to be the file of the
    repository, which azci carries as its own copy (ca.sha384)."""
    recipe, ca = ca_recipe(), t["ca"]
    source = download(ca["url"], OUT / "tmp" / f"ca-bundle-{t['version']}.pem", ca["sha256"]).read_bytes()
    made = recipe.make(source, ca["without"])
    if hashlib.sha384(made).hexdigest() != ca["sha384"] or made != (REPO / ca["file"]).read_bytes():
        raise RuntimeError(f"{ca['file']} is not what the row makes: run libs/azci-tools/ca-bundle/make.py --write")
    path = OUT / "files" / f"{t['name']}-{t['version']}.pem"
    path.write_bytes(made)
    return path


def smoke_ca(t, path):
    """A data file has no program to run: it is read, counted and searched for the authorities of dropped.json."""
    recipe = ca_recipe()
    wrong = recipe.faults(path.read_bytes(), recipe.dropped())
    held = len(recipe.authorities(path.read_text(encoding="utf-8")))
    if held != t["smoke"]["authorities"]:
        wrong.append(f"it holds {held} authorities, the row says {t['smoke']['authorities']}")
    for one in wrong:
        print(f"  {t['name']}: {one}", flush=True)
    return not wrong, {"smoke": f"libs/azci-tools/ca-bundle/make.py: {held} authorities, none of dropped.json"}


NAMED_FILE = re.compile(r'(?:\bpath\s*=\s*|\binclude(?:_str|_bytes)?!\s*\(\s*)"([^"]+)"')


def files_beside(crate):
    """The files of the repository outside of `crate` that its sources name, for example `#[path = "../../../scripts/ci/leave_out.rs"] mod leave_out;`, and
    the ones that those name in turn. The crate is compiled as a copy, and the names lead to the same place there."""
    found, todo = set(), sorted((REPO / crate).rglob("*.rs"))
    while todo:
        source = todo.pop()
        for name in NAMED_FILE.findall(source.read_text(encoding="utf-8")):
            named = pathlib.Path(os.path.normpath(source.parent / name))
            if named.is_file() and REPO in named.parents and REPO / crate not in named.parents and named not in found:
                found.add(named)
                if named.suffix == ".rs":
                    todo.append(named)
    return sorted(found)


def build(t):
    """The crate's test binaries as one .tar.gz of wasm modules. The crate has no dependencies, so cargo needs no network for it."""
    crate = pathlib.Path(os.environ["AZCI_WORK"]) / t["crate"]
    shutil.copytree(REPO / t["crate"], crate, dirs_exist_ok=True)
    for named in files_beside(t["crate"]):
        copy = pathlib.Path(os.environ["AZCI_WORK"]) / named.relative_to(REPO)
        copy.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(named, copy)
    with open(crate / "Cargo.toml", "a") as f:  # a copy: its own workspace, outside ours
        f.write("\n[workspace]\n\n[profile.release]\nstrip = true\ndebug-assertions = true\noverflow-checks = true\n")
    p = command(["cargo", "test", "--release", "--no-run", "--offline", "--target", "wasm32-wasmer-wasi"], cwd=crate, env=wasix_env(crate / "target"))
    if p.returncode:
        print((p.stdout + p.stderr).decode("utf-8", "replace")[-4000:], flush=True)
        raise RuntimeError("cargo test --no-run failed")
    modules = {}
    # Where cargo puts a test binary differs between its versions (deps/ or build/<pkg>/<hash>/out/).
    for p in sorted((crate / "target").rglob("*.wasm")):
        modules[re.sub(r"-[0-9a-f]{16}(?=\.)", "", p.name)] = p
    if not modules:
        made = [str(p.relative_to(crate)) for p in (crate / "target").rglob("*") if p.is_file()]
        raise RuntimeError(f"the build made no .wasm file, only {made[-40:]}")
    path = OUT / "files" / f"{t['name']}-{t['version']}-wasix.tar.gz"
    with open(path, "wb") as raw, gzip.GzipFile(fileobj=raw, mode="wb", mtime=0, filename="") as gz:
        with tarfile.open(fileobj=gz, mode="w") as tar:
            for name, p in sorted(modules.items()):
                data = p.read_bytes()
                info = tarfile.TarInfo(name)
                info.size, info.mode = len(data), 0o755
                tar.addfile(info, io.BytesIO(data))
    return path


def smoke_build(t, path):
    """Runs every module of the tarball against the source tree. The tool is ok when its
    smoke module passes; the other results are recorded."""
    unpacked = OUT / "tmp" / t["name"]
    with tarfile.open(path) as tar:
        tar.extractall(unpacked, filter=data_filter)
    scratch = OUT / "tmp" / "guest-tmp"
    scratch.mkdir(parents=True, exist_ok=True)
    mounts = ["--volume", f"{REPO}:{os.environ['AZCI_WORK']}", "--volume", f"{scratch}:/tmp"]
    s, passed, failed = t["smoke"], [], []
    for module in sorted(unpacked.glob("*.wasm")):
        ok, out = run([WASMER, "run", str(module), *mounts, "--", *s["args"]], timeout=300)
        ok = ok and s["expect"] in out
        summary = next((l for l in reversed(out.splitlines()) if l.startswith("test result:")), "no test result")
        print(f"  {'ok  ' if ok else 'FAIL'} {module.stem}: {summary}", flush=True)
        if not ok:
            print(out[-1500:], flush=True)
        (passed if ok else failed).append(module.stem)
    cmd = (f"wasmer run {s['module']}.wasm --volume <source>:{os.environ['AZCI_WORK']} "
           f"--volume <scratch>:/tmp -- {shlex.join(s['args'])}")
    return s["module"] in passed, {"smoke": cmd, "modules_passed": len(passed), "modules_failed": failed}


@contextlib.contextmanager
def sysroots_of(line):
    """wasixcc takes its sysroots from WASIXCC_SYSROOT_PREFIX: the release ones of pin_wasixcc.sh, or for a row with "wasixcc_pin": <line> the ones
    of azci_pin_wasixcc_line <line>, for the build of that row only."""
    if line is None:
        yield
        return
    before = os.environ.get("WASIXCC_SYSROOT_PREFIX")
    os.environ["WASIXCC_SYSROOT_PREFIX"] = os.environ[f"AZCI_WASIXCC_{line.upper()}_PREFIX"]
    try:
        yield
    finally:
        if before is None:
            os.environ.pop("WASIXCC_SYSROOT_PREFIX", None)
        else:
            os.environ["WASIXCC_SYSROOT_PREFIX"] = before


results, skipped = [], []
for t in spec["tools"]:
    if t["get"] == "no" or (wanted and t["name"] not in wanted):
        continue
    if any(k in t for k in ("wasix_program", "cargo", "crate")) and os.environ.get("AZCI_SKIP_WASIX_RUST"):
        why = "no toolchain archive for Rust programs of WASIX is pinned for this computer"
        print(f"== {t['name']} skipped: {why}", flush=True)
        skipped.append({"name": t["name"], "version": t["version"], "why": why})
        continue
    print(f"== {t['name']} {t['version']} ({t['get']})", flush=True)
    r = {"name": t["name"], "version": t["version"], "source": t["get"], "ok": False}
    try:
        r["provenance"] = provenance(t)
        if t["get"] == "package":
            make, smoke = fetch, smoke_file
        elif "cargo" in t:
            make, smoke = build_cargo, smoke_file
        elif "go" in t:
            make, smoke = build_go, smoke_file
        elif "go_toolchain" in t:
            make, smoke = build_go_toolchain, smoke_go_toolchain
        elif "program" in t:
            make, smoke = build_program, smoke_file
        elif "wasix_program" in t:
            make, smoke = build_wasix_program, smoke_file
        elif "base" in t:
            make, smoke = build_native, smoke_native
        elif "perl_tree" in t:
            make, smoke = build_perl_tree, smoke_file
        elif "tree" in t:
            make, smoke = build_tree, smoke_file
        elif sysroot_row(t):
            make, smoke = build_sysroot, smoke_sysroot
        elif "ca" in t:
            make, smoke = build_ca, smoke_ca
        elif "archive" in t:
            make, smoke = build_webc, smoke_file
        elif "crate" in t:
            make, smoke = build, smoke_build
        else:
            make, smoke = build_c, smoke_file
        line = t.get("wasixcc_pin")
        lines = sorted(r["name"][len("wasix-sysroot-"):] for r in spec["tools"] if sysroot_row(r))
        if line is not None and line not in lines:
            raise RuntimeError(f"wasixcc_pin {line!r}: the pins are the release one (no key) and the lines {', '.join(lines)}")
        with sysroots_of(line):
            path = make(t)
        r.update(file=f"files/{path.name}", sha256=sha256(path), size=path.stat().st_size)
        if "target" in t:
            r["target"] = t["target"]
        r["ok"], extra = smoke(t, path)
        r.update(extra)
    except Exception as e:
        r["error"] = str(e)
    print(json.dumps(r), flush=True)
    results.append(r)

(OUT / "ingest.json").write_text(json.dumps({"wasmer": spec["wasmer"]["version"], "engine": ENGINE, "tools": results, "skipped": skipped}, indent=2) + "\n")
failed = [r["name"] for r in results if not r["ok"]]
print(f"ingest: {len(results) - len(failed)} ok, {len(failed)} failed {failed}, {len(skipped)} skipped {[s['name'] for s in skipped]}")
# 3 as azci says it: something was left out
sys.exit(1 if failed else 3 if skipped else 0)
PY
