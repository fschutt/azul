#!/usr/bin/env python3
"""The Maven part of build_registry_mirrors.sh with small jars: good jars are published, a jar that is not what its name says is
refused. The jars hold as many names as the released ones (28000), because the first version of the checks was right only for
short lists: `unzip -l jar | grep -q libazul.so` under pipefail said "no match" for a long list with libazul.so at its top."""
import pathlib
import subprocess
import tempfile
import unittest
import zipfile

SCRIPT = pathlib.Path(__file__).resolve().parent / "build_registry_mirrors.sh"
NATIVES = ["linux-x86-64/libazul.so", "darwin-aarch64/libazul.dylib", "win32-x86-64/azul.dll"]
CLASSES = [f"com/azul/SomeClassWithALongName{n}.class" for n in range(28000)]


def jar(path, names):
    with zipfile.ZipFile(path, "w") as out:
        for name in names:
            out.writestr(name, b"")


class Maven(unittest.TestCase):
    def publish(self, **changed):
        """Runs the script for version 9.9.9 with three good jars, except for the ones in `changed`: a list of names or bytes."""
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        jars = pathlib.Path(folder.name, "in", "maven-jar")
        jars.mkdir(parents=True)
        site = pathlib.Path(folder.name, "site")
        site.mkdir()
        for name, inside in {"azul_natives": NATIVES, "azul": CLASSES, "azul_kotlin": CLASSES, **changed}.items():
            path = jars / f"{name.replace('_', '-')}-9.9.9.jar"
            path.write_bytes(inside) if isinstance(inside, bytes) else jar(path, inside)
        (jars / "azul-kotlin-9.9.9.pom").write_text("<artifactId>azul-natives</artifactId>\n")
        ran = subprocess.run(["bash", str(SCRIPT), str(site), "9.9.9", str(jars.parent)], capture_output=True, text=True,
                             errors="replace", stdin=subprocess.DEVNULL, timeout=300)
        live = {path.name for path in site.glob("ui/maven/rs/azul/*/9.9.9/*.jar")}
        return live, [line for line in (ran.stdout + ran.stderr).splitlines() if "[maven]" in line]

    def refused(self, sentence, jar_name, **changed):
        live, said = self.publish(**changed)
        self.assertNotIn(jar_name, live, said)
        self.assertTrue(any("::error::" in line and sentence in line for line in said), said)

    def test_good_jars_are_published(self):
        live, said = self.publish()
        self.assertEqual(live, {"azul-natives-9.9.9.jar", "azul-9.9.9.jar", "azul-kotlin-9.9.9.jar"}, said)
        self.assertTrue(any("azul-9.9.9.jar (28000 classes)" in line for line in said), said)

    def test_a_native_library_at_the_top_of_a_long_jar(self):
        self.refused("carries a native library", "azul-9.9.9.jar", azul=[NATIVES[0], *CLASSES])
        self.refused("carries a native library", "azul-kotlin-9.9.9.jar", azul_kotlin=[NATIVES[1], *CLASSES])

    def test_a_jar_without_classes(self):
        self.refused("contains no .class files", "azul-9.9.9.jar", azul=["index.html"])

    def test_natives_that_miss_a_platform(self):
        self.refused("carries no win32-x86-64/azul.dll", "azul-natives-9.9.9.jar", azul_natives=[*NATIVES[:2], "old/win32-x86-64/azul.dll"])

    def test_a_file_that_is_no_jar(self):
        self.refused("cannot be read as a jar", "azul-9.9.9.jar", azul=b"<html>not found</html>")


if __name__ == "__main__":
    unittest.main()
