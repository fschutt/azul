#!/usr/bin/env python3
"""Tests of snippet_toolchains.py, what the two checkers of generated snippets share. No compiler is needed: `run` is replaced by a
function that records the command.

    python3 doc/widget_snippets/test_snippet_toolchains.py
"""
import os
import subprocess
import sys
import tempfile
import types
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import snippet_toolchains as S  # noqa: E402


def finished(code=0, out="", err=""):
    return types.SimpleNamespace(returncode=code, stdout=out, stderr=err)


class Recorder:
    """Stands in for `run`: keeps the commands, answers with the next answer of its list, then with success."""

    def __init__(self, *answers):
        self.calls = []
        self.answers = list(answers)

    def __call__(self, cmd, cwd=None, env=None, timeout=3600, check=False):
        self.calls.append((cmd, cwd, timeout))
        return self.answers.pop(0) if self.answers else finished()


class Project(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.codegen = os.path.join(self.dir.name, "codegen")
        self.ctx = S.Ctx(self.dir.name, self.codegen, os.path.join(self.dir.name, "work"), None)

    def put(self, rel, text=""):
        S.write(os.path.join(self.codegen, rel), text)


class Context(unittest.TestCase):
    def test_the_folders_of_a_run_are_absolute_and_the_library_is_optional(self):
        ctx = S.Ctx("snippets", "codegen", "work", None)
        self.assertEqual(ctx.snippets, os.path.abspath("snippets"))
        self.assertEqual(ctx.codegen, os.path.abspath("codegen"))
        self.assertEqual(ctx.work, os.path.abspath("work"))
        self.assertIsNone(ctx.lib)
        self.assertEqual(S.Ctx("s", "c", "w", "lib").lib, os.path.abspath("lib"))

    def test_the_sdk_checker_adds_the_python_extension_to_the_same_context(self):
        sys.path.insert(0, os.path.join(HERE, "..", "sync_sdk"))
        import check_sdk_snippets as sdk
        ctx = sdk.Ctx("s", "c", "w", "lib", "ext")
        self.assertIsInstance(ctx, S.Ctx)
        self.assertEqual((ctx.snippets, ctx.lib, ctx.pyext), (os.path.abspath("s"), os.path.abspath("lib"), os.path.abspath("ext")))
        self.assertIsNone(sdk.Ctx("s", "c", "w", None, None).pyext)

    def test_write_ret_writes_and_gives_the_path_back(self):
        with tempfile.TemporaryDirectory() as d:
            path = os.path.join(d, "a", "b.txt")
            self.assertEqual(S.write_ret(path, "text"), path)
            self.assertEqual(S.read(path), "text")

    def test_the_lib_env_puts_the_library_first_on_the_loader_path(self):
        ctx = S.Ctx("s", "c", "w", "lib")
        with mock.patch.dict(os.environ, {"LD_LIBRARY_PATH": "/old"}):
            self.assertEqual(S.lib_env(ctx, X="1")["LD_LIBRARY_PATH"], os.path.abspath("lib") + ":/old")
            self.assertEqual(S.lib_env(ctx, X="1")["X"], "1")


class OCaml(Project):
    def test_the_library_is_linked_and_its_dune_file_is_made_for_dune_2(self):
        self.put("ocaml/dune", "(library (name azul) (libraries ctypes-foreign))\n(executable (name hello_world))\n")
        self.put("ocaml/azul.ml", "a")
        self.put("ocaml/bindings.ml", "b")
        self.put("ocaml/hello_world.ml", "h")
        self.put("ocaml/dune-project", "(lang dune 3.0)")
        self.put("ocaml/azul.opam", "o")
        proj = S.ocaml_project(self.ctx, "cases")
        self.assertEqual(proj, os.path.join(self.ctx.work, "ocaml"))
        self.assertEqual(sorted(os.listdir(os.path.join(proj, "azul"))), ["azul.ml", "bindings.ml", "dune"])
        self.assertTrue(os.path.islink(os.path.join(proj, "azul", "azul.ml")))
        self.assertEqual(S.read(os.path.join(proj, "azul", "dune")), "(library (name azul) (libraries ctypes.foreign))\n")
        self.assertEqual(S.read(os.path.join(proj, "dune-project")), "(lang dune 2.9)\n")

    def test_the_modules_line_of_the_executable_is_dropped(self):
        self.put("ocaml/dune", "(library (name azul)\n (modules (:standard \\ hello_world)))\n(executable (name x))\n")
        proj = S.ocaml_project(self.ctx, "snippets")
        self.assertNotIn("modules", S.read(os.path.join(proj, "azul", "dune")))

    def test_the_snippets_are_a_library_of_the_name_the_checker_asks_for(self):
        self.put("ocaml/dune", "(library (name azul))\n")
        for name in ("snippets", "cases"):
            proj = S.ocaml_project(self.ctx, name)
            self.assertEqual(S.read(os.path.join(proj, name, "dune")),
                             f"(library (name {name}) (libraries azul) (flags (:standard -w -a)))\n")

    def test_dune_builds_the_folder_of_the_snippets_in_the_project(self):
        rec = Recorder()
        with mock.patch.object(S, "run", rec):
            S.ocaml_build("/p", "cases")
        self.assertEqual(rec.calls, [(["dune", "build", "--root", ".", "./cases"], "/p", 2400)])


class Pascal(Project):
    def test_azul_pas_is_compiled_once_and_the_folders_come_back(self):
        self.put("azul.pas", "unit azul;")
        rec = Recorder()
        with mock.patch.object(S, "run", rec):
            proj, out = S.pascal_binding(self.ctx)
        self.assertEqual((proj, out), (os.path.join(self.ctx.work, "pascal"), os.path.join(self.ctx.work, "pascal", "out")))
        self.assertTrue(os.path.islink(os.path.join(proj, "azul.pas")))
        self.assertEqual(rec.calls, [(S.fpc_command(proj, out, os.path.join(proj, "azul.pas")), proj, 3000)])

    def test_the_command_of_fpc_ends_in_the_source(self):
        cmd = S.fpc_command("/p", "/p/out", "/p/a.pas")
        self.assertEqual(cmd, ["fpc", "-Mobjfpc", "-Sh", "-Aas", "-Fu/p", "-FU/p/out", "-vewn", "/p/a.pas"])

    def test_a_binding_that_does_not_compile_is_a_failure_with_the_end_of_the_output(self):
        self.put("azul.pas", "unit azul;")
        with mock.patch.object(S, "run", Recorder(finished(1, "Fatal: no unit\n", ""))):
            with self.assertRaises(S.Failed) as e:
                S.pascal_binding(self.ctx)
        self.assertIn("azul.pas does not compile", str(e.exception))
        self.assertIn("Fatal: no unit", str(e.exception))


class Fortran(Project):
    def test_the_modules_are_compiled_once_and_the_flags_find_them(self):
        self.put("fortran/sources.txt", "a.f90\nb.f90\n")
        rec = Recorder()
        with mock.patch.object(S, "run", rec):
            flags = S.fortran_binding(self.ctx, "gfortran")
        mods = os.path.join(self.ctx.work, "fortran", "mod")
        self.assertEqual(flags, ["-ffree-line-length-none", "-J", mods])
        fdir = os.path.join(self.codegen, "fortran")
        self.assertEqual(rec.calls, [(["gfortran", "-fsyntax-only"] + flags + [os.path.join(fdir, "a.f90"), os.path.join(fdir, "b.f90")], None, 3000)])
        self.assertTrue(os.path.isdir(mods))

    def test_a_binding_that_does_not_compile_is_a_failure(self):
        self.put("fortran/sources.txt", "a.f90\n")
        with mock.patch.object(S, "run", Recorder(finished(1, "", "Error: x\n"))):
            with self.assertRaises(S.Failed) as e:
                S.fortran_binding(self.ctx, "gfortran")
        self.assertIn("Fortran binding does not compile", str(e.exception))


class CSharp(Project):
    def project(self, **kw):
        self.put("Azul.cs", "class A {}")
        with mock.patch.object(S, "run", Recorder(finished(0, "8.0.404\n"))):
            proj, version = S.csharp_project(self.ctx, **kw)
        return proj, version, S.read(os.path.join(proj, "Check.csproj"))

    def test_the_project_names_the_framework_of_the_dotnet_that_is_installed(self):
        proj, version, text = self.project(snippets_dir="snippets")
        self.assertEqual(version, "8.0.404")
        self.assertIn("<TargetFramework>net8.0</TargetFramework>", text)
        self.assertTrue(os.path.islink(os.path.join(proj, "Azul.cs")))

    def test_the_files_of_the_snippets_are_those_of_the_folder_the_checker_names(self):
        self.assertIn('<Compile Include="snippets/*.cs" />', self.project(snippets_dir="snippets")[2])
        self.assertIn('<Compile Include="cases/*.cs" />', self.project(snippets_dir="cases")[2])

    def test_a_warning_may_be_added_to_the_list_that_is_switched_off(self):
        plain = self.project(snippets_dir="snippets")[2]
        more = self.project(snippets_dir="snippets", extra_nowarn=";CS8321")[2]
        self.assertIn(";CS8625</NoWarn>", plain)
        self.assertIn(";CS8625;CS8321</NoWarn>", more)
        self.assertEqual(plain.replace("CS8625</NoWarn>", "CS8625;CS8321</NoWarn>"), more)


class AsScripts(unittest.TestCase):
    def test_both_checkers_start_from_their_own_folder(self):
        for script in (os.path.join(HERE, "check_snippets.py"), os.path.join(HERE, "..", "sync_sdk", "check_sdk_snippets.py")):
            with self.subTest(script=os.path.basename(script)):
                p = subprocess.run([sys.executable, script, "--help"], cwd=tempfile.gettempdir(), capture_output=True, text=True)
                self.assertEqual(p.returncode, 0, p.stderr)
                self.assertIn("--require", p.stdout)


if __name__ == "__main__":
    unittest.main()
