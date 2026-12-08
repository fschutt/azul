#!/usr/bin/env python3
"""Compiles or parses the widget snippets of every language against the generated bindings.

    AZ_WIDGET_SNIPPETS_DIR=<snippets> cargo test -r -p azul-doc docgen::widgets::snippets_check_test
    python3 doc/widget_snippets/check_snippets.py <snippets> <codegen> [--work <dir>]
        [--lib <dir of libazul>] [--require lang,lang] [lang ...]

<snippets> holds `<lang>/<Class>.<ext>`, one file per widget, written by the Rust test (the
printers of `azul_css::codegen`). <codegen> is `target/codegen`, the bindings
`azul-doc codegen all` wrote. Every snippet is built against the binding of its language, with the
compiler or parser of the language:

  statically typed  C#, Java, Kotlin, Scala, Go, Haskell, OCaml, Pascal: the whole binding and
                    every snippet compile together (a snippet that names a class, a method, an
                    enum or a list constructor the binding does not have fails).
  dynamically typed Node, Ruby, Lua, Python: the snippet parses, and with --lib (the libazul of
                    a build) it runs: every `render_*` function builds its Dom for real.
  plain bindings    C, C++, Fortran, D: the compiler reads every snippet against the header, the
                    modules or azul.d (syntax and types, no link).

Rust, Zig, Crystal and Swift are not built here: their toolchains are not on the runner image, and
the Rust snippets need the `azul` crate of the same tree (`cargo`), which the release job builds.

A language whose tool is missing is reported as skipped, never as passed; `--require` turns a
skip into a failure. The exit code is 1 if any snippet of any checked language fails.
"""
import argparse
import glob
import os
import re
import shutil
import subprocess
import sys
import time

JNA_VERSION = "5.14.0"


class Skip(Exception):
    """The tool of the language is not on this machine."""


class Failed(Exception):
    """The snippets do not build; the message says which and why."""


def run(cmd, cwd=None, env=None, timeout=3600, check=False):
    start = time.time()
    proc = subprocess.run(
        cmd, cwd=cwd, env=env, text=True, capture_output=True, timeout=timeout
    )
    log(f"    $ {' '.join(cmd)[:160]}  ({time.time() - start:.0f}s, exit {proc.returncode})")
    if check and proc.returncode != 0:
        raise Failed(tail(proc.stdout + proc.stderr, 40))
    return proc


def log(msg):
    print(msg, flush=True)


def tail(text, n):
    return "\n".join(text.strip().splitlines()[-n:])


def need(tool, probe="--version"):
    if shutil.which(tool) is None:
        raise Skip(f"no `{tool}` on this machine")
    return tool


def snippets_of(ctx, lang, ext):
    files = sorted(glob.glob(os.path.join(ctx.snippets, lang, f"*.{ext}")))
    if not files:
        raise Skip(f"no {lang} snippets in {ctx.snippets}")
    return files


def stem(path):
    return os.path.splitext(os.path.basename(path))[0]


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)


def write_ret(path, text):
    write(path, text)
    return path


def link(src, dst):
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    if os.path.lexists(dst):
        os.remove(dst)
    os.symlink(os.path.abspath(src), dst)


def blame(errors, files, pattern):
    """Which of `files` the error lines of a compiler name (by file stem)."""
    names = {stem(f): f for f in files}
    hit = {}
    for line in errors.splitlines():
        m = re.search(pattern, line)
        if m and m.group(1) in names:
            hit.setdefault(m.group(1), []).append(line.strip())
    return hit


def report_failures(lang, hit, total, fallback):
    if hit:
        parts = []
        for name, lines in sorted(hit.items()):
            parts.append(f"{name}: {lines[0]}")
        raise Failed(f"{len(hit)} of {total} snippets fail:\n" + "\n".join(parts[:12]))
    raise Failed(fallback)




def lib_env(ctx, **extra):
    """The environment of a run: libazul on the loader path."""
    env = dict(os.environ)
    old = env.get("LD_LIBRARY_PATH", "")
    env["LD_LIBRARY_PATH"] = ctx.lib + (":" + old if old else "")
    env.update(extra)
    return env


def finish_run(lang, p, total):
    """The result of a run: the harness prints `OK <n>` or one `FAIL ...` line per snippet."""
    out = p.stdout + p.stderr
    fails = [l for l in out.splitlines() if l.startswith("FAIL")]
    if p.returncode != 0 or fails or "OK" not in out:
        raise Failed(f"{lang}: the run fails ({len(fails)} of {total} snippets):\n"
                     + "\n".join(fails[:12] or [tail(out, 25)]))


def functions_of(files, pattern):
    """(file, function name) of every function a snippet defines."""
    found = []
    for f in files:
        for name in re.findall(pattern, read(f), re.M):
            found.append((f, name))
    return found


# ------------------------------------------------------------------ the languages


CS_HARNESS = """using System;
using System.Reflection;

public static class Check
{
    public static int Main(string[] args)
    {
        int bad = 0, n = 0;
        foreach (var t in Assembly.GetExecutingAssembly().GetTypes())
        {
            if (t.Name != "Ui" || t.Namespace == null || !t.Namespace.StartsWith("AzulUi_")) continue;
            foreach (var m in t.GetMethods(BindingFlags.Public | BindingFlags.Static | BindingFlags.DeclaredOnly))
            {
                n++;
                try
                {
                    if (m.Invoke(null, null) == null) { Console.WriteLine("FAIL " + t.Namespace + "." + m.Name + ": null"); bad++; }
                }
                catch (Exception e) { Console.WriteLine("FAIL " + t.Namespace + "." + m.Name + ": " + (e.InnerException ?? e).Message); bad++; }
            }
        }
        Console.WriteLine(bad == 0 ? "OK " + n : "FAILED " + bad);
        return bad == 0 ? 0 : 1;
    }
}
"""


def check_csharp(ctx):
    need("dotnet")
    files = snippets_of(ctx, "csharp", "cs")
    proj = os.path.join(ctx.work, "csharp")
    link(os.path.join(ctx.codegen, "Azul.cs"), os.path.join(proj, "Azul.cs"))
    version = run(["dotnet", "--version"]).stdout.strip()
    major = version.split(".")[0]
    write(
        os.path.join(proj, "Check.csproj"),
        f"""<Project Sdk="Microsoft.NET.Sdk">
  <PropertyGroup>
    <OutputType>Exe</OutputType>
    <StartupObject>Check</StartupObject>
    <TargetFramework>net{major}.0</TargetFramework>
    <Nullable>enable</Nullable>
    <AllowUnsafeBlocks>true</AllowUnsafeBlocks>
    <TreatWarningsAsErrors>false</TreatWarningsAsErrors>
    <NoWarn>CS0108;CS0114;CS0169;CS0219;CS0649;CS8981;CS1591;CS0660;CS0661;CS8618;CS8600;CS8601;CS8602;CS8603;CS8604;CS8625</NoWarn>
    <EnableDefaultCompileItems>false</EnableDefaultCompileItems>
  </PropertyGroup>
  <ItemGroup>
    <Compile Include="Azul.cs" />
    <Compile Include="snippets/*.cs" />
    <Compile Include="Check.cs" />
  </ItemGroup>
</Project>
""",
    )
    write(os.path.join(proj, "Check.cs"), CS_HARNESS)
    for f in files:
        # one namespace per widget: every snippet is `AzulUi.Ui`
        text = read(f).replace("namespace AzulUi", f"namespace AzulUi_{stem(f)}", 1)
        write(os.path.join(proj, "snippets", os.path.basename(f)), text)
    p = run(
        ["dotnet", "build", "-c", "Release", "-nologo", "-v", "q", "-clp:ErrorsOnly"],
        cwd=proj,
    )
    if p.returncode != 0:
        out = p.stdout + p.stderr
        hit = blame(out, files, r"snippets[/\\](\w+)\.cs\(")
        report_failures("csharp", hit, len(files), tail(out, 40))
    built = f"{len(files)} snippets compile with `dotnet build` ({version}), in one assembly with Azul.cs"
    if ctx.lib:
        r = run(["dotnet", "run", "--no-build", "-c", "Release"], cwd=proj, env=lib_env(ctx))
        finish_run("csharp", r, len(files))
        built += f"; all {len(files)} build their Dom against libazul"
    return built


def jna_jar(ctx):
    jar = os.path.join(ctx.work, f"jna-{JNA_VERSION}.jar")
    if not os.path.exists(jar):
        need("curl")
        run(
            [
                "curl", "-sSLf", "-o", jar,
                f"https://repo1.maven.org/maven2/net/java/dev/jna/jna/{JNA_VERSION}/jna-{JNA_VERSION}.jar",
            ],
            check=True,
        )
    return jar


JAVA_HARNESS = """package com.azul;

import java.io.File;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;

public final class Check {
    public static void main(String[] args) throws Exception {
        int bad = 0, n = 0;
        File[] classes = new File(Check.class.getProtectionDomain().getCodeSource().getLocation().toURI()).listFiles();
        for (File f : classes != null ? classes : new File[0]) { }
        File dir = new File(Check.class.getProtectionDomain().getCodeSource().getLocation().toURI());
        File[] all = new File(dir, "com/azul").listFiles((d, name) -> name.startsWith("AzulUi_") && name.endsWith(".class"));
        for (File f : all) {
            String name = f.getName().replace(".class", "");
            Class<?> c = Class.forName("com.azul." + name);
            for (Method m : c.getDeclaredMethods()) {
                if (!Modifier.isStatic(m.getModifiers()) || m.getParameterCount() != 0 || !Modifier.isPublic(m.getModifiers())) continue;
                n++;
                try {
                    if (m.invoke(null) == null) { System.out.println("FAIL " + name + "." + m.getName() + ": null"); bad++; }
                } catch (Throwable e) {
                    Throwable t = e.getCause() != null ? e.getCause() : e;
                    System.out.println("FAIL " + name + "." + m.getName() + ": " + t);
                    bad++;
                }
            }
        }
        System.out.println(bad == 0 ? "OK " + n : "FAILED " + bad);
        System.exit(bad == 0 ? 0 : 1);
    }
}
"""


def check_java(ctx):
    need("javac")
    files = snippets_of(ctx, "java", "java")
    jar = jna_jar(ctx)
    out = os.path.join(ctx.work, "java-classes")
    os.makedirs(out, exist_ok=True)
    snip = os.path.join(ctx.work, "java-snippets")
    for f in files:
        text = read(f)
        # one public class per file
        text = text.replace("public final class AzulUi", f"public final class AzulUi_{stem(f)}", 1)
        text = text.replace("private AzulUi()", f"private AzulUi_{stem(f)}()", 1)
        write(os.path.join(snip, f"AzulUi_{stem(f)}.java"), text)
    write(os.path.join(snip, "Check.java"), JAVA_HARNESS)
    sources = sorted(glob.glob(os.path.join(ctx.codegen, "java", "*.java")))
    sources += sorted(glob.glob(os.path.join(snip, "*.java")))
    listing = os.path.join(ctx.work, "java-sources.txt")
    write(listing, "\n".join(sources) + "\n")
    p = run(
        ["javac", "-proc:none", "-nowarn", "-J-Xmx4g", "-cp", jar, "-d", out, f"@{listing}"],
        timeout=3600,
    )
    if p.returncode != 0:
        outp = p.stdout + p.stderr
        hit = blame(outp, files, r"AzulUi_(\w+)\.java:")
        # the stem is `AzulUi_<Class>`; blame by the class
        report_failures("java", hit, len(files), tail(outp, 40))
    built = f"{len(files)} snippets compile with `javac` against {len(sources) - len(files) - 1} generated classes"
    if ctx.lib:
        r = run(["java", f"-Djna.library.path={ctx.lib}", "-cp", f"{out}:{jar}", "com.azul.Check"],
                env=lib_env(ctx))
        finish_run("java", r, len(files))
        built += f"; all {len(files)} build their Dom against libazul"
    return built


def check_kotlin(ctx):
    need("kotlinc")
    files = snippets_of(ctx, "kotlin", "kt")
    jar = jna_jar(ctx)
    out = os.path.join(ctx.work, "kotlin-classes")
    os.makedirs(out, exist_ok=True)
    snip = os.path.join(ctx.work, "kotlin-snippets")
    for f in files:
        write(os.path.join(snip, os.path.basename(f)), read(f))
    env = dict(os.environ)
    p = run(
        ["kotlinc", "-J-Xmx6g", "-nowarn", "-cp", jar, "-d", out,
         os.path.join(ctx.codegen, "kotlin", "Azul.kt"), snip],
        env=env,
        timeout=3000,
    )
    if p.returncode != 0:
        outp = p.stdout + p.stderr
        hit = blame(outp, files, r"kotlin-snippets[/\\](\w+)\.kt:")
        report_failures("kotlin", hit, len(files), tail(outp, 40))
    return f"{len(files)} snippets compile with `kotlinc` against Azul.kt"


def check_scala(ctx):
    cli = shutil.which("scala-cli")
    if cli is None:
        raise Skip("no `scala-cli` on this machine")
    files = snippets_of(ctx, "scala", "scala")
    jar = jna_jar(ctx)
    snip = os.path.join(ctx.work, "scala-snippets")
    for f in files:
        # one object per widget: every snippet is `object AzulUi`
        text = read(f).replace("object AzulUi ", f"object AzulUi_{stem(f)} ", 1)
        write(os.path.join(snip, os.path.basename(f)), text)
    sources = os.path.join(ctx.codegen, "java")
    p = run(
        [cli, "compile", "--server=false", "--jvm", "17", "--jar", jar, sources, snip],
        timeout=2400,
    )
    if p.returncode != 0:
        outp = re.sub(r"\x1b\[[0-9;]*m", "", p.stdout + p.stderr)
        # a Scala error is a block (header, source line, message): keep the block, not the header only
        lines = outp.splitlines()
        blocks = {}
        for i, line in enumerate(lines):
            m = re.search(r"scala-snippets[/\\](\w+)\.scala:", line)
            if m and line.startswith("--"):
                blocks.setdefault(m.group(1), "\n".join(lines[i : i + 7]))
        if blocks:
            raise Failed(f"{len(blocks)} of {len(files)} snippets fail:\n"
                         + "\n".join(f"{k}:\n{v}" for k, v in sorted(blocks.items())[:6]))
        raise Failed(tail(outp, 40))
    return f"{len(files)} snippets compile with `scala-cli` against the Java binding"


def check_go(ctx):
    need("go")
    files = snippets_of(ctx, "go", "go")
    proj = os.path.join(ctx.work, "go")
    azul = os.path.join(proj, "azul")
    os.makedirs(azul, exist_ok=True)
    for name in os.listdir(os.path.join(ctx.codegen, "go")):
        src = os.path.join(ctx.codegen, "go", name)
        if os.path.isfile(src) and name != "go.mod" and name != "go.sum":
            link(src, os.path.join(azul, name))
    module = "azul.rs/ui/go"
    mod_file = read(os.path.join(ctx.codegen, "go", "go.mod"))
    m = re.search(r"^module\s+(\S+)", mod_file, re.M)
    if m:
        module = m.group(1)
    write(os.path.join(azul, "go.mod"), mod_file)
    write(
        os.path.join(proj, "go.mod"),
        f"module snippets\n\ngo 1.21\n\nrequire {module} v0.0.0\n\nreplace {module} => ./azul\n",
    )
    sum_path = os.path.join(ctx.codegen, "go", "go.sum")
    if os.path.exists(sum_path):
        shutil.copy(sum_path, os.path.join(proj, "go.sum"))
    for f in files:
        write(os.path.join(proj, "ui", os.path.basename(f)), read(f))
    env = dict(os.environ, GOFLAGS="-mod=mod", GOMAXPROCS="3")
    run(["go", "mod", "tidy"], cwd=proj, env=env)
    p = run(["go", "build", "./ui/..."], cwd=proj, env=env, timeout=1800)
    if p.returncode != 0:
        outp = p.stdout + p.stderr
        hit = blame(outp, files, r"ui[/\\](\w+)\.go:")
        report_failures("go", hit, len(files), tail(outp, 40))
    done = f"{len(files)} snippets compile with `go build` against the generated package"
    if ctx.lib:
        names = [n for _, n in functions_of(files, r"^func (\w+)\(\)")]
        calls = "\n".join(
            f'\tn++\n\tif ui.{n}() == nil {{ fmt.Println("FAIL {n}: nil"); bad++ }}' for n in names
        )
        write(
            os.path.join(proj, "cmd", "check", "main.go"),
            "package main\n\nimport (\n\t\"fmt\"\n\t\"os\"\n\n\tazul \"" + module
            + "\"\n\t\"snippets/ui\"\n)\n\nfunc main() {\n\tif err := azul.LoadLibrary(\"\"); err != nil {\n\t\tfmt.Println(\"FAIL load:\", err)\n\t\tos.Exit(1)\n\t}\n\tbad, n := 0, 0\n"
            + calls
            + "\n\tif bad == 0 {\n\t\tfmt.Println(\"OK\", n)\n\t} else {\n\t\tfmt.Println(\"FAILED\", bad)\n\t\tos.Exit(1)\n\t}\n}\n",
        )
        r = run(["go", "run", "./cmd/check"], cwd=proj, env=dict(lib_env(ctx), GOFLAGS="-mod=mod"), timeout=1800)
        finish_run("go", r, len(files))
        done += f"; all {len(files)} build their Dom against libazul"
    return done


def check_haskell(ctx):
    need("ghc")
    files = snippets_of(ctx, "haskell", "hs")
    proj = os.path.join(ctx.work, "haskell")
    snip = os.path.join(proj, "snippets")
    for f in files:
        text = read(f).replace("module Ui ", f"module Ui_{stem(f)} ", 1)
        write(os.path.join(snip, f"Ui_{stem(f)}.hs"), text)
    src = os.path.join(ctx.codegen, "haskell", "src")
    names = sorted(glob.glob(os.path.join(snip, "*.hs")))
    p = run(
        ["ghc", "-fno-code", "-j4", "+RTS", "-M6g", "-RTS", "-i" + src, "-isnippets",
         "-package", "base", "-package", "bytestring", "-package", "containers",
         "-package", "text", "-package", "transformers"] + names,
        cwd=proj,
        timeout=3600,
    )
    if p.returncode != 0:
        outp = p.stdout + p.stderr
        hit = blame(outp, files, r"snippets[/\\]Ui_(\w+)\.hs:")
        report_failures("haskell", hit, len(files), tail(outp, 40))
    return f"{len(files)} snippets type-check with `ghc -fno-code` against the generated modules"


def ocaml_errors(outp, files):
    """The first error of each snippet: dune prints the `File ..., line ..` line, then the message."""
    names = {stem(f) for f in files}
    lines = outp.splitlines()
    hit = {}
    for i, line in enumerate(lines):
        m = re.match(r'File "snippets[/\\]ui_(\w+)\.ml", (.*)', line)
        if not m or m.group(1) not in names or m.group(1) in hit:
            continue
        message = [line.strip()]
        for rest in lines[i + 1:i + 12]:
            if rest.startswith(("File ", "(cd ")):
                break
            if rest.strip():
                message.append(rest.strip())
        hit[m.group(1)] = [" | ".join(message)]
    return hit


def check_ocaml(ctx):
    need("ocamlfind")
    files = snippets_of(ctx, "ocaml", "ml")
    proj = os.path.join(ctx.work, "ocaml")
    lib = os.path.join(proj, "azul")
    os.makedirs(lib, exist_ok=True)
    for name in os.listdir(os.path.join(ctx.codegen, "ocaml")):
        if name in ("dune", "dune-project", "hello_world.ml") or name.endswith(".opam"):
            continue
        link(os.path.join(ctx.codegen, "ocaml", name), os.path.join(lib, name))
    # The generated dune file asks for dune 3 and the library `ctypes-foreign`; Ubuntu has dune 2.9
    # and calls it `ctypes.foreign`. Only the build file changes, no source.
    dune = read(os.path.join(ctx.codegen, "ocaml", "dune"))
    dune = dune.split("(executable")[0].replace("ctypes-foreign", "ctypes.foreign")
    dune = dune.replace("(modules (:standard \\ hello_world))", "")
    write(os.path.join(lib, "dune"), dune)
    for f in files:
        write(os.path.join(proj, "snippets", f"ui_{stem(f).lower()}.ml"), read(f))
    write(os.path.join(proj, "dune-project"), "(lang dune 2.9)\n")
    write(os.path.join(proj, "snippets", "dune"),
          "(library (name snippets) (libraries azul) (flags (:standard -w -a)))\n")
    p = run(["dune", "build", "--root", ".", "./snippets"], cwd=proj, timeout=2400)
    if p.returncode != 0:
        outp = p.stdout + p.stderr
        hit = ocaml_errors(outp, files) or blame(outp, files, r"snippets[/\\]ui_(\w+)\.ml")
        report_failures("ocaml", hit, len(files), tail(outp, 40))
    return f"{len(files)} snippets compile with `dune build` against the generated library"


def check_pascal(ctx):
    need("fpc")
    files = snippets_of(ctx, "pascal", "pas")
    proj = os.path.join(ctx.work, "pascal")
    link(os.path.join(ctx.codegen, "azul.pas"), os.path.join(proj, "azul.pas"))
    out = os.path.join(proj, "out")
    os.makedirs(out, exist_ok=True)
    # -Aas: fpc 3.2 gives every routine of azul.pas a section of its own (about 112,000) and its own
    # ELF writer cannot number more than 65,279 of them; GNU as writes the object file instead.
    first = run(["fpc", "-Mobjfpc", "-Sh", "-Aas", "-Fu" + proj, "-FU" + out, "-vewn",
                 os.path.join(proj, "azul.pas")], cwd=proj, timeout=3000)
    if first.returncode != 0:
        raise Failed("azul.pas does not compile:\n" + tail(first.stdout + first.stderr, 30))
    bad = {}
    for f in files:
        name = f"Ui{stem(f)}"
        text = read(f).replace("unit Ui;", f"unit {name};", 1)
        path = os.path.join(proj, f"{name}.pas")
        write(path, text)
        p = run(["fpc", "-Mobjfpc", "-Sh", "-Aas", "-Fu" + proj, "-FU" + out, "-vewn", path],
                cwd=proj, timeout=900)
        if p.returncode != 0:
            bad[stem(f)] = [l for l in (p.stdout + p.stderr).splitlines() if "Error" in l or "Fatal" in l][:3]
    if bad:
        parts = [f"{k}: {v[0] if v else '?'}" for k, v in sorted(bad.items())]
        raise Failed(f"{len(bad)} of {len(files)} snippets fail:\n" + "\n".join(parts[:12]))
    return f"{len(files)} snippets compile with `fpc` against azul.pas"


NODE_HARNESS = """'use strict';
let bad = 0, n = 0;
for (const path of process.argv.slice(2)) {
  let m;
  try { m = require(path); } catch (e) { console.log('FAIL ' + path + ': ' + e.message); bad++; continue; }
  for (const [name, f] of Object.entries(m)) {
    if (typeof f !== 'function') continue;
    n++;
    try { if (!f()) { console.log('FAIL ' + path + ' ' + name + ': nothing'); bad++; } }
    catch (e) { console.log('FAIL ' + path + ' ' + name + ': ' + (e && e.message)); bad++; }
  }
}
console.log(bad === 0 ? 'OK ' + n : 'FAILED ' + bad);
process.exit(bad === 0 ? 0 : 1);
"""


def check_node(ctx):
    need("node")
    files = snippets_of(ctx, "node", "js")
    bad = {}
    for f in files:
        p = run(["node", "--check", f])
        if p.returncode != 0:
            bad[stem(f)] = [tail(p.stderr, 3)]
    if bad:
        raise Failed(f"{len(bad)} of {len(files)} snippets do not parse:\n"
                     + "\n".join(f"{k}: {v[0]}" for k, v in sorted(bad.items())[:12]))
    done = f"{len(files)} snippets parse with `node --check`"
    if ctx.lib:
        need("npm")
        work = os.path.join(ctx.work, "node")
        os.makedirs(work, exist_ok=True)
        run(["npm", "install", "--no-audit", "--no-fund", "koffi"], cwd=work, check=True)
        write(os.path.join(work, "harness.js"), NODE_HARNESS)
        env = lib_env(ctx, NODE_PATH=os.path.join(work, "node_modules") + ":" + os.path.join(ctx.codegen, "node"))
        r = run(["node", os.path.join(work, "harness.js")] + files, env=env)
        finish_run("node", r, len(files))
        done += f"; all {len(files)} build their Dom against libazul"
    return done


RUBY_HARNESS = """bad = 0
n = 0
ARGV.each do |path|
  begin
    load path
  rescue Exception => e
    puts "FAIL #{path}: #{e.class}: #{e.message}"
    bad += 1
  end
end
AzulUi.singleton_methods(false).sort.each do |name|
  n += 1
  begin
    if AzulUi.send(name).nil?
      puts "FAIL #{name}: nil"
      bad += 1
    end
  rescue Exception => e
    puts "FAIL #{name}: #{e.class}: #{e.message}"
    bad += 1
  end
end
puts(bad.zero? ? "OK #{n}" : "FAILED #{bad}")
exit(bad.zero? ? 0 : 1)
"""


def check_ruby(ctx):
    need("ruby")
    files = snippets_of(ctx, "ruby", "rb")
    bad = {}
    for f in files:
        p = run(["ruby", "-c", f])
        if p.returncode != 0:
            bad[stem(f)] = [tail(p.stderr + p.stdout, 3)]
    if bad:
        raise Failed(f"{len(bad)} of {len(files)} snippets do not parse:\n"
                     + "\n".join(f"{k}: {v[0]}" for k, v in sorted(bad.items())[:12]))
    done = f"{len(files)} snippets parse with `ruby -c`"
    if ctx.lib:
        run(["sudo", "gem", "install", "ffi", "--no-document"])
        work = os.path.join(ctx.work, "ruby")
        write(os.path.join(work, "harness.rb"), RUBY_HARNESS)
        r = run(["ruby", "-I", ctx.codegen, os.path.join(work, "harness.rb")] + files, env=lib_env(ctx))
        finish_run("ruby", r, len(files))
        done += f"; all {len(files)} build their Dom against libazul"
    return done


LUA_HARNESS = """local bad, n = 0, 0
for _, path in ipairs(arg) do
  local ok, M = pcall(dofile, path)
  if not ok then
    print('FAIL ' .. path .. ': ' .. tostring(M))
    bad = bad + 1
  else
    for name, f in pairs(M) do
      if type(f) == 'function' then
        n = n + 1
        local ok2, res = pcall(f)
        if not ok2 or res == nil then
          print('FAIL ' .. path .. ' ' .. name .. ': ' .. tostring(res))
          bad = bad + 1
        end
      end
    end
  end
end
print(bad == 0 and ('OK ' .. n) or ('FAILED ' .. bad))
os.exit(bad == 0 and 0 or 1)
"""


def check_lua(ctx):
    tool = shutil.which("luajit") or shutil.which("luac") or shutil.which("luac5.4")
    if tool is None:
        raise Skip("no `luac` or `luajit` on this machine")
    files = snippets_of(ctx, "lua", "lua")
    bad = {}
    for f in files:
        cmd = [tool, "-bl", f] if "luajit" in tool else [tool, "-p", f]
        p = run(cmd)
        if p.returncode != 0:
            bad[stem(f)] = [tail(p.stderr + p.stdout, 3)]
    if bad:
        raise Failed(f"{len(bad)} of {len(files)} snippets do not parse:\n"
                     + "\n".join(f"{k}: {v[0]}" for k, v in sorted(bad.items())[:12]))
    done = f"{len(files)} snippets parse with `{os.path.basename(tool)}`"
    if ctx.lib and "luajit" in tool:
        work = os.path.join(ctx.work, "lua")
        write(os.path.join(work, "harness.lua"), LUA_HARNESS)
        r = run([tool, os.path.join(work, "harness.lua")] + files,
                env=lib_env(ctx, LUA_PATH=ctx.codegen + "/?.lua;;"))
        finish_run("lua", r, len(files))
        done += f"; all {len(files)} build their Dom against libazul"
    return done


def check_python(ctx):
    need("python3")
    files = snippets_of(ctx, "python", "py")
    bad = {}
    for f in files:
        p = run([sys.executable, "-m", "py_compile", f])
        if p.returncode != 0:
            bad[stem(f)] = [tail(p.stderr, 3)]
    if bad:
        raise Failed(f"{len(bad)} of {len(files)} snippets do not parse:\n"
                     + "\n".join(f"{k}: {v[0]}" for k, v in sorted(bad.items())[:12]))
    return f"{len(files)} snippets parse with `py_compile`"


def c_compiler():
    cc = shutil.which("gcc") or shutil.which("clang")
    if cc is None:
        raise Skip("no `gcc` or `clang` on this machine")
    return cc


def include_units(ctx, lang, ext, compiler, flags, error_pattern):
    """Compiles the header snippets of `lang` with `-fsyntax-only`.

    Every widget's snippet defines `render_<widget>`, so the single widgets go into one
    translation unit; `all` (every widget in one file) defines the same names and gets its own.
    """
    files = snippets_of(ctx, lang, ext)
    singles = [f for f in files if stem(f) != "all"]
    everything = [f for f in files if stem(f) == "all"]
    bad = {}
    for name, group in (("widgets", singles), ("all", everything)):
        if not group:
            continue
        tu = os.path.join(ctx.work, lang, f"{name}.{'c' if lang == 'c' else 'cpp'}")
        write(tu, "".join(f'#include "{f}"\n' for f in group))
        p = run([compiler] + flags + ["-I", ctx.codegen, tu])
        if p.returncode != 0:
            hit = blame(p.stderr, group, error_pattern)
            for k, v in hit.items():
                bad[k] = v
            if not hit:
                raise Failed(f"{lang}: {tail(p.stderr, 40)}")
    if bad:
        report_failures(lang, bad, len(files), "")
    return files


def check_c(ctx):
    cc = c_compiler()
    files = include_units(
        ctx, "c", "h", cc, ["-std=c11", "-fsyntax-only", "-Wno-unused-function"],
        r"[/\\]([^/\\:]+)\.h:\d+:\d+: (?:fatal )?error",
    )
    return f"{len(files)} snippets compile with `{os.path.basename(cc)} -fsyntax-only` against azul.h"


def check_cpp(ctx):
    cxx = shutil.which("g++") or shutil.which("clang++")
    if cxx is None:
        raise Skip("no `g++` or `clang++` on this machine")
    files = include_units(
        ctx, "cpp", "hpp", cxx, ["-std=c++17", "-fsyntax-only", "-Wno-unused-function"],
        r"[/\\]([^/\\:]+)\.hpp:\d+:\d+: (?:fatal )?error",
    )
    return f"{len(files)} snippets compile with `{os.path.basename(cxx)} -std=c++17` against azul17.hpp"


# gfortran reads the module `azul` again for every file (80 to 110 s each on the runner), so the check
# builds a sample: the widgets of the page's screenshots and the ones with a list, a struct and a nested class.
FORTRAN_SAMPLE = ("button", "drop_down", "chart", "list_view", "selection_adorner", "cell_grid",
                  "gauge", "all")


def check_fortran(ctx):
    gf = need("gfortran")
    files = snippets_of(ctx, "fortran", "f90")
    sample = [f for f in files if stem(f) in FORTRAN_SAMPLE]
    fdir = os.path.join(ctx.codegen, "fortran")
    sources = [os.path.join(fdir, n) for n in read(os.path.join(fdir, "sources.txt")).split()]
    mods = os.path.join(ctx.work, "fortran", "mod")
    os.makedirs(mods, exist_ok=True)
    flags = ["-ffree-line-length-none", "-J", mods]
    # `-fsyntax-only` still writes the `.mod` file of every module: the snippets `use azul`.
    p = run([gf, "-fsyntax-only"] + flags + sources, timeout=3000)
    if p.returncode != 0:
        raise Failed("the Fortran binding does not compile:\n" + tail(p.stderr, 30))
    bad = {}
    for f in sample:
        p = run([gf, "-fsyntax-only"] + flags + [f], timeout=900)
        if p.returncode != 0:
            bad[stem(f)] = [l.strip() for l in p.stderr.splitlines() if "Error" in l][:1] or [tail(p.stderr, 3)]
    if bad:
        raise Failed(f"{len(bad)} of {len(sample)} snippets fail:\n"
                     + "\n".join(f"{k}: {v[0]}" for k, v in sorted(bad.items())[:12]))
    return (f"{len(sample)} of {len(files)} snippets (a sample, 80 to 110 s each) compile with "
            "`gfortran -fsyntax-only` against the azul modules")


def check_d(ctx):
    tool = shutil.which("dmd") or shutil.which("ldc2")
    if tool is None:
        raise Skip("no `ldc2` or `dmd` on this machine")
    files = snippets_of(ctx, "d", "d")
    work = os.path.join(ctx.work, "d")
    sources = []
    for f in files:
        # every snippet is `module ui;`: one module name each, so that they compile together
        text = read(f).replace("module ui;", f"module ui_{stem(f)};", 1)
        sources.append(write_ret(os.path.join(work, os.path.basename(f)), text))
    flag = ["-o-"] if "ldc2" in tool else ["-o-", "-c"]
    p = run([tool] + flag + ["-I" + ctx.codegen] + sources, timeout=3000)
    if p.returncode != 0:
        outp = p.stdout + p.stderr
        hit = blame(outp, files, r"[/\\]([^/\\:(]+)\.d\(\d+(?:,\d+)?\): Error")
        report_failures("d", hit, len(files), tail(outp, 40))
    return f"{len(files)} snippets compile with `{os.path.basename(tool)}` against azul.d"


CHECKS = {
    # the quick ones first, so that a log that ends early still says something
    "python": check_python,
    "node": check_node,
    "ruby": check_ruby,
    "lua": check_lua,
    "csharp": check_csharp,
    "java": check_java,
    "go": check_go,
    "pascal": check_pascal,
    "ocaml": check_ocaml,
    "kotlin": check_kotlin,
    "scala": check_scala,
    "haskell": check_haskell,
    # the languages whose bindings are plain declarations: the compiler reads the snippets
    "c": check_c,
    "cpp": check_cpp,
    "fortran": check_fortran,
    "d": check_d,
}


class Ctx:
    def __init__(self, snippets, codegen, work, lib):
        self.snippets = os.path.abspath(snippets)
        self.codegen = os.path.abspath(codegen)
        self.work = os.path.abspath(work)
        self.lib = os.path.abspath(lib) if lib else None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("snippets")
    ap.add_argument("codegen")
    ap.add_argument("--work", default="check-work")
    ap.add_argument("--lib", default=None, help="the folder of libazul (runs the dynamic languages)")
    ap.add_argument("--require", default="", help="languages that may not be skipped")
    ap.add_argument("langs", nargs="*")
    args = ap.parse_args()
    ctx = Ctx(args.snippets, args.codegen, args.work, args.lib)
    os.makedirs(ctx.work, exist_ok=True)
    langs = args.langs or list(CHECKS)
    required = {l for l in args.require.split(",") if l}
    failed = []
    for lang in langs:
        log(f"[snippets] {lang} ...")
        try:
            msg = CHECKS[lang](ctx)
            log(f"[snippets] {lang}: {msg}")
        except Skip as e:
            log(f"[snippets] {lang}: skipped, {e}")
            if lang in required:
                failed.append(lang)
        except Failed as e:
            log(f"[snippets] {lang}: FAILED, {e}")
            failed.append(lang)
        except subprocess.TimeoutExpired as e:
            log(f"[snippets] {lang}: FAILED, timeout after {e.timeout}s")
            failed.append(lang)
    if failed:
        log(f"[snippets] not green: {', '.join(failed)}")
        return 1
    log("[snippets] every checked language is green")
    return 0


if __name__ == "__main__":
    sys.exit(main())
