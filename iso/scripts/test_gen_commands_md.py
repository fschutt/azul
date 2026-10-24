#!/usr/bin/env python3
"""Tests of gen_commands_md.py against a stand-in azctl, so they need no Rust build.

    python3 -m unittest scripts/test_gen_commands_md.py      (from iso/)
"""
import os
import stat
import subprocess
import sys
import tempfile
import textwrap
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "gen_commands_md.py")

# A stand-in for the CLI: `fake --help`, `fake node --help`, `fake node logs --help`. The `help`
# command in the list must be skipped, as clap lists it everywhere.
FAKE = textwrap.dedent('''\
    #!/usr/bin/env python3
    import sys
    path = [a for a in sys.argv[1:] if a != "--help"]
    HELP = {
        (): "Azlin Storage: the operator CLI\\n\\nUsage: azctl [OPTIONS] <COMMAND>\\n\\nCommands:\\n"
            "  node  Nodes\\n  help  Print this message\\n\\nOptions:\\n  --json  JSON output",
        ("node",): "Nodes\\n\\nUsage: azctl node <COMMAND>\\n\\nCommands:\\n  logs  A node's log\\n"
            "  help  Print this message",
        ("node", "logs"): "A node's log VERSION\\n\\nUsage: azctl node logs [OPTIONS] <NODE>",
    }
    if tuple(path) not in HELP:
        sys.exit(2)
    print(HELP[tuple(path)].replace("VERSION", open(__file__ + ".v").read().strip()))
    ''')

INTRO = "# azctl command reference\n\nGenerated from `azctl --help`.\n"


class GenCommandsMd(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.fake = os.path.join(self.dir.name, "azctl")
        with open(self.fake, "w") as f:
            f.write(FAKE)
        os.chmod(self.fake, os.stat(self.fake).st_mode | stat.S_IEXEC)
        self.version("v1")
        self.doc = os.path.join(self.dir.name, "COMMANDS.md")
        with open(self.doc, "w") as f:
            f.write(INTRO + "\n## `azctl`\n\nold\n```\nold\n```\n")

    def tearDown(self):
        self.dir.cleanup()

    def version(self, v):
        with open(self.fake + ".v", "w") as f:
            f.write(v)

    def run_script(self, *args):
        return subprocess.run([sys.executable, SCRIPT, *args, self.fake, self.doc],
                              capture_output=True, text=True)

    def read(self):
        with open(self.doc) as f:
            return f.read()

    def test_the_doc_gets_one_section_per_command_and_keeps_its_introduction(self):
        self.assertEqual(self.run_script().returncode, 0)
        doc = self.read()
        self.assertTrue(doc.startswith(INTRO))
        for head in ("## `azctl`", "### `azctl node`", "#### `azctl node logs`"):
            self.assertIn(head, doc)
        self.assertNotIn("`azctl help`", doc)

    def test_a_regenerated_doc_passes_the_check(self):
        self.run_script()
        out = self.run_script("--check")
        self.assertEqual(out.returncode, 0, out.stdout + out.stderr)

    def test_the_check_fails_and_names_the_command_when_its_help_changed(self):
        self.run_script()
        self.version("v2")
        out = self.run_script("--check")
        self.assertEqual(out.returncode, 1)
        self.assertIn("changed:  azctl node logs", out.stdout)

    def test_hand_written_notes_after_a_help_block_stay_with_their_command(self):
        self.run_script()
        doc = self.read().replace("<NODE>\n```\n", "<NODE>\n```\nA note written by hand.\n")
        with open(self.doc, "w") as f:
            f.write(doc)
        self.version("v2")
        self.run_script()
        logs = self.read().split("#### `azctl node logs`")[1]
        self.assertIn("v2", logs)
        self.assertIn("A note written by hand.", logs)

    def test_a_help_that_fails_stops_the_run_instead_of_writing_an_empty_section(self):
        os.remove(self.fake + ".v")
        out = self.run_script()
        self.assertNotEqual(out.returncode, 0)
        self.assertIn("old", self.read())


if __name__ == "__main__":
    unittest.main()
