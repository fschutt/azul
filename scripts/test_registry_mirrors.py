#!/usr/bin/env python3
"""build_registry_mirrors.sh. The Maven part with small jars: good jars are published, a jar that is not what its name says is
refused. The jars hold as many names as the released ones (28000), because the first version of the checks was right only for
short lists: `unzip -l jar | grep -q libazul.so` under pipefail said "no match" for a long list with libazul.so at its top. And the signatures of the package lists: see Signing."""
import base64
import io
import os
import pathlib
import subprocess
import tarfile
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


# Small programs in place of gpg, rpmsign, createrepo_c, openssl and docker: this test is about what the script does with their
# answers. `CANNOT` names the one that fails. The one for docker writes down what lies in the published folder at that moment.
GPG = """#!/bin/bash
case " $* " in
  *" --import "*) grep -q PRIVATE ;;
  *" --list-secret-keys "*) echo "fpr:::::::::0123456789ABCDEF:" ;;
  *" --verify "*) ;;
  *" --export "*) echo "the public key" ;;
  *" --detach-sign "*)
    [ "$CANNOT" = gpg ] && exit 2
    while [ "$1" != -o ]; do shift; done
    echo signed > "$2" ;;
  *) exit 9 ;;
esac
"""
DOCKER = """#!/bin/bash
[ "$1" = info ] && exit 0
find "$SITE" -type f >> "$SEEN"
for word in "$@"; do case "$word" in *:/repo) repo="${word%:/repo}" ;; esac; done
cd "$repo" || exit 9
case "$*" in
  *repo-add*) echo list > azul.db.tar.gz; echo files > azul.files.tar.gz ;;
  *"abuild-sign -k /keys/azul.rsa"*) if [ "$CANNOT" = abuild-sign ]; then cp "$UNSIGNED" APKINDEX.tar.gz; else cp "$SIGNED" APKINDEX.tar.gz; fi ;;
  *) cp "$UNSIGNED" APKINDEX.tar.gz ;;
esac
"""
TOOLS = {
    "gpg": GPG,
    "docker": DOCKER,
    "rpmsign": '#!/bin/bash\n[ "$CANNOT" != rpmsign ]\n',
    "createrepo_c": '#!/bin/bash\nmkdir -p "$1/repodata" && echo list > "$1/repodata/repomd.xml"\n',
    "openssl": '#!/bin/bash\nwhile [ "$1" != -out ]; do shift; done\necho "the public key" > "$2"\n',
}
KEY = base64.b64encode(b"PRIVATE").decode()


def index(*names):
    """An APKINDEX.tar.gz with these files."""
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w:gz") as tar:
        for name in names:
            tar.addfile(tarfile.TarInfo(name))
    return out.getvalue()


class Signing(unittest.TestCase):
    """A key that is there signs its list, or the channel fails."""

    def publish(self, cannot="", **keys):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        root = pathlib.Path(folder.name)
        for name in ("artifacts-rpm/azul.rpm", "artifacts-arch/azul.pkg.tar.zst", "artifacts-apk/x86_64/azul.apk"):
            path = root / "in" / name
            path.parent.mkdir(parents=True)
            path.write_text("a package")
        (root / "bin").mkdir()
        for name, text in TOOLS.items():
            (root / "bin" / name).write_text(text)
            (root / "bin" / name).chmod(0o755)
        (root / "signed").write_bytes(index(".SIGN.RSA.azul.rsa.pub", "APKINDEX"))
        (root / "unsigned").write_bytes(index("APKINDEX"))
        (root / "seen").write_text("")
        self.site = root / "site"
        self.site.mkdir()
        env = {name: value for name, value in os.environ.items() if not name.startswith("AZUL_")}
        env.update(PATH=f"{root / 'bin'}:{env['PATH']}", CANNOT=cannot, SITE=str(self.site), SEEN=str(root / "seen"),
                   SIGNED=str(root / "signed"), UNSIGNED=str(root / "unsigned"), **keys)
        ran = subprocess.run(["bash", str(SCRIPT), str(self.site), "9.9.9", str(root / "in")], capture_output=True, text=True,
                             errors="replace", stdin=subprocess.DEVNULL, timeout=300, env=env)
        self.assertNotEqual(ran.returncode, 0, "the cargo channel has no crate here, so the script ends with an error in any case")
        self.seen = (root / "seen").read_text()
        self.said = ran.stdout + ran.stderr
        failed = next(line for line in self.said.splitlines() if "FAILED to build" in line)
        return set(failed.rsplit(":", 1)[1].split()) & {"rpm", "pacman", "apk"}

    def test_every_key_signs(self):
        failed = self.publish(AZUL_RPM_GPG_KEY=KEY, AZUL_PACMAN_GPG_KEY=KEY, AZUL_APK_SIGN_KEY=KEY)
        self.assertEqual(failed, set(), self.said)
        self.assertIn("gpgcheck=1\nrepo_gpgcheck=1\n", (self.site / "ui/rpm/azul.repo").read_text())
        for name in ("rpm/repodata/repomd.xml.asc", "rpm/azul.gpg.key", "arch/azul.gpg.key", "arch/x86_64/azul.pkg.tar.zst.sig",
                     "arch/x86_64/azul.db.sig", "arch/x86_64/azul.files.sig", "alpine/azul.rsa.pub"):
            self.assertTrue((self.site / "ui" / name).is_file(), name)

    def test_a_key_that_cannot_sign_fails_its_channel(self):
        """It said "publishing unsigned" for rpm and went on."""
        for key, cannot, channel in [("AZUL_RPM_GPG_KEY", "gpg", "rpm"), ("AZUL_RPM_GPG_KEY", "rpmsign", "rpm"),
                                     ("AZUL_PACMAN_GPG_KEY", "gpg", "pacman"), ("AZUL_APK_SIGN_KEY", "abuild-sign", "apk")]:
            with self.subTest(key=key, cannot=cannot):
                self.assertEqual(self.publish(cannot, **{key: KEY}), {channel}, self.said)

    def test_a_key_that_is_no_key_fails_its_channel(self):
        nonsense = base64.b64encode(b"something else").decode()
        self.assertEqual(self.publish(AZUL_RPM_GPG_KEY=nonsense), {"rpm"}, self.said)
        self.assertEqual(self.publish(AZUL_PACMAN_GPG_KEY=nonsense), {"pacman"}, self.said)

    def test_no_private_key_lies_in_the_published_folder(self):
        """Not even while the list is built: the folder is published as it is, also when the script was ended in between."""
        self.publish(AZUL_RPM_GPG_KEY=KEY, AZUL_PACMAN_GPG_KEY=KEY, AZUL_APK_SIGN_KEY=KEY)
        self.assertIn("azul.pkg.tar.zst", self.seen)
        for name in ("azul.rsa\n", "signing-key"):
            self.assertNotIn(name, self.seen)


if __name__ == "__main__":
    unittest.main()
