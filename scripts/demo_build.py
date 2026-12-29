#!/usr/bin/env python3
"""demo_build.py: build the demo apps of ONE job against the prebuilt libazul of their target.

    demo_build.py desktop --leg linux|macos-arm64|macos-intel|windows --apps "AzA AzB" --lib <libazul.a|azul.lib>
                          --out <dir> --results <dir> [--target <triple>] [--deployment-target 11.0] [--run-check]
                          [--runtime <dir>]          macOS: the folder with localai-runtime-<leg>.dylib, for the .app of an app with on-device AI
                          [--speech <dir>]           macOS: the folder of scripts/speech_engine.py fetch, for the .app of an app that ships the speech engine
                          [--variant desktop-e2e]    the QA build against the artifact-only lib, staged as <Name>-e2e-<platform>
    demo_build.py android --target <triple> --apps "..." --libs <dir of lib artifacts> --out <dir> --results <dir> [--runtime <dir>]
    demo_build.py ios     --target <triple> --apps "..." --libs <dir of lib artifacts> --out <dir> --results <dir> [--runtime <dir>]
    (android, ios)        [--runtime <dir>]: the folder with localai-runtime-<column>.so|dylib (scripts/ci/localai_runtime.sh): the app of the
                          manifest that says `local_ai = true` takes it into the APK (lib/<abi>/) or the .app (Frameworks/) and its build
                          fails when the file is not there or the bundle does not hold it
    (android, ios)        [--variant mobile-e2e]: the QA build against the artifact-only lib variant of the manifest (the engine's
                          debug server), staged as <Name>-e2e-<column>, its result a file of its own with "variant" set

A build takes the id, the names, the permissions and the icon of an app from its app.toml (scripts/app_meta.py): the APK and the iOS .app
through AZ_APP_DIR, a macOS program also as <Name>-macos.app.tar.gz, a Windows program through the resource the linker puts into it.
AZ_APP_ICONS names the folder a job before this one drew the pictures into (scripts/app_icons.py build).

Every app is its own `cargo build` against the library its target built once (scripts/demo_lib.sh): the
engine is never compiled here, and scripts/demo_gate.py reads cargo's JSON of every build and turns a
build that did compile it into a FAILED app. A failing app never stops the others: each leaves a
`<app>.<column>.result.json` {app, column, target, status built|failed|skipped, reason, artifact, sha256,
size, shipped_size, seconds, engine_crates, first_error} that scripts/demo_apps.py status merges into the
table of the run. Exit 0 whenever the script itself ran; the table carries the verdicts.

Standard library only (3.8+) apart from the manifest reader (scripts/demo_apps.py needs tomllib, 3.11+).
"""
import argparse
import gzip
import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import time

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE / "ci"))
import android_elf_check  # noqa: E402
import app_bundle  # noqa: E402  (the .app of macOS, the icon and version resource of Windows)
import app_icons  # noqa: E402
import app_meta  # noqa: E402
import check_localai_bundle  # noqa: E402  (the runtime library of the on-device AI: where a bundle keeps it, and the check of it)
import demo_apps  # noqa: E402
import demo_gate  # noqa: E402
import speech_engine  # noqa: E402  (the speech engine inside the .app of an app that ships it)
import release_keys  # noqa: E402  (the public key AzWorkspace checks azci and azproxy with)
import windows_imports  # noqa: E402  (the libraries that a Windows program loads before its first line)


# ---------------------------------------------------------------------------------------------
# small helpers
# ---------------------------------------------------------------------------------------------
def count_initializers(text):
    """The number of entries `xcrun dyld_info -inits` lists: the lines that start with an address (`0x00024068  <anon-00024068>`)."""
    return sum(1 for line in (text or "").splitlines() if re.match(r"^\s+0x[0-9A-Fa-f]+\s+\S", line))


def apple_initializers(path, which=shutil.which):
    """How many initializers an Apple binary lists (the entries of __init_offsets on iOS, of __mod_init_func on macOS), None where the
    tool is not (a Linux or Windows runner) or fails. The generated ABI guard's load-time entry is one of them (dyld_info prints a Rust
    function pointer anonymously): ONE is the expected evidence, none the failure to look for."""
    if which("xcrun") is None:
        return None
    try:
        p = subprocess.run(["xcrun", "dyld_info", "-inits", str(path)], capture_output=True, text=True, timeout=120)
    except (OSError, subprocess.SubprocessError):
        return None
    return count_initializers(p.stdout) if p.returncode == 0 else None


def sha256_of(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def shipped_size(path):
    """The bytes the release serves for a desktop binary: the gzip of it (the asset is a .tar.gz). A phone file
    is served as it is (an .apk and a .zip are compressed already)."""
    p = pathlib.Path(path)
    if p.suffix in (".apk", ".zip"):
        return p.stat().st_size
    with open(p, "rb") as fh:
        return len(gzip.compress(fh.read(), 6))


def tail(path, lines=60):
    try:
        text = pathlib.Path(path).read_text(encoding="utf-8", errors="replace")
    except OSError:
        return ""
    return "\n".join(text.splitlines()[-lines:])


def link_error(text):
    """A linker's complaint in one line, from the text cargo printed, or None: duplicate symbols (the app compiles an engine crate whose
    C ABI symbols libazul has too) and undefined ones (a library the link line lacks)."""
    # rust-lld says "duplicate symbol: <name>", the MSVC linker "error LNK2005: <name> already defined in <rlib>" (and LNK1169 at the end)
    duplicates = sorted(set(re.findall(r"duplicate symbol: (\S+)", text)) | set(re.findall(r"error LNK2005: (\S+) already defined", text)))
    if duplicates:
        return (f"engine crate compiled into the app: the link has {len(duplicates)} duplicate C ABI symbols ({duplicates[0]}, ...): "
                f"a dependency of the app depends on azul-core, whose symbols are also in libazul")[:300]
    undefined = sorted(set(re.findall(r"(?:undefined symbol: |undefined reference to [`'])([^\s'`]+)", text)))
    if undefined:
        more = f" and {len(undefined) - 1} more" if len(undefined) > 1 else ""
        return f"link failed: undefined symbol {undefined[0]}{more}"[:300]
    return None


def first_error(json_log, stderr_log):
    """The first thing cargo said was wrong, in one line: a compiler error with its place, else the first
    `error` line of what it printed (a failed build script, a missing package)."""
    try:
        for msg in demo_gate.read_messages(json_log):
            if msg.get("reason") != "compiler-message":
                continue
            m = msg.get("message") or {}
            if m.get("level") != "error":
                continue
            text = (m.get("message") or "").strip().replace("\n", " ")
            spans = [s for s in (m.get("spans") or []) if s.get("is_primary")]
            where = f" ({spans[0]['file_name']}:{spans[0]['line_start']})" if spans else ""
            pkg = demo_gate.package_name(msg.get("package_id", ""))
            return f"{pkg}: {text}{where}"[:300]
    except OSError:
        pass
    text = tail(stderr_log, 2000)
    for line in text.splitlines():
        if line.startswith("error"):
            message = line.strip()[:300]
            return (link_error(text) or message) if "linking with" in message else message
    last = [l for l in tail(stderr_log, 5).splitlines() if l.strip()]
    return (last[-1].strip()[:300]) if last else "no output"


def executable_of(json_log, package, kind="bin"):
    """The file cargo reports for the package's target of `kind` (scripts/cargo_bin_path.py, in-process)."""
    found = None
    for msg in demo_gate.read_messages(json_log):
        if msg.get("reason") != "compiler-artifact":
            continue
        target = msg.get("target") or {}
        if kind not in (target.get("kind") or []):
            continue
        if demo_gate.package_name(msg.get("package_id", "")) != package:
            continue
        if kind == "bin":
            exe = msg.get("executable")
        else:
            exe = next((f for f in (msg.get("filenames") or []) if f.endswith((".so", ".dylib", ".dll"))), None)
        if exe:
            found = exe
    return found


class Job:
    """What every build of one job shares: where things go and how a result is written."""

    def __init__(self, args):
        self.out = pathlib.Path(args.out)
        self.results = pathlib.Path(args.results)
        self.logs = self.out / "logs"
        for d in (self.out, self.results, self.logs):
            d.mkdir(parents=True, exist_ok=True)
        self.manifest = demo_apps.load()
        # the apps of the release and the QA-only ones (m["qa_app"]: built only as QA builds, see demo_apps.load)
        self.apps = {a["package"]: a for a in list(self.manifest["app"]) + list(self.manifest.get("qa_app", [])) + list(self.manifest.get("cut_app", []))}

    def result(self, app, column, target, status, reason="", artifact=None, seconds=0, gate=None, first_error="", variant="",
               initializers=None, page_aligned_libs=None):
        r = {
            "app": app["package"], "column": column, "target": target, "status": status, "reason": reason,
            "artifact": None, "sha256": None, "size": None, "shipped_size": None, "seconds": int(seconds),
            "engine_crates": (gate or {}).get("engine_crates", []), "first_error": first_error,
            "dll_features": (gate or {}).get("dll_features", []),
        }
        if variant:     # a QA build (artifact only): its own file, never the shipped cell of the column
            r["variant"] = variant
        if initializers is not None:   # an Apple binary: how many initializers dyld_info lists (one is the ABI guard's load-time entry)
            r["initializers"] = int(initializers)
        if page_aligned_libs is not None:   # an APK: how many of its libraries passed the 16 KiB check (every PT_LOAD aligned to 0x4000)
            r["page_aligned_libs"] = int(page_aligned_libs)
        if artifact:
            p = pathlib.Path(artifact)
            r.update(artifact=p.name, sha256=sha256_of(p), size=p.stat().st_size, shipped_size=shipped_size(p))
        (self.results / f"{app['package']}.{column}{'-e2e' if variant else ''}.result.json").write_text(
            json.dumps(r, indent=2, sort_keys=True), encoding="utf-8")
        mark = {"built": "OK  ", "failed": "FAIL", "skipped": "skip"}.get(status, status)
        extra = f"  {r['size']} bytes" if r["size"] else ""
        print(f"[{mark}] {app['package'] + ('-e2e' if variant else ''):<18} {column:<14} {int(seconds):>5}s{extra}  {first_error or reason}", flush=True)
        return r

    def run_cargo(self, cmd, env, tag):
        """Run a cargo command with its JSON on one file and its text on another. -> (code, json path, stderr path)"""
        jpath = self.logs / f"{tag}.json"
        epath = self.logs / f"{tag}.stderr.txt"
        with open(jpath, "wb") as jf, open(epath, "wb") as ef:
            code = subprocess.run(cmd, cwd=ROOT, env=env, stdout=jf, stderr=ef).returncode
        return code, jpath, epath

    def keep_failure_log(self, tag, jpath, epath):
        """A failed build keeps the end of its text; a good one drops its (large) logs."""
        keep = self.logs / f"{tag}.failure.txt"
        keep.write_text(tail(epath, 300), encoding="utf-8")
        for p in (jpath, epath):
            try:
                p.unlink()
            except OSError:
                pass

    def drop_logs(self, *paths):
        for p in paths:
            try:
                pathlib.Path(p).unlink()
            except OSError:
                pass


# ---------------------------------------------------------------------------------------------
# desktop
# ---------------------------------------------------------------------------------------------
def strip_binary(path, leg):
    if leg == "windows":
        return  # the MSVC build keeps its symbols in a .pdb next to the exe, not in it
    if shutil.which("strip") is None:
        return
    cmd = ["strip", "-x", str(path)] if leg.startswith("macos") else ["strip", "--strip-unneeded", str(path)]
    subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if leg.startswith("macos") and shutil.which("codesign"):
        # strip drops the signature the linker wrote; an arm64 Mac refuses to start an executable without one
        subprocess.run(["codesign", "--force", "--sign", "-", str(path)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def check_macos_binary(path, leg, deployment_target):
    """An Intel build must be x86_64 and ask for no newer macOS than the page promises (the arm64 one: 11.0)."""
    if not leg.startswith("macos") or shutil.which("lipo") is None:
        return ""
    archs = subprocess.run(["lipo", "-archs", str(path)], capture_output=True, text=True).stdout.strip()
    want = "x86_64" if leg == "macos-intel" else "arm64"
    if archs != want:
        return f"{pathlib.Path(path).name} is '{archs}', not {want}"
    dump = subprocess.run(["otool", "-l", str(path)], capture_output=True, text=True).stdout.splitlines()
    minos = ""
    for i, line in enumerate(dump):
        if "LC_BUILD_VERSION" in line or "LC_VERSION_MIN_MACOSX" in line:
            for follow in dump[i + 1:i + 8]:
                parts = follow.split()
                if len(parts) == 2 and parts[0] in ("minos", "version"):
                    minos = parts[1]
                    break
            break
    if deployment_target and minos and minos != deployment_target:
        return f"{pathlib.Path(path).name} needs macOS {minos}, not {deployment_target}"
    return ""


def lib_mismatch(app, variant, manifest, info):
    """Why `app` must not link the library that `info` (its libazul.info.json) describes, or "" when it may. An app links the library its
    manifest entry names (`desktop_lib`; the artifact-only QA one for a QA build): the shared `desktop` library has no debug server, and
    AzBuilder's editor needs the one that has. The cargo features the library was built with are compared with the ones of its [lib.*]
    table, so a wrong pairing of artifact and app fails the build whatever the workflow's matrix said. No info file, no check (a library
    built by hand)."""
    name = variant or app["desktop_lib"]
    want = (manifest.get("lib", {}).get(name) or {}).get("features")
    have = (info or {}).get("features")
    if want is None or have is None or want == have:
        return ""
    return f"{app['package']} links the library {name} (cargo features {want}) and this library was built with {have}"


def run_check(path, seconds=6):
    """Start the staged app under a virtual display for a few seconds: alive at the end is a pass. Informational."""
    if shutil.which("xvfb-run") is None:
        return "skipped: no xvfb-run"
    try:
        p = subprocess.run(["xvfb-run", "-a", "timeout", "-s", "KILL", str(seconds), str(path)],
                           capture_output=True, text=True, timeout=seconds + 30)
    except subprocess.TimeoutExpired:
        return "ok (still running)"
    # timeout -s KILL ends the child with 137 when it had to
    if p.returncode in (124, 137, -9):
        return "ok (still running after %ds)" % seconds
    err = (p.stderr or p.stdout or "").strip().splitlines()
    return f"exited {p.returncode} before {seconds}s: {(err[-1] if err else '')[:160]}"


def check_windows_imports(path, leg, flag_counts=True):
    """What is wrong with the libraries that a Windows program loads before its first line; "" when they all come from the folder of Windows.
    `flag_counts`: the word of the linker is enough (an app with a window needs many libraries); azci keeps its list short instead."""
    if leg != "windows":
        return ""
    try:
        lines, is_good = windows_imports.check(path, flag_counts)
    except (OSError, windows_imports.NotAProgram) as e:
        return f"the import list of {path.name} could not be read: {e}"
    return "" if is_good else " ".join(line.strip() for line in lines)[:300]


def desktop_command(app, target, features, link_args=()):
    """The cargo command of one desktop program. The settings of the linker go behind `cargo rustc ... --`: they reach the program alone, and
    the crates it shares with the next app stay built (RUSTFLAGS would build them again for every app)."""
    cmd = ["cargo", "rustc" if link_args else "build", "--release", "-p", app["cargo_package"], "--bin", app["package"],
           "--message-format=json-render-diagnostics"]
    if target:
        cmd += ["--target", target]
    for f in features:
        cmd += ["--features", f]
    return cmd + (["--", *link_args] if link_args else [])


def azci_command(target):
    """The cargo command of the azci that comes with an app: the command line build, without a window."""
    return ["cargo", "build", "--release", "-p", "azlin-azci", "--bin", "azci", "--no-default-features", "--features", "metrics-db,mesh",
            "--message-format=json-render-diagnostics", *(["--target", target] if target else [])]


def stage_azci(job, leg, target, env, deployment_target):
    """Builds azci and stages it beside the app: (the file, "") or (None, what is wrong)."""
    tag = f"azci.{leg}"
    code, jpath, epath = job.run_cargo(azci_command(target), env, tag)
    exe = executable_of(jpath, "azlin-azci") if code == 0 else None
    if not exe or not pathlib.Path(exe).is_file():
        job.keep_failure_log(tag, jpath, epath)
        return None, first_error(jpath, epath) or "cargo named no azci"
    job.drop_logs(jpath, epath)
    dst = job.out / demo_apps.azci_name(leg)
    shutil.copy2(exe, dst)
    os.chmod(dst, 0o755)
    strip_binary(dst, leg)
    problem = release_keys.missing(dst, env[release_keys.VARIABLES[0]]) or check_macos_binary(dst, leg, deployment_target) or \
        check_windows_imports(dst, leg, flag_counts=False)
    if problem:
        dst.unlink()
        return None, problem
    return dst, ""


def stage_macos_app(app, program, dst, runtime, deployment_target, ver, speech=((), ()), azci=None):
    """<dst>.app.tar.gz: the .app of a macOS program, with its icon, id, names, (for on-device AI) the runtime library, (`speech`) the speech engine and
    (`azci`) the program azci, signed ad hoc."""
    libs = [(runtime, check_localai_bundle.SHIPPED_NAME["macos-arm64"])] if runtime else []
    libs += [(azci, "azci")] if azci else []
    with tempfile.TemporaryDirectory(prefix="macos-app-") as work:
        made = app_bundle.macos_app(app["meta"], program, work, [*libs, *speech[0]], ver["name"], ver["build"], deployment_target, resources=speech[1])
        app_bundle.pack_app(made, dst)


def release_key_env(variant):
    """The public release key for cargo. Without it the job ends here, before a program is built that says "no release key" to its user."""
    try:
        return release_keys.environment(shipped=not variant)
    except release_keys.NoKey as e:
        sys.exit(f"demo_build: {e}")


def without_release_key(app, program, env):
    """What is wrong when the app fetches programs of ours and `program` does not hold the key it was built with, else ""."""
    if not release_keys.fetches_programs(app["dir"]):
        return ""
    return release_keys.missing(program, env[release_keys.VARIABLES[0]])


def desktop(args, job):
    leg = args.leg
    ver = version_info()
    lib = pathlib.Path(args.lib).resolve()
    if not lib.is_file():
        sys.exit(f"demo_build: {lib} is not a file")
    env = dict(os.environ)
    env.update(release_key_env(args.variant))
    env["AZ_LINK_PATH"] = str(lib)
    env["CARGO_PROFILE_RELEASE_LTO"] = "off"
    env["CARGO_PROFILE_RELEASE_DEBUG"] = "0"
    if args.deployment_target:
        env["MACOSX_DEPLOYMENT_TARGET"] = args.deployment_target
    checks = {}
    try:
        info = json.loads(lib.with_name("libazul.info.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        info = None
    for pkg in args.apps.split():
        app = job.apps[pkg]
        started = time.time()
        variant = args.variant
        tag = f"{pkg}.{leg}" + ("-e2e" if variant else "")
        wrong = lib_mismatch(app, variant, job.manifest, info)
        if wrong:
            job.result(app, leg, args.target, "failed", wrong, first_error=wrong, variant=variant)
            continue
        # what the package of this system needs beside the program, before the build: a missing icon costs seconds here
        runtime = None
        speech = ((), ())
        try:
            meta = app_meta.of(pkg)
            link_args = []
            if leg == "windows":
                res = job.logs.resolve() / f"{tag}.res"
                res.write_bytes(app_bundle.windows_res(meta, ver["name"], ver["build"]))
                link_args = app_bundle.windows_link_args(res)
                env["AZ_APP_ICON_LINKED"] = "1"      # libs/app-identity: the windows keep the icon of the program, which has every size
            elif leg.startswith("macos") and not variant:
                app_icons.icon_files(meta, "macos", app_bundle.made_icons())
                if app["local_ai"]:
                    runtime = pathlib.Path(args.runtime) / check_localai_bundle.staged_name(leg)
                    if not args.runtime or not runtime.is_file():
                        raise app_meta.MetaError(f"the runtime library {runtime.name} did not arrive: the on-device AI of {pkg} would not find it")
                if demo_apps.ships_speech(job.manifest, app):
                    speech = speech_engine.in_app(leg, pathlib.Path(args.speech) / leg)
        except speech_engine.SpeechError as e:
            job.result(app, leg, args.target, "failed", "the speech engine did not arrive", first_error=str(e)[:300], variant=variant)
            continue
        except (app_meta.MetaError, app_icons.IconError) as e:
            job.result(app, leg, args.target, "failed", "the app has no whole identity", first_error=str(e)[:300], variant=variant)
            continue
        cmd = desktop_command(app, args.target, app["features"] + (app["e2e_features"] if variant else []), link_args)
        code, jpath, epath = job.run_cargo(cmd, env, tag)
        gate = None
        try:
            gate = demo_gate.check(str(jpath), allow=tuple(app["engine_ok"]))
        except OSError:
            pass
        if code != 0:
            err = first_error(jpath, epath)
            job.keep_failure_log(tag, jpath, epath)
            job.result(app, leg, args.target, "failed", "cargo build failed", seconds=time.time() - started,
                       gate=gate, first_error=err, variant=variant)
            continue
        exe = executable_of(jpath, app["cargo_package"])
        if not exe or not pathlib.Path(exe).is_file():
            job.keep_failure_log(tag, jpath, epath)
            job.result(app, leg, args.target, "failed", "cargo named no executable it produced",
                       seconds=time.time() - started, gate=gate, first_error=f"no executable for {pkg}", variant=variant)
            continue
        engine_bad = bool(gate and (gate["engine_crates"] or gate["dll_engine_features"]))
        if engine_bad:
            # the gate: this build compiled the engine instead of linking the prebuilt libazul
            job.result(app, leg, args.target, "failed", "the engine was compiled into the app", seconds=time.time() - started,
                       gate=gate, first_error="engine crates compiled: " + ", ".join(gate["engine_crates"] + gate["dll_engine_features"]),
                       variant=variant)
            job.drop_logs(jpath, epath)
            continue
        keyless = without_release_key(app, exe, env)
        if keyless:
            job.result(app, leg, args.target, "failed", "the release key is not in the program", seconds=time.time() - started, gate=gate,
                       first_error=keyless, variant=variant)
            job.drop_logs(jpath, epath)
            continue
        dst = job.out / demo_apps.staged_name(app, leg, e2e=bool(variant))
        shutil.copy2(exe, dst)
        os.chmod(dst, 0o755)
        strip_binary(dst, leg)
        problem = check_macos_binary(dst, leg, args.deployment_target) or check_windows_imports(dst, leg)
        if problem:
            job.result(app, leg, args.target, "failed", problem, seconds=time.time() - started, gate=gate, first_error=problem,
                       variant=variant)
            dst.unlink()
            job.drop_logs(jpath, epath)
            continue
        azci = None
        if demo_apps.brings_azci(app, leg) and not variant:
            azci, problem = stage_azci(job, leg, args.target, env, args.deployment_target)
            if problem:
                job.result(app, leg, args.target, "failed", "the azci of the package was not built", seconds=time.time() - started, gate=gate,
                           first_error=problem[:300], variant=variant)
                dst.unlink()
                job.drop_logs(jpath, epath)
                continue
        if leg.startswith("macos") and not variant:
            try:
                stage_macos_app(app, dst, job.out / demo_apps.macos_app_name(app, leg), runtime, args.deployment_target, ver, speech, azci)
            except (app_meta.MetaError, app_icons.IconError, OSError, subprocess.CalledProcessError) as e:
                job.result(app, leg, args.target, "failed", "the .app could not be made", seconds=time.time() - started, gate=gate,
                           first_error=str(e)[:300], variant=variant)
                dst.unlink()
                job.drop_logs(jpath, epath)
                continue
        job.result(app, leg, args.target, "built", seconds=time.time() - started, artifact=dst, gate=gate, variant=variant,
                   initializers=apple_initializers(dst) if leg.startswith("macos") else None)
        job.drop_logs(jpath, epath)
        if args.run_check:
            checks[pkg] = run_check(dst)
            print(f"      starts: {pkg}: {checks[pkg]}", flush=True)
    if checks:
        (job.results / f"startcheck.{leg}.json").write_text(json.dumps(checks, indent=2, sort_keys=True), encoding="utf-8")


# ---------------------------------------------------------------------------------------------
# phones
# ---------------------------------------------------------------------------------------------
def lib_file(libs_dir, artifact, kind, features=None, target=None):
    """The phone library of the artifact `artifact` under `libs_dir`, or None.

    The jobs download `demolib-<column>-*` with one step, and actions/download-artifact puts what it fetched in two different places: a
    folder named like the artifact for each one when the pattern matches several, and straight into the path when it matches exactly ONE
    (`artifacts.length === 1` in its source). A run of the apps of one library variant (rust.yml's demos_only: AzContacts, AzNotes and
    AzTasks, all `mobile`) has one `demolib-<column>-*` artifact per phone job, so the library lay at <libs>/libazul.so and every phone
    cell failed with "no libazul" while the library jobs were green (run 48049451745, 2026-12-08).

    Both places are read. The flat one only when its libazul.info.json (written beside the library by scripts/demo_lib.sh) says it was built
    with the `features` and for the `target` this artifact stands for: the one library that arrived must be the one the app asked for, a
    library of another variant is no library. No info file, no check (a library put there by hand)."""
    name = "libazul.so" if kind == "android" else "libazul.a"
    root = pathlib.Path(libs_dir)
    nested = root / artifact / name
    if nested.is_file():
        return nested
    flat = root / name
    if not flat.is_file():
        return None
    try:
        info = json.loads((root / "libazul.info.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return flat
    if (features is not None and info.get("features") not in (None, features)) or (target is not None and info.get("target") not in (None, target)):
        return None
    return flat


def identity_env(app, variant=""):
    """What the phone build scripts read of an app's identity: the folder of its app.toml (id, names, permissions, icon), the mark behind
    the name of a QA build, and the folder with the pictures when a job before this one drew them."""
    app_meta.of(app["package"])      # an error here, not half an hour into the build
    env = {"AZ_APP_DIR": str(ROOT / app["dir"]), "AZ_APP_SUFFIX": "e2e" if variant else ""}
    if app_bundle.made_icons():
        env["AZ_APP_ICONS"] = str(pathlib.Path(app_bundle.made_icons()).resolve())
    return env


def documents_env(app, work):
    """AZ_DOCUMENTS: the app's [[document]] and [links] as the JSON file the phone build scripts read
    (scripts/documents_manifest.py); nothing for an app that declares none."""
    documents, links = app.get("documents") or [], app.get("links") or {}
    env = {}
    if documents or links:
        path = pathlib.Path(work) / "documents.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps({"documents": documents, "links": links}, sort_keys=True), encoding="utf-8")
        env["AZ_DOCUMENTS"] = str(path)
    return env


def version_info():
    """The version of the release and the number of the run: every app of a release has the same two (doc/app_metadata.md, [version])."""
    return {"name": app_bundle.release_version(), "build": os.environ.get("GITHUB_RUN_NUMBER", "1")}


def phone(args, job, kind):
    column = {"aarch64-linux-android": "android-arm64", "x86_64-linux-android": "android-x86_64",
              "aarch64-apple-ios": "ios-device", "aarch64-apple-ios-sim": "ios-sim"}[args.target]
    ver = version_info()
    variant = args.variant
    for pkg in args.apps.split():
        app = job.apps[pkg]
        started = time.time()
        tag = f"{pkg}.{column}" + ("-e2e" if variant else "")
        artifact_name = f"demolib-{column}-{variant or app['mobile_lib']}"
        lib = lib_file(args.libs, artifact_name, kind, features=demo_apps.phone_lib_features(job.manifest, variant or app["mobile_lib"], column),
                       target=args.target)
        if lib is None:
            job.result(app, column, args.target, "failed", f"the library {artifact_name} did not arrive",
                       seconds=time.time() - started, first_error=f"no libazul in {artifact_name}", variant=variant)
            continue
        # an app that offers on-device AI carries the runtime library of its column (a QA build does not: it is an artifact for the scripts)
        runtime = None
        if app["local_ai"] and not variant:
            runtime = pathlib.Path(args.runtime) / check_localai_bundle.staged_name(column) if args.runtime else None
            if runtime is None or not runtime.is_file():
                job.result(app, column, args.target, "failed", f"the runtime library {check_localai_bundle.staged_name(column)} did not arrive",
                           seconds=time.time() - started, first_error=f"no runtime library for {column}: the on-device AI of {pkg} would not find it",
                           variant=variant)
                continue
            runtime = runtime.resolve()
        env = dict(os.environ)
        env.update(release_key_env(variant))
        env["CARGO_PROFILE_RELEASE_DEBUG"] = "0"
        json_log = job.logs / f"{tag}.json"
        err_log = job.logs / f"{tag}.stderr.txt"
        work = job.logs / f"{tag}.work"
        work.mkdir(exist_ok=True)
        if kind == "android":
            # signed for trying: the emulator tests install it. demo_publish.py offers it only after release_sign.py has signed it
            env.update(identity_env(app, variant), AZ_ANDROID_NO_DEPLOY="1", AZ_ANDROID_DEBUG_KEY="1", AZ_ANDROID_LINK_LIB=str(lib), AZ_ANDROID_BUILD_JSON=str(json_log),
                       VERSION_NAME=ver["name"], VERSION_CODE=ver["build"])
            env.update(documents_env(app, work / "documents"))
            if runtime:
                env["AZ_ANDROID_LOCALAI_RUNTIME"] = str(runtime)
            cmd = ["bash", "scripts/build-android.sh", args.target, pkg, app["bundle_id"], app["cargo_package"]]
        else:
            env.update(identity_env(app, variant), AZ_IOS_DRYRUN="1", AZ_IOS_LINK_LIB=str(lib), AZ_IOS_BUILD_JSON=str(json_log), APP_NAME=pkg,
                       AZ_IOS_SYMBOL_JSON=str(job.results / f"{pkg}.{column}{'-e2e' if variant else ''}.symbols.json"),
                       VERSION=ver["name"], BUILD=ver["build"])
            env.update(documents_env(app, work / "documents"))
            if runtime:
                env["AZ_IOS_LOCALAI_RUNTIME"] = str(runtime)
            cmd = ["bash", "scripts/build-ios.sh", args.target, app["cargo_package"]]
        with open(err_log, "wb") as ef:
            code = subprocess.run(cmd, cwd=ROOT, env=env, stdout=ef, stderr=subprocess.STDOUT).returncode
        gate = None
        try:
            gate = demo_gate.check(str(json_log), allow=tuple(app["engine_ok"]))
        except OSError:
            pass
        if code != 0:
            err = first_error(json_log, err_log)
            job.keep_failure_log(tag, json_log, err_log)
            shutil.rmtree(work, ignore_errors=True)
            job.result(app, column, args.target, "failed", f"{cmd[1]} failed", seconds=time.time() - started, gate=gate, first_error=err,
                       variant=variant)
            continue
        if gate and (gate["engine_crates"] or gate["dll_engine_features"]):
            job.result(app, column, args.target, "failed", "the engine was compiled into the app", seconds=time.time() - started, gate=gate,
                       first_error="engine crates compiled: " + ", ".join(gate["engine_crates"] + gate["dll_engine_features"]),
                       variant=variant)
            job.drop_logs(json_log, err_log)
            shutil.rmtree(work, ignore_errors=True)
            continue
        dst = job.out / demo_apps.staged_name(app, column, e2e=bool(variant))
        page_aligned = None
        try:
            if kind == "android":
                abi = {"aarch64-linux-android": "arm64-v8a", "x86_64-linux-android": "x86_64"}[args.target]
                apk = ROOT / "target" / "android-bundle" / f"{pkg}-{abi}" / "aligned.apk"
                page_aligned = verify_apk(apk, abi, runtime_for=(app, column) if not variant else None)
                program = apk
                shutil.copy2(apk, dst)
            else:
                app_dir = ROOT / "target" / "ios-bundle" / args.target / f"{pkg}.app"
                if not app_dir.is_dir():
                    raise RuntimeError(f"build-ios.sh exited 0 but produced no {app_dir}")
                program = app_dir / pkg
                if dst.exists():
                    dst.unlink()
                subprocess.run(["zip", "-qry", str(dst.resolve()), app_dir.name], cwd=app_dir.parent, check=True)
                if not variant:
                    problems = check_localai_bundle.check_bundle(dst, pkg, column, offers_ai=bool(app["local_ai"]), label=dst.name)
                    if problems:
                        raise RuntimeError("; ".join(problems))
            keyless = without_release_key(app, program, env)
            if keyless:
                dst.unlink()
                raise RuntimeError(keyless)
        except Exception as e:  # noqa: BLE001  (a bad bundle is this app's failure, not the job's)
            job.result(app, column, args.target, "failed", "the bundle is not sound", seconds=time.time() - started,
                       gate=gate, first_error=str(e)[:300], variant=variant)
            job.drop_logs(json_log, err_log)
            shutil.rmtree(work, ignore_errors=True)
            continue
        job.result(app, column, args.target, "built", seconds=time.time() - started, artifact=dst, gate=gate, variant=variant,
                   initializers=apple_initializers(ROOT / "target" / "ios-bundle" / args.target / f"{pkg}.app" / pkg) if kind == "ios" else None,
                   page_aligned_libs=page_aligned)
        job.drop_logs(json_log, err_log)
        shutil.rmtree(work, ignore_errors=True)


def verify_apk(apk, abi, runtime_for=None):
    """What the phone checks before it runs anything (the old job's checks, kept). Returns how many libraries of the APK passed the
    16 KiB page check (it raises when one does not). `runtime_for`: (app, column) of a shipped build: the APK holds the runtime library of
    the on-device AI when the app offers it, and none when it does not (scripts/ci/check_localai_bundle.py)."""
    if not apk.is_file():
        raise RuntimeError(f"no APK at {apk}")
    sdk = os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT") or ""
    bt = pathlib.Path(sdk) / "build-tools" / "34.0.0"
    listing = subprocess.run(["unzip", "-l", str(apk)], capture_output=True, text=True).stdout
    for needle in (f"lib/{abi}/libazul.so", "classes.dex"):
        if needle not in listing:
            raise RuntimeError(f"the APK has no {needle}")
    # a device with 16 KiB pages (Android 15 and later) cannot load a library whose segments are aligned to 4 KiB, NDK 27's default:
    # every library of the APK has p_align >= 0x4000 (the rustflags of .cargo/config.toml), the failing file is named
    problems = android_elf_check.check_apk(str(apk))
    if runtime_for is not None:
        app, column = runtime_for
        problems += check_localai_bundle.check_bundle(apk, app["package"], column, offers_ai=bool(app["local_ai"]), label=apk.name)
    if problems:
        raise RuntimeError("; ".join(problems))
    if (bt / "apksigner").exists():
        r = subprocess.run([str(bt / "apksigner"), "verify", str(apk)], capture_output=True, text=True)
        if r.returncode != 0:
            raise RuntimeError("the APK is not validly signed: " + (r.stderr or r.stdout).strip()[:200])
    if (bt / "aapt2").exists():
        badging = subprocess.run([str(bt / "aapt2"), "dump", "badging", str(apk)], capture_output=True, text=True).stdout
        if "launchable-activity" not in badging:
            raise RuntimeError("the APK declares no launchable activity")
    return len(android_elf_check.libraries(str(apk)))


# ---------------------------------------------------------------------------------------------
def main(argv):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="kind", required=True)
    d = sub.add_parser("desktop")
    d.add_argument("--leg", required=True, choices=demo_apps.DESKTOP)
    d.add_argument("--lib", required=True)
    d.add_argument("--target", default="")
    d.add_argument("--deployment-target", default="")
    d.add_argument("--run-check", action="store_true")
    d.add_argument("--variant", default="")
    d.add_argument("--runtime", default="")
    d.add_argument("--speech", default="")
    for name in ("android", "ios"):
        p = sub.add_parser(name)
        p.add_argument("--target", required=True)
        p.add_argument("--libs", required=True)
        p.add_argument("--variant", default="")
        p.add_argument("--runtime", default="")
    for p in sub.choices.values():
        p.add_argument("--apps", required=True)
        p.add_argument("--out", required=True)
        p.add_argument("--results", required=True)
    args = ap.parse_args(argv)
    job = Job(args)
    unknown = [a for a in args.apps.split() if a not in job.apps]
    if unknown:
        sys.exit(f"demo_build: not in scripts/demo_apps.toml: {unknown}")
    variant = getattr(args, "variant", "")
    if variant and variant not in demo_apps.artifact_only_libs(job.manifest):
        sys.exit(f"demo_build: --variant {variant!r} is no artifact_only lib of scripts/demo_apps.toml "
                 f"({sorted(demo_apps.artifact_only_libs(job.manifest))}): a shipped build takes the lib its app names")
    for name in args.apps.split():
        if not variant and job.apps[name].get("qa_only"):
            sys.exit(f"demo_build: {name} is qa_only in scripts/demo_apps.toml: it has no shipped build, only the QA build "
                     f"(--variant {job.apps[name]['e2e_lib']})")
        field = "e2e_desktop_lib" if args.kind == "desktop" else "e2e_lib"
        if variant and (not job.apps[name].get("e2e") or job.apps[name][field] != variant):
            sys.exit(f"demo_build: the QA build of {name} links {job.apps[name][field]!r} ({field} in scripts/demo_apps.toml; "
                     f"e2e = {job.apps[name].get('e2e')}), not {variant!r}")
    if args.kind == "desktop":
        desktop(args, job)
    else:
        phone(args, job, args.kind)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
