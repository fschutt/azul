"""snippet_toolchains.py: what the two checkers of generated snippets share.

  doc/widget_snippets/check_snippets.py   the widget snippets of every language
  doc/sync_sdk/check_sdk_snippets.py      the programs of the Sync SDK page

Both build the snippets against the bindings that `azul-doc codegen all` wrote, with the compiler or the parser of the language. So
they run the same tools the same way (`run`, `need`, `Skip`, `Failed`), and the project around a binding is set up once here: the dune
project of OCaml, the `azul.pas` unit of Pascal, the modules of Fortran and the project file of C#. What differs stays in the checker:
the files it writes into the project, and how it reports a failure."""
import os
import re
import shutil
import subprocess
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


def lib_env(ctx, **extra):
    """The environment of a run: libazul on the loader path."""
    env = dict(os.environ)
    old = env.get("LD_LIBRARY_PATH", "")
    env["LD_LIBRARY_PATH"] = ctx.lib + (":" + old if old else "")
    env.update(extra)
    return env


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


def c_compiler():
    cc = shutil.which("gcc") or shutil.which("clang")
    if cc is None:
        raise Skip("no `gcc` or `clang` on this machine")
    return cc


class Ctx:
    def __init__(self, snippets, codegen, work, lib):
        self.snippets = os.path.abspath(snippets)
        self.codegen = os.path.abspath(codegen)
        self.work = os.path.abspath(work)
        self.lib = os.path.abspath(lib) if lib else None


# ------------------------------------------------------------------ the projects around a binding


def ocaml_project(ctx, dirname):
    """The dune project of an OCaml run: the generated library as `azul`, and an empty library `dirname` for the snippets, which the
    caller fills. Returns the folder of the project. `ocaml_build` builds it."""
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
    write(os.path.join(proj, "dune-project"), "(lang dune 2.9)\n")
    write(os.path.join(proj, dirname, "dune"),
          f"(library (name {dirname}) (libraries azul) (flags (:standard -w -a)))\n")
    return proj


def ocaml_build(proj, dirname):
    return run(["dune", "build", "--root", ".", f"./{dirname}"], cwd=proj, timeout=2400)


def fpc_command(proj, out, source):
    """The compile of one Pascal source. -Aas: fpc 3.2 gives every routine of azul.pas a section of its own (about 112,000) and its own
    ELF writer cannot number more than 65,279 of them; GNU as writes the object file instead."""
    return ["fpc", "-Mobjfpc", "-Sh", "-Aas", "-Fu" + proj, "-FU" + out, "-vewn", source]


def pascal_binding(ctx):
    """Compiles azul.pas once. Returns the project folder and the folder of the units."""
    proj = os.path.join(ctx.work, "pascal")
    link(os.path.join(ctx.codegen, "azul.pas"), os.path.join(proj, "azul.pas"))
    out = os.path.join(proj, "out")
    os.makedirs(out, exist_ok=True)
    first = run(fpc_command(proj, out, os.path.join(proj, "azul.pas")), cwd=proj, timeout=3000)
    if first.returncode != 0:
        raise Failed("azul.pas does not compile:\n" + tail(first.stdout + first.stderr, 30))
    return proj, out


def fortran_binding(ctx, gfortran):
    """Compiles the modules of the Fortran binding once. Returns the flags that find them again."""
    fdir = os.path.join(ctx.codegen, "fortran")
    sources = [os.path.join(fdir, n) for n in read(os.path.join(fdir, "sources.txt")).split()]
    mods = os.path.join(ctx.work, "fortran", "mod")
    os.makedirs(mods, exist_ok=True)
    flags = ["-ffree-line-length-none", "-J", mods]
    # `-fsyntax-only` still writes the `.mod` file of every module: the snippets `use azul`.
    p = run([gfortran, "-fsyntax-only"] + flags + sources, timeout=3000)
    if p.returncode != 0:
        raise Failed("the Fortran binding does not compile:\n" + tail(p.stderr, 30))
    return flags


def csharp_project(ctx, snippets_dir, extra_nowarn=""):
    """The project of a C# run in `<work>/csharp`: Azul.cs, the files of `snippets_dir` and Check.cs in one assembly. The caller writes
    the files of the snippets and Check.cs. Returns the folder of the project and the version of dotnet."""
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
    <NoWarn>CS0108;CS0114;CS0169;CS0219;CS0649;CS8981;CS1591;CS0660;CS0661;CS8618;CS8600;CS8601;CS8602;CS8603;CS8604;CS8625{extra_nowarn}</NoWarn>
    <EnableDefaultCompileItems>false</EnableDefaultCompileItems>
  </PropertyGroup>
  <ItemGroup>
    <Compile Include="Azul.cs" />
    <Compile Include="{snippets_dir}/*.cs" />
    <Compile Include="Check.cs" />
  </ItemGroup>
</Project>
""",
    )
    return proj, version
