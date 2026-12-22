#!/usr/bin/env python3
"""Builds the programs of the Sync SDK page against the generated bindings.

    azul-doc sdk-snippets sdk-snippets
    python3 doc/sync_sdk/check_sdk_snippets.py <snippets> <codegen> [--work <dir>]
        [--lib <dir of libazul>] [--pyext <dir of azul.so>] [--require lang,lang] [lang ...]

<snippets> holds `<lang>/<use_case>.<ext>`, one program for each language and use case, written by
`azul-doc sdk-snippets` (the printers of doc/src/docgen/sync_sdk). <codegen> is `target/codegen`,
the bindings `azul-doc codegen all` wrote. The programs are the ones of the page: they connect to
`storage.azlin.io` and sync `/home/user/Notes`. The check changes these three strings before it
builds a program: the service becomes `folder:<dir>`, a folder of this machine that stands in for
the service, and the two folders become folders of the work directory.

The programs import the library `azlin_sync` (the Sync SDK, a subset of the full library). Only
the bindings of the full library `azul` exist for most languages, and they have the same classes,
methods and enums. So the check also writes the name of the library as the binding of the full
library spells it (`rebind`): `azlin_sync` becomes `azul`, `AzlinSync` becomes `Azul`,
`com.azlin.sync` becomes `com.azul`. Nothing else changes. Where the subset generator has
bindings of its own (C, Rust and Python so far), this step goes.

The programs show the steps that work and no handler. A call that fails ends the program with an
error and a non-zero exit code, and the check fails the program.

  every language   every program of every use case builds against the binding of its language,
                   with the compiler or parser of the language (a program that names a class, a
                   method, an enum or a result the binding does not have fails)
  with --lib       every program runs against libazul and the folder service, in a folder of its
                   own, in the languages whose binding can load the library of a build: Node, Ruby,
                   Lua, C, C++17, Go, C#, Java and Pascal. The other C++ standards run the program
                   `sync_folder`. A run must print what its use case says and exit with 0.
                   `sync_folder` prints `sent 2 files` and `received 2 files, 11 bytes`.

Rust, Zig, Crystal and Swift are not built here: their toolchains are not on the runner image, and
the Rust programs need the `azul` crate of the same tree. Python runs with --pyext, the folder of the
Python extension (a build of its own); without it the programs are parsed.

The check `bucket` runs the C program of the guide own-server.md, which opens an S3 bucket, against the S3
server of AzDrive's tests on this machine.

A language whose tool is missing is reported as skipped, never as passed; `--require` turns a skip
into a failure. The exit code is 1 if any language fails.
"""
import argparse
import glob
import os
import re
import shutil
import subprocess
import sys
import traceback

HERE = os.path.dirname(os.path.abspath(__file__))
# The tools, the project of each binding and the context of a run are those of the checker of the widget snippets.
sys.path.insert(0, os.path.join(HERE, "..", "widget_snippets"))
import snippet_toolchains  # noqa: E402
from snippet_toolchains import (  # noqa: E402
    Failed, Skip, blame, c_compiler, csharp_project, fortran_binding, fpc_command, jna_jar, lib_env, link, log, need,
    ocaml_build, ocaml_project, pascal_binding, read, run, stem, tail, write, write_ret,
)

# The use case with the program the page shows in full, and the output it must print.
REAL = "sync_folder"
EXPECTED = ("sent 2 files", "received 2 files, 11 bytes")
# The spaces the use cases open. The seeder makes them in the folder that stands in for the service.
SPACES = sorted(set(re.findall(r'open_space\("([^"]+)"\)', read(os.path.join(HERE, "use_cases.txt")))))
# The files the service has before a use case runs: `<space>/<path>` and the text.
SERVICE_FILES = {
    "exports/2025/report.csv": "old,data\n",
    "exports/2026/report.csv": "a,b\n1,2\n3,4\n",
    "videos/launch/intro.mp4": "x" * 2048,
    "datasets/images.tar": "t" * 3000,
    "invoices/2026/jan.pdf": "jan",
    "invoices/2026/feb.pdf": "february",
    "projects/drafts/plan.md": "# plan\n",
    "scratch/tmp/a.txt": "a",
    "scratch/tmp/b.txt": "bb",
}
# What a use case must print besides the lines of `sync_folder`: a text of each that does not change.
CASE_OUT = {
    "background_sync": ("waiting: ",),
    "estimate_sync": ("looked at ",),
    "verify_sync": ("sent ", "checked "),
    "backup_dump": ("stored db/app.dump, 5 bytes",),
    "backup_folder": ("uploaded 1 files, 9 bytes",),
    "download_file": ("saved ", ", 12 bytes"),
    "file_info": ("launch/intro.mp4 is 2048 bytes",),
    "read_range": ("read 3000 bytes",),
    "list_files": ("2026/jan.pdf, 3 bytes", "2026/feb.pdf, 8 bytes"),
    "delete_folder": ("removed 2 files",),
    "customer_space": ("stored reports/report.csv for customer-4711",),
    "account_usage": (" uses ",),
    "pause_resume": ("waiting: ",),
}
# The program that has no conflict to settle: the facade answers `NotFound`, which the program prints.
NO_CONFLICT = "resolve_conflict"
# What the page writes, and what a run uses instead.
PAGE_SERVICE = "storage.azlin.io"
PAGE_NOTES = "/home/user/Notes"
PAGE_PHONE = "/home/user/Phone"


# Makes the spaces and the files a use case needs, through the library itself: the service folder holds
# nothing but ciphertext, so files cannot be laid into it. Arguments: the service, then `space=<name>` or
# `file=<space>/<path>=<text file>`.
SEEDER = r'''
#include "azul.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

int main(int argc, char** argv) {
    if (argc < 2) return 2;
    AzResultSyncClientSyncError client_r = AzSyncClient_connect(AZ_STR(argv[1]), AZ_STR("demo-0000-0000"));
    const AzSyncClient* client;
    AZ_LET_OK(AzResultSyncClientSyncError, &client_r, client, return 3);
    for (int i = 2; i < argc; i++) {
        char* text = strchr(argv[i], '=') + 1;
        char* local = strchr(text, '=');
        char* path = NULL;
        if (local) {
            *local++ = 0;
            path = strchr(text, '/');
            *path++ = 0;
        }
        AzResultStorageSpaceSyncError space_r = AzSyncClient_createSpace(client, AZ_STR(text));
        const AzStorageSpace* space;
        AZ_LET_OK(AzResultStorageSpaceSyncError, &space_r, space, return 4);
        if (path) {
            AzResultStorageObjectInfoSyncError stored_r = AzStorageSpace_putFile(space, AZ_STR(local), AZ_STR(path));
            const AzStorageObjectInfo* stored;
            AZ_LET_OK(AzResultStorageObjectInfoSyncError, &stored_r, stored, return 5);
            AzResultStorageObjectInfoSyncError_delete(&stored_r);
        }
        AzResultStorageSpaceSyncError_delete(&space_r);
    }
    AzResultSyncClientSyncError_delete(&client_r);
    return 0;
}
'''


class Ctx(snippet_toolchains.Ctx):
    def __init__(self, snippets, codegen, work, lib, pyext):
        super().__init__(snippets, codegen, work, lib)
        self.pyext = os.path.abspath(pyext) if pyext else None
        self.seeder = None
        # A runner has no keyring: the keys of the runs go into a file of the work directory.
        os.environ["AZLIN_KEY_FILE"] = os.path.join(self.work, "keys.json")

    def seed(self, service, base):
        """Fills the service folder of one run."""
        if not self.lib:
            return
        if self.seeder is None:
            source = os.path.join(self.work, "seed", "seed.c")
            write(source, SEEDER)
            exe = os.path.join(self.work, "seed", "seed")
            run([c_compiler(), "-std=c11", "-Wno-unused-function", "-I", self.codegen, source, "-o", exe,
                 "-L", self.lib, "-lazul", "-lpthread", "-lm", "-ldl", "-Wl,-rpath," + self.lib], check=True)
            self.seeder = exe
        args = [f"space={space}" for space in SPACES]
        for n, (key, text) in enumerate(SERVICE_FILES.items()):
            local = os.path.join(base, "seed", str(n))
            write(local, text)
            args.append(f"file={key}={local}")
        p = run([self.seeder, "folder:" + service] + args, env=lib_env(self))
        if p.returncode != 0:
            raise Failed(f"the service of a run could not be filled (exit {p.returncode}):\n{tail(p.stdout + p.stderr, 10)}")


def fresh_dirs(ctx, name):
    """The folders of one run: the service, and two folders to sync, the first with two files.

    The service holds the spaces the use cases open, and the files they read, copy and delete. The
    local files the use cases upload are made too."""
    base = os.path.join(ctx.work, "run", name)
    notes, phone, service = (os.path.join(base, d) for d in ("Notes", "Phone", "service"))
    for d in (notes, phone, service):
        os.makedirs(d, exist_ok=True)
    write(os.path.join(notes, "a.txt"), "hello")
    write(os.path.join(notes, "b.txt"), "world!")
    ctx.seed(service, base)
    uploads = os.path.join(base, "uploads")
    os.makedirs(uploads, exist_ok=True)
    write(os.path.join(uploads, "index.html"), "<p>hi</p>")
    write(os.path.join(base, "app.dump"), "dump!")
    write(os.path.join(base, "export.csv"), "a,b\n1,2\n")
    return {
        PAGE_SERVICE: "folder:" + service,
        PAGE_NOTES: notes,
        PAGE_PHONE: phone,
        "/var/backups/app.dump": os.path.join(base, "app.dump"),
        "/var/www/uploads": uploads,
        "/home/user/report.csv": os.path.join(base, "report.csv"),
        "/var/exports/report.csv": os.path.join(base, "export.csv"),
    }


def localize(text, dirs):
    for page, local in dirs.items():
        text = text.replace(page, local)
    return text


def rebind(text):
    """The program with the name of the library `azlin_sync` written as the binding of the full library
    spells it, which is the binding this run builds against."""
    text = text.replace('@import("azlin_sync")', '@import("azul.zig")')
    text = text.replace("com.azlin.sync", "com.azul")
    return text.replace("AzlinSync", "Azul").replace("Azlin_sync", "Azul").replace("azlin_sync", "azul")


def programs(ctx, lang, ext):
    """(use case, path) of every program of `lang`, copied to the work directory with the three strings changed.

    Every program gets a world of its own (the folders of `fresh_dirs`), because a run changes it."""
    found = sorted(glob.glob(os.path.join(ctx.snippets, lang, f"*.{ext}")))
    if not found:
        raise Skip(f"no {lang} programs in {ctx.snippets}")
    out = []
    for f in found:
        path = os.path.join(ctx.work, "src", lang, os.path.basename(f))
        write(path, localize(rebind(read(f)), fresh_dirs(ctx, f"{lang}-{stem(f)}")))
        out.append((stem(f), path))
    return out


def real_of(files):
    return next((p for case, p in files if case == REAL), None)


def check_output(lang, proc):
    out = proc.stdout + proc.stderr
    missing = [line for line in EXPECTED if line not in out]
    if proc.returncode != 0 or missing:
        raise Failed(f"{lang}: the program `{REAL}` does not print what the page says "
                     f"(exit {proc.returncode}, missing {missing}):\n{tail(out, 20)}")


# What a program says when the call at its end fails because the folder has no conflict to settle.
# The program has no handler, so the language says it: a message that names the missing conflict, the
# call, or the way the language ends a program on an error. C ends with the exit code and says nothing.
NO_CONFLICT_SAYS = (
    "no conflict", "resolve failed", "sync error", "result is Error", "NotFound", "ResultException", "unwrap on Err",
)


def judge(case, proc):
    """None when a run did what its use case says; else the lines that show what it did.

    A program has no handler: a call that fails ends it with an error and a non-zero exit code. Only
    `resolve_conflict` may end that way, because a folder with no conflict has none to settle; it
    must then say so in the way of its language (`NO_CONFLICT_SAYS`), or say nothing and exit with 1."""
    out = proc.stdout + proc.stderr
    want = EXPECTED if case == REAL else CASE_OUT.get(case, ())
    missing = [w for w in want if w not in out]
    answered = (
        case == NO_CONFLICT
        and proc.returncode != 0
        and (any(w in out for w in NO_CONFLICT_SAYS) or (not out.strip() and proc.returncode == 1))
    )
    if (proc.returncode == 0 or answered) and not missing:
        return None
    lines = out.splitlines()
    shown = lines if len(lines) <= 16 else lines[:8] + ["..."] + lines[-8:]
    return [f"exit {proc.returncode}, missing {missing}"] + shown


def run_judged(lang, files, argv_of, env, bad):
    """Runs the program of each use case in `files` and puts the ones that went wrong into `bad`."""
    for case, path in files:
        errs = judge(case, run(argv_of(case, path), env=env))
        if errs:
            bad[f"{lang}/{case}" if lang.startswith("cpp") else case] = errs


def fail_by_case(lang, errors, total, fallback):
    """Raises with what failed: the distinct first errors with their counts, then the lines of the first case of each."""
    if not errors:
        raise Failed(fallback)
    kinds = {}
    for case, lines in sorted(errors.items()):
        # the message without the path and the position: the same fault in every program counts once
        text = re.sub(r"^\S*?([\w.-]+\.\w+)[:(]\d+(?:[:,]\d+)?\)?:?\s*", "", lines[0])
        text = re.sub(r"\b[\w/.-]*sdk-snippets-work[\w/.-]*", "<file>", text)
        kinds.setdefault(text[:300], []).append(case)
    parts = [f"{len(errors)} of {total} programs fail, {len(kinds)} kinds of error:"]
    for text, cases in sorted(kinds.items(), key=lambda kv: -len(kv[1])):
        parts.append(f"  x{len(cases)} {text}   (e.g. {cases[0]})")
    for text, cases in sorted(kinds.items(), key=lambda kv: -len(kv[1]))[:12]:
        parts.append(f"{cases[0]}:")
        parts.extend("    " + l for l in errors[cases[0]][:14])
    raise Failed("\n".join(parts[:200]))


def blame_cases(errors, cases, pattern, after=0):
    """The error lines of a compiler, by use case: the first group of `pattern` is the use case.

    `after` lines that follow the first error of a use case belong to it (GHC and dune put the
    message below the position)."""
    names = {c for c, _ in cases}
    hit = {}
    lines = errors.splitlines()
    for i, line in enumerate(lines):
        m = re.search(pattern, line)
        if m and m.group(1) in names:
            first = m.group(1) not in hit
            hit.setdefault(m.group(1), []).append(line.strip())
            if first:
                hit[m.group(1)].extend(l.strip() for l in lines[i + 1:i + 1 + after] if l.strip())
    return hit


# ------------------------------------------------------------------ the dynamic languages


def run_all(ctx, lang, ext, argv_of, env):
    """Runs every program of `lang`, each in a world of its own, and checks what it prints.

    Returns the number of programs."""
    errors = {}
    found = sorted(glob.glob(os.path.join(ctx.snippets, lang, f"*.{ext}")))
    for f in found:
        case = stem(f)
        dirs = fresh_dirs(ctx, f"{lang}-{case}")
        path = os.path.join(ctx.work, "run-src", lang, os.path.basename(f))
        write(path, localize(rebind(read(f)), dirs))
        errs = judge(case, run(argv_of(path), env=env))
        if errs:
            errors[case] = errs
    if errors:
        fail_by_case(lang, errors, len(found), "")
    return len(found)


def check_python(ctx):
    need("python3")
    files = programs(ctx, "python", "py")
    bad = {}
    for case, path in files:
        p = run([sys.executable, "-m", "py_compile", path])
        if p.returncode != 0:
            bad[case] = [tail(p.stderr, 3)]
    if bad:
        fail_by_case("python", bad, len(files), "")
    done = f"{len(files)} programs parse with `py_compile`"
    if ctx.pyext:
        # The binding is a native extension, a build of its own: azul.so in this folder.
        env = dict(os.environ, PYTHONPATH=ctx.pyext)
        n = run_all(ctx, "python", "py", lambda path: [sys.executable, path], env)
        done += f"; {n} programs run against the extension"
    return done


def check_node(ctx):
    need("node")
    files = programs(ctx, "node", "js")
    bad = {}
    for case, path in files:
        p = run(["node", "--check", path])
        if p.returncode != 0:
            bad[case] = [tail(p.stderr, 3)]
    if bad:
        fail_by_case("node", bad, len(files), "")
    done = f"{len(files)} programs parse with `node --check`"
    if ctx.lib:
        need("npm")
        work = os.path.join(ctx.work, "node")
        os.makedirs(work, exist_ok=True)
        run(["npm", "install", "--no-audit", "--no-fund", "koffi"], cwd=work, check=True)
        env = lib_env(ctx, NODE_PATH=os.path.join(work, "node_modules") + ":" + os.path.join(ctx.codegen, "node"))
        n = run_all(ctx, "node", "js", lambda path: ["node", path], env)
        done += f"; {n} programs run against libazul"
    return done


def check_ruby(ctx):
    need("ruby")
    files = programs(ctx, "ruby", "rb")
    bad = {}
    for case, path in files:
        p = run(["ruby", "-c", path])
        if p.returncode != 0:
            bad[case] = [tail(p.stderr + p.stdout, 3)]
    if bad:
        fail_by_case("ruby", bad, len(files), "")
    done = f"{len(files)} programs parse with `ruby -c`"
    if ctx.lib:
        run(["sudo", "gem", "install", "ffi", "--no-document"])
        n = run_all(ctx, "ruby", "rb", lambda path: ["ruby", "-I", ctx.codegen, path], lib_env(ctx))
        done += f"; {n} programs run against libazul"
    return done


def check_lua(ctx):
    tool = shutil.which("luajit") or shutil.which("luac") or shutil.which("luac5.4")
    if tool is None:
        raise Skip("no `luac` or `luajit` on this machine")
    files = programs(ctx, "lua", "lua")
    bad = {}
    for case, path in files:
        cmd = [tool, "-bl", path] if "luajit" in tool else [tool, "-p", path]
        p = run(cmd)
        if p.returncode != 0:
            bad[case] = [tail(p.stderr + p.stdout, 3)]
    if bad:
        fail_by_case("lua", bad, len(files), "")
    done = f"{len(files)} programs parse with `{os.path.basename(tool)}`"
    if ctx.lib and "luajit" in tool:
        n = run_all(ctx, "lua", "lua", lambda path: [tool, path], lib_env(ctx, LUA_PATH=ctx.codegen + "/?.lua;;"))
        done += f"; {n} programs run against libazul"
    return done


# ------------------------------------------------------------------ C and C++


def check_c(ctx):
    cc = c_compiler()
    files = programs(ctx, "c", "c")
    bad = {}
    for case, path in files:
        exe = os.path.join(ctx.work, "bin", "c", case)
        os.makedirs(os.path.dirname(exe), exist_ok=True)
        cmd = [cc, "-std=c11", "-Wno-unused-function", "-I", ctx.codegen, path, "-o", exe]
        if ctx.lib:
            cmd += ["-L", ctx.lib, "-lazul", "-lpthread", "-lm", "-ldl", "-Wl,-rpath," + ctx.lib]
        else:
            cmd = [cc, "-std=c11", "-fsyntax-only", "-Wno-unused-function", "-I", ctx.codegen, path]
        p = run(cmd)
        if p.returncode != 0:
            bad[case] = [l for l in p.stderr.splitlines() if "error" in l][:1] or [tail(p.stderr, 3)]
    if bad:
        fail_by_case("c", bad, len(files), "")
    done = f"{len(files)} programs compile with `{os.path.basename(cc)} -std=c11` against azul.h"
    if ctx.lib:
        run_judged("c", files, lambda case, path: [os.path.join(ctx.work, "bin", "c", case)], lib_env(ctx), bad)
        if bad:
            fail_by_case("c", bad, len(files), "")
        done += "; every program links and runs against libazul"
    return done


# The guide whose program for a bucket runs against the local S3 server of AzDrive's tests.
BUCKET_GUIDE = os.path.join(HERE, "..", "docs_pages", "sdk", "own-server.md")
S3_SERVER = os.path.join(HERE, "..", "..", "apps", "drive", "scripts")


def check_bucket(ctx):
    """Builds the program of the guide that opens an S3 bucket, and runs it against a server on this machine.

    The server checks the signature of every request. What the guide writes for the address, the region and the key
    becomes that of the server, and the bucket goes into the path: the server has one host name."""
    blocks = re.findall(r"```c\n(.*?)```", read(BUCKET_GUIDE), re.S)
    program = next((b for b in blocks if "AzStorageDrive_s3(" in b), None)
    if program is None:
        raise Failed("the guide own-server.md has no program for a bucket")
    sys.path.insert(0, S3_SERVER)
    import s3_server  # noqa: PLC0415
    base = os.path.join(ctx.work, "run", "bucket")
    export = os.path.join(base, "report.csv")
    write(export, "a,b\n1,2\n")
    os.makedirs(os.path.join(base, "s3"), exist_ok=True)
    server = s3_server.start(os.path.join(base, "s3"), buckets=["app-files"])
    try:
        for page, local in (
            ("https://s3.eu-central-1.amazonaws.com", server.url),
            ("eu-central-1", s3_server.DEFAULT_REGION),
            ("your-key-id", s3_server.DEFAULT_ACCESS_KEY),
            ("your-secret-key", s3_server.DEFAULT_SECRET_KEY),
            ("/var/exports/report.csv", export),
            ("AzStorageDrive_s3(config)", "AzStorageDrive_s3(AzStorageS3Config_withPathStyle(config, true))"),
        ):
            if page not in program:
                raise Failed(f"the program for a bucket does not say {page!r} any more")
            program = program.replace(page, local)
        source, exe = os.path.join(base, "bucket.c"), os.path.join(base, "bucket")
        write(source, '#include "azul.h"\n#include <inttypes.h>\n#include <stdio.h>\nint main(void) {\n'
              + program + "return 0;\n}\n")
        cmd = [c_compiler(), "-std=c11", "-Wno-unused-function", "-I", ctx.codegen, source]
        cmd += ["-o", exe, "-L", ctx.lib, "-lazul", "-lpthread", "-lm", "-ldl", "-Wl,-rpath," + ctx.lib] if ctx.lib \
            else ["-fsyntax-only"]
        p = run(cmd)
        if p.returncode != 0:
            raise Failed("the program for a bucket does not compile:\n" + tail(p.stderr, 12))
        if not ctx.lib:
            return "the program of the guide compiles"
        p = run([exe], env=lib_env(ctx))
        stored = os.path.join(base, "s3", "app-files", "exports", "report.csv")
        if p.returncode != 0 or "stored 8 bytes" not in p.stdout or not os.path.isfile(stored) or read(stored) != read(export):
            raise Failed(f"the program for a bucket stored nothing (exit {p.returncode}):\n{tail(p.stdout + p.stderr, 12)}\n"
                         f"the server heard: {server.requests()[-4:]}")
        return "the program of the guide links and runs against libazul and a local S3 server"
    finally:
        server.stop()


def std_flag(cxx, number):
    """The flag of a C++ standard: a compiler older than the standard knows only its draft name."""
    probe = subprocess.run([cxx, "-x", "c++", "-fsyntax-only", f"-std=c++{number}", "-"],
                           input="int main(){}", text=True, capture_output=True)
    if probe.returncode == 0:
        return f"-std=c++{number}"
    return {"20": "-std=c++2a", "23": "-std=c++2b"}.get(number, f"-std=c++{number}")


# The C++ standard whose programs all run; of the others the program of the page runs.
RUN_ALL_CPP = "cpp17"


def check_cpp(ctx):
    cxx = shutil.which("clang++") or shutil.which("g++")
    if cxx is None:
        raise Skip("no `clang++` or `g++` on this machine")
    bad = {}
    total = 0
    for number in ("03", "11", "14", "17", "20", "23"):
        lang = f"cpp{number}"
        files = programs(ctx, lang, "cpp")
        flag = std_flag(cxx, number)
        total += len(files)
        built = []
        for case, path in files:
            exe = os.path.join(ctx.work, "bin", lang, case)
            os.makedirs(os.path.dirname(exe), exist_ok=True)
            runs = ctx.lib and (case == REAL or lang == RUN_ALL_CPP)
            if runs:
                cmd = [cxx, flag, "-I", ctx.codegen, path, "-o", exe, "-L", ctx.lib, "-lazul",
                       "-lpthread", "-lm", "-ldl", "-Wl,-rpath," + ctx.lib]
            else:
                cmd = [cxx, flag, "-fsyntax-only", "-I", ctx.codegen, path]
            p = run(cmd)
            if p.returncode != 0:
                bad[f"{lang}/{case}"] = [l for l in p.stderr.splitlines() if "error" in l][:3] or [tail(p.stderr, 3)]
                continue
            if runs:
                built.append((case, path))
        run_judged(lang, built, lambda case, path, lang=lang: [os.path.join(ctx.work, "bin", lang, case)],
                   lib_env(ctx), bad)
    if bad:
        fail_by_case("cpp", bad, total, "")
    return (f"{total} programs of the six standards compile with `{os.path.basename(cxx)}`"
            + (f"; every program of {RUN_ALL_CPP} and `{REAL}` of each standard link and run" if ctx.lib else ""))


# ------------------------------------------------------------------ Go


def check_go(ctx):
    need("go")
    files = programs(ctx, "go", "go")
    proj = os.path.join(ctx.work, "go")
    azul = os.path.join(proj, "azul")
    os.makedirs(azul, exist_ok=True)
    for name in os.listdir(os.path.join(ctx.codegen, "go")):
        src = os.path.join(ctx.codegen, "go", name)
        if os.path.isfile(src) and name not in ("go.mod", "go.sum"):
            link(src, os.path.join(azul, name))
    mod_file = read(os.path.join(ctx.codegen, "go", "go.mod"))
    m = re.search(r"^module\s+(\S+)", mod_file, re.M)
    module = m.group(1) if m else "azul.rs/ui/go"
    write(os.path.join(azul, "go.mod"), mod_file)
    write(os.path.join(proj, "go.mod"),
          f"module cases\n\ngo 1.21\n\nrequire {module} v0.0.0\n\nreplace {module} => ./azul\n")
    sum_path = os.path.join(ctx.codegen, "go", "go.sum")
    if os.path.exists(sum_path):
        shutil.copy(sum_path, os.path.join(proj, "go.sum"))
    for case, path in files:
        # the import of the library is the module of the generated package, under the name the program uses
        write(os.path.join(proj, "cmd", case, "main.go"),
              read(path).replace('"azlin.io/azul"', f'azul "{module}"'))
    env = dict(os.environ, GOFLAGS="-mod=mod", GOMAXPROCS="3")
    run(["go", "mod", "tidy"], cwd=proj, env=env)
    p = run(["go", "build", "-o", os.path.join(proj, "bin") + os.sep, "./cmd/..."], cwd=proj, env=env, timeout=1800)
    if p.returncode != 0:
        outp = p.stdout + p.stderr
        hit = blame_cases(outp, files, r"cmd[/\\](\w+)[/\\]main\.go")
        fail_by_case("go", hit, len(files), tail(outp, 40))
    done = f"{len(files)} programs compile with `go build` against the generated package"
    if ctx.lib:
        bad = {}
        run_judged("go", files, lambda case, path: [os.path.join(proj, "bin", case)],
                   dict(lib_env(ctx), GOFLAGS="-mod=mod"), bad)
        if bad:
            fail_by_case("go", bad, len(files), "")
        done += "; every program runs against libazul"
    return done


# ------------------------------------------------------------------ C#, Java, Kotlin, Scala


def split_csharp(text):
    """The `using` lines and the statements of a program of top-level statements."""
    usings, body = [], []
    for line in text.splitlines():
        if not body and (re.fullmatch(r"using [\w.]+;", line.strip()) or not line.strip()):
            if line.strip():
                usings.append(line)
            continue
        body.append(line)
    return usings, body


def check_csharp(ctx):
    need("dotnet")
    files = programs(ctx, "csharp", "cs")
    proj, _ = csharp_project(ctx, "cases", extra_nowarn=";CS8321")
    # A program of top-level statements may stand alone only: each becomes the method `Run` of a class.
    for case, path in files:
        usings, body = split_csharp(read(path))
        text = "\n".join(usings) + f"\n\npublic static class Case_{case}\n{{\n    public static void Run()\n    {{\n"
        text += "\n".join("        " + l for l in body) + "\n    }\n}\n"
        write(os.path.join(proj, "cases", f"{case}.cs"), text)
    arms = "".join(f'            case "{case}": Case_{case}.Run(); break;\n' for case, _ in files)
    write(os.path.join(proj, "Check.cs"),
          "public static class Check\n{\n    public static int Main(string[] args)\n    {\n"
          f"        switch (args[0])\n        {{\n{arms}        }}\n        return 0;\n    }}\n}}\n")
    p = run(["dotnet", "build", "-c", "Release", "-nologo", "-v", "q", "-clp:ErrorsOnly"], cwd=proj)
    if p.returncode != 0:
        outp = p.stdout + p.stderr
        hit = blame_cases(outp, files, r"cases[/\\](\w+)\.cs\(")
        fail_by_case("csharp", hit, len(files), tail(outp, 40))
    done = f"{len(files)} programs compile with `dotnet build`, in one assembly with Azul.cs"
    if ctx.lib:
        bad = {}
        run_judged("csharp", files,
                   lambda case, path: ["dotnet", "run", "--no-build", "-c", "Release", "--project", proj, "--", case],
                   lib_env(ctx), bad)
        if bad:
            fail_by_case("csharp", bad, len(files), "")
        done += "; every program runs against libazul"
    return done


def check_java(ctx):
    need("javac")
    files = programs(ctx, "java", "java")
    jar = jna_jar(ctx)
    out = os.path.join(ctx.work, "java-classes")
    os.makedirs(out, exist_ok=True)
    snip = os.path.join(ctx.work, "java-cases")
    for case, path in files:
        text = read(path).replace("public class Example", f"public class Example_{case}", 1)
        write(os.path.join(snip, f"Example_{case}.java"), text)
    sources = sorted(glob.glob(os.path.join(ctx.codegen, "java", "*.java"))) + sorted(glob.glob(os.path.join(snip, "*.java")))
    listing = os.path.join(ctx.work, "java-sources.txt")
    write(listing, "\n".join(sources) + "\n")
    p = run(["javac", "-proc:none", "-nowarn", "-J-Xmx4g", "-cp", jar, "-d", out, f"@{listing}"], timeout=3600)
    if p.returncode != 0:
        outp = p.stdout + p.stderr
        hit = blame_cases(outp, files, r"Example_(\w+)\.java:")
        fail_by_case("java", hit, len(files), tail(outp, 40))
    done = f"{len(files)} programs compile with `javac` against the generated classes"
    if ctx.lib:
        bad = {}
        run_judged("java", files,
                   lambda case, path: ["java", f"-Djna.library.path={ctx.lib}", "-cp", f"{out}:{jar}", f"Example_{case}"],
                   lib_env(ctx), bad)
        if bad:
            fail_by_case("java", bad, len(files), "")
        done += "; every program runs against libazul"
    return done


def check_kotlin(ctx):
    need("kotlinc")
    files = programs(ctx, "kotlin", "kt")
    jar = jna_jar(ctx)
    out = os.path.join(ctx.work, "kotlin-classes")
    os.makedirs(out, exist_ok=True)
    snip = os.path.join(ctx.work, "kotlin-cases")
    for case, path in files:
        # every program has a top-level `main`: a package for each
        write(os.path.join(snip, f"{case}.kt"), f"package case_{case}\n\n" + read(path))
    p = run(["kotlinc", "-J-Xmx6g", "-nowarn", "-cp", jar, "-d", out,
             os.path.join(ctx.codegen, "kotlin", "Azul.kt"), snip], timeout=3000)
    if p.returncode != 0:
        outp = p.stdout + p.stderr
        hit = blame_cases(outp, files, r"kotlin-cases[/\\](\w+)\.kt:")
        fail_by_case("kotlin", hit, len(files), tail(outp, 40))
    return f"{len(files)} programs compile with `kotlinc` against Azul.kt"


def check_scala(ctx):
    cli = shutil.which("scala-cli")
    if cli is None:
        raise Skip("no `scala-cli` on this machine")
    files = programs(ctx, "scala", "scala")
    jar = jna_jar(ctx)
    snip = os.path.join(ctx.work, "scala-cases")
    for case, path in files:
        write(os.path.join(snip, f"{case}.scala"),
              read(path).replace("object Example ", f"object Example_{case} ", 1))
    p = run([cli, "compile", "--server=false", "--jvm", "17", "--jar", jar,
             os.path.join(ctx.codegen, "java"), snip], timeout=2400)
    if p.returncode != 0:
        outp = re.sub(r"\x1b\[[0-9;]*m", "", p.stdout + p.stderr)
        lines = outp.splitlines()
        blocks = {}
        for i, line in enumerate(lines):
            m = re.search(r"scala-cases[/\\](\w+)\.scala:", line)
            if m and line.startswith("--"):
                blocks.setdefault(m.group(1), ["\n".join(lines[i:i + 7])])
        fail_by_case("scala", blocks, len(files), tail(outp, 40))
    return f"{len(files)} programs compile with `scala-cli` against the Java binding"


# ------------------------------------------------------------------ the other compiled languages


def check_haskell(ctx):
    need("ghc")
    files = programs(ctx, "haskell", "hs")
    proj = os.path.join(ctx.work, "haskell")
    names = []
    for case, path in files:
        text = read(path).replace("module Main where", f"module Case_{case} where", 1)
        names.append(write_ret(os.path.join(proj, "cases", f"Case_{case}.hs"), text))
    src = os.path.join(ctx.codegen, "haskell", "src")
    p = run(["ghc", "-fno-code", "-j4", "+RTS", "-M6g", "-RTS", "-i" + src, "-icases",
             "-package", "base", "-package", "bytestring", "-package", "containers",
             "-package", "text", "-package", "transformers", "-package", "mtl"] + names, cwd=proj, timeout=3600)
    if p.returncode != 0:
        outp = p.stdout + p.stderr
        hit = blame_cases(outp, files, r"Case_(\w+)\.hs:\d+:\d+: error", after=6)
        fail_by_case("haskell", hit, len(files), tail(outp, 40))
    return f"{len(files)} programs type-check with `ghc -fno-code` against the generated modules"


def check_ocaml(ctx):
    need("ocamlfind")
    files = programs(ctx, "ocaml", "ml")
    proj = ocaml_project(ctx, "cases")
    for case, path in files:
        write(os.path.join(proj, "cases", f"case_{case}.ml"), read(path))
    p = ocaml_build(proj, "cases")
    if p.returncode != 0:
        outp = p.stdout + p.stderr
        hit = {}
        lines = outp.splitlines()
        for i, line in enumerate(lines):
            m = re.match(r'File "cases[/\\]case_(\w+)\.ml", (.*)', line)
            if m and m.group(1) not in hit:
                hit[m.group(1)] = [" | ".join(l.strip() for l in lines[i:i + 5] if l.strip())]
        fail_by_case("ocaml", hit, len(files), tail(outp, 40))
    return f"{len(files)} programs compile with `dune build` against the generated library"


def check_pascal(ctx):
    need("fpc")
    files = programs(ctx, "pascal", "pas")
    proj, out = pascal_binding(ctx)
    bad = {}
    for case, path in files:
        cmd = fpc_command(proj, out, path)
        if ctx.lib:
            cmd += ["-k-L" + ctx.lib, "-k-rpath=" + ctx.lib, "-o" + os.path.join(proj, "bin_" + case)]
        else:
            cmd += ["-Cn"]  # compile, do not link
        p = run(cmd, cwd=proj, timeout=900)
        if p.returncode != 0:
            bad[case] = [l for l in (p.stdout + p.stderr).splitlines()
                         if "Error" in l or "Fatal" in l or "undefined reference" in l or "cannot find" in l][:4]
    if bad:
        fail_by_case("pascal", bad, len(files), "")
    done = f"{len(files)} programs compile with `fpc` against azul.pas"
    if ctx.lib:
        run_judged("pascal", files, lambda case, path: [os.path.join(proj, "bin_" + case)], lib_env(ctx), bad)
        if bad:
            fail_by_case("pascal", bad, len(files), "")
        done += "; every program links and runs against libazul"
    return done


# gfortran reads the module `azul` again for every file (80 to 110 s each on the runner): a sample.
FORTRAN_SAMPLE = (REAL, "list_files", "resolve_conflict", "backup_folder")


def check_fortran(ctx):
    gf = need("gfortran")
    files = programs(ctx, "fortran", "f90")
    sample = [(c, p) for c, p in files if c in FORTRAN_SAMPLE]
    flags = fortran_binding(ctx, gf)
    bad = {}
    for case, path in sample:
        p = run([gf, "-fsyntax-only"] + flags + [path], timeout=900)
        if p.returncode != 0:
            bad[case] = [l.strip() for l in p.stderr.splitlines() if "Error" in l][:1] or [tail(p.stderr, 3)]
    if bad:
        fail_by_case("fortran", bad, len(sample), "")
    return (f"{len(sample)} of {len(files)} programs (a sample, 80 to 110 s each) compile with "
            "`gfortran -fsyntax-only` against the azul modules")


def check_d(ctx):
    tool = shutil.which("dmd") or shutil.which("ldc2")
    if tool is None:
        raise Skip("no `ldc2` or `dmd` on this machine")
    files = programs(ctx, "d", "d")
    flag = ["-o-"] if "ldc2" in tool else ["-o-", "-c"]
    p = run([tool] + flag + ["-I" + ctx.codegen] + [path for _, path in files], timeout=3000)
    if p.returncode != 0:
        outp = p.stdout + p.stderr
        hit = blame_cases(outp, files, r"[/\\]([^/\\:(]+)\.d\(\d+(?:,\d+)?\): Error")
        fail_by_case("d", hit, len(files), tail(outp, 40))
    return f"{len(files)} programs compile with `{os.path.basename(tool)}` against azul.d"


CHECKS = {
    # the quick ones first, so that a log that ends early still says something
    "python": check_python,
    "node": check_node,
    "ruby": check_ruby,
    "lua": check_lua,
    "c": check_c,
    "bucket": check_bucket,
    "cpp": check_cpp,
    "go": check_go,
    "csharp": check_csharp,
    "java": check_java,
    "d": check_d,
    "pascal": check_pascal,
    "ocaml": check_ocaml,
    "kotlin": check_kotlin,
    "scala": check_scala,
    "haskell": check_haskell,
    "fortran": check_fortran,
}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("snippets")
    ap.add_argument("codegen")
    ap.add_argument("--work", default="sdk-check-work")
    ap.add_argument("--lib", default=None, help="the folder of libazul (runs the programs `sync_folder`)")
    ap.add_argument("--pyext", default=None, help="the folder of the Python extension, azul.so (runs `sync_folder` in Python)")
    ap.add_argument("--require", default="", help="languages that may not be skipped")
    ap.add_argument("langs", nargs="*")
    args = ap.parse_args()
    ctx = Ctx(args.snippets, args.codegen, args.work, args.lib, args.pyext)
    os.makedirs(ctx.work, exist_ok=True)
    langs = args.langs or list(CHECKS)
    required = {l for l in args.require.split(",") if l}
    failed = []
    board = []
    for lang in langs:
        log(f"[sdk-snippets] {lang} ...")
        try:
            message = CHECKS[lang](ctx)
            log(f"[sdk-snippets] {lang}: {message}")
            board.append((lang, "built" + (" and ran" if ctx.lib and "runs" in message or "links" in message else ""), message))
        except Skip as e:
            log(f"[sdk-snippets] {lang}: skipped, {e}")
            board.append((lang, "skipped", str(e)))
            if lang in required:
                failed.append(lang)
        except Failed as e:
            log(f"[sdk-snippets] {lang}: FAILED, {e}")
            board.append((lang, "FAILED", str(e).splitlines()[0]))
            failed.append(lang)
        except subprocess.TimeoutExpired as e:
            log(f"[sdk-snippets] {lang}: FAILED, timeout after {e.timeout}s")
            board.append((lang, "FAILED", f"timeout after {e.timeout}s"))
            failed.append(lang)
        except Exception:  # a fault of the checker itself must not hide the other languages
            log(f"[sdk-snippets] {lang}: FAILED, the checker broke:\n{traceback.format_exc()}")
            board.append((lang, "FAILED", "the checker broke"))
            failed.append(lang)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        # the board of the run: one row for each language
        with open(summary, "a", encoding="utf-8") as f:
            f.write("### Sync SDK programs, by language\n\n| language | result | what was checked |\n|---|---|---|\n")
            for lang, result, message in board:
                f.write(f"| {lang} | {result} | {message.replace('|', '/')} |\n")
    if failed:
        log(f"[sdk-snippets] not green: {', '.join(failed)}")
        return 1
    log("[sdk-snippets] every checked language is green")
    return 0


if __name__ == "__main__":
    sys.exit(main())
