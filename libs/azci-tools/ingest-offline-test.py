#!/usr/bin/env python3
"""ingest-offline-test.py: a step of ingest.sh that builds foreign code has no network, and a machine that cannot take it away stops the build.

The functions are read from ingest.sh and run here, so the test covers the text that ingest.sh runs. The stand-ins for unshare and sudo write down how
they were called. Where Linux allows it to this user, the last test asks the real unshare.
Run: python3 -I libs/azci-tools/ingest-offline-test.py"""
import contextlib, functools, os, pathlib, re, shutil, signal, socket, subprocess, sys, tempfile, threading, unittest, warnings

TEXT = (pathlib.Path(__file__).resolve().parent / "ingest.sh").read_text()
PLACES = ("class TookTooLong", "KEEP =", "def command(", "def without_network(", "def build_step(")


def functions(networks):
    """The functions of ingest.sh in a room of their own, for a machine that has these networks."""
    room = {m.__name__: m for m in (contextlib, functools, os, pathlib, re, shutil, signal, subprocess, sys, threading)}
    for place in PLACES:
        found = re.search(rf"^(?:@functools\S*\n)?{re.escape(place)}.*?(?=\n\n\n|\Z)", TEXT, re.S | re.M)
        assert found, f"ingest.sh has no {place}"
        exec(found[0], room)
    room["NETWORKS"] = networks
    return room


class Offline(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = pathlib.Path(folder.name)
        self.bin, self.calls = self.root / "bin", self.root / "calls"
        self.bin.mkdir()
        for name in ("lo", "eth0"):
            (self.root / "net" / name).mkdir(parents=True)
        for name in ("bash", "env", "true"):
            (self.bin / name).symlink_to(shutil.which(name))
        before = os.environ["PATH"]
        self.addCleanup(os.environ.__setitem__, "PATH", before)
        warnings.simplefilter("ignore", ResourceWarning)  # command() leaves its two pipes to the end of the process
        os.environ["PATH"] = str(self.bin)
        self.env = {"PATH": str(self.bin), "GIVEN": "yes"}

    def program(self, name, allowed):
        """A stand-in that writes its arguments down and starts what comes after the last `--`, or refuses."""
        (self.bin / name).write_text(f"""#!{shutil.which("bash")}
echo "{name} $*" >> {self.calls}
{"" if allowed else "exit 1"}
while [ $# -gt 0 ]; do a=$1; shift; [ "$a" != -- ] || last=("$@"); done
"${{last[@]}}"
""")
        (self.bin / name).chmod(0o755)

    def said(self):
        return self.calls.read_text().splitlines() if self.calls.exists() else []

    def test_a_build_step_starts_in_a_network_of_its_own(self):
        self.program("unshare", True)
        p = functions(self.root / "net")["build_step"](["bash", "-c", "echo $GIVEN"], self.env)
        self.assertEqual((p.returncode, p.stdout), (0, b"yes\n"))
        self.assertEqual(self.said()[-1], "unshare --map-current-user --net -- bash -c echo $GIVEN")

    def test_sudo_takes_the_network_where_a_user_may_not(self):
        self.program("unshare", False)
        self.program("sudo", True)
        p = functions(self.root / "net")["build_step"](["bash", "-c", "echo $GIVEN"], self.env)
        self.assertEqual((p.returncode, p.stdout), (0, b"yes\n"))
        self.assertEqual(self.said()[-1], f"sudo -n -E unshare --net -- setpriv --reuid {os.getuid()} --regid {os.getgid()} --init-groups -- env PATH={self.bin} bash -c echo $GIVEN")

    def test_a_mac_builds_in_a_sandbox_without_a_network(self):
        (self.bin / "sandbox-exec").write_text(f"""#!{shutil.which("bash")}
echo "$1 $2" >> {self.calls}
"${{@:3}}"
""")
        (self.bin / "sandbox-exec").chmod(0o755)
        p = functions(self.root / "none")["build_step"](["bash", "-c", "echo $GIVEN"], self.env)
        self.assertEqual((p.returncode, p.stdout), (0, b"yes\n"))
        self.assertEqual(self.said()[-1], "-p (version 1)(allow default)(deny network*)")

    def test_a_machine_that_cannot_do_it_builds_nothing(self):
        self.program("unshare", False)
        self.program("sudo", False)
        with self.assertRaisesRegex(RuntimeError, "cannot take the network"):
            functions(self.root / "net")["build_step"](["bash", "-c", f"echo built > {self.root / 'built'}"], self.env)
        self.assertFalse((self.root / "built").exists())

    def test_a_machine_without_a_network_needs_no_prefix(self):
        (self.root / "net" / "eth0").rmdir()
        self.assertEqual(functions(self.root / "net")["without_network"](), [])

    def test_every_step_that_runs_foreign_build_code_goes_through_build_step(self):
        for step in ('["bash", "-ec", line], cwd=folder', '["bash", "-ec", line], cwd=src', '["cargo", "build"', '["cargo", "build", "--release", "--target", "wasm32-wasmer-wasi", *patched', '"wasix-libc"', '["bash", str(HERE / s["build"])]',
                     '["bash", str(HERE / "perl-wasix" / "build.sh")]', '[str(root / "bin" / "go"), "build"'):
            self.assertNotIn(f"command({step}", TEXT, step)

    def test_the_system_really_takes_the_network(self):
        real = functions(pathlib.Path("/sys/class/net"))
        os.environ["PATH"] = self.env["PATH"] = os.defpath + ":/usr/bin:/bin"
        works = "command -v sandbox-exec || { command -v unshare && unshare --map-current-user --net true; }"
        if real["command"](["bash", "-c", works]).returncode:
            return  # the tests above say what happens there
        with socket.create_server(("127.0.0.1", 0)) as server:
            reach = ["bash", "-c", f"exec 3<>/dev/tcp/127.0.0.1/{server.getsockname()[1]}"]
            self.assertEqual(real["command"](reach, env=self.env).returncode, 0)
            self.assertNotEqual(real["build_step"](reach, self.env).returncode, 0)
        self.assertEqual(real["build_step"](["id", "-u"], self.env).stdout, b"%d\n" % os.getuid())


if __name__ == "__main__":
    unittest.main()
