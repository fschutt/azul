#!/usr/bin/env python3
"""python3 scripts/test_release_page.py"""
import pathlib, re, subprocess, sys, tempfile, unittest

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE / "ci" / "release_page.py"
WORKFLOW = HERE.parent / ".github" / "workflows" / "post-release.yml"


def run(*options):
    done = subprocess.run([sys.executable, str(SCRIPT), "--base", "https://azul.rs", *options], capture_output=True, text=True)
    return done.returncode, done.stdout.strip(), done.stderr


def forwards_to(address):
    with tempfile.TemporaryDirectory() as folder:
        page = pathlib.Path(folder, "releases.html")
        page.write_text(f'<!DOCTYPE html><html><head>\n<meta http-equiv="refresh" content="0; url={address}">\n</head></html>', encoding="utf-8")
        return run("--page", str(page))


class ReleasePage(unittest.TestCase):
    def test_the_page_forwards_to_a_page_of_the_site(self):
        self.assertEqual(forwards_to("/ui/releases")[:2], (0, "https://azul.rs/ui/releases"))
        self.assertEqual(forwards_to("https://azul.rs/ui/releases")[:2], (0, "https://azul.rs/ui/releases"))

    def test_a_page_that_forwards_nowhere_is_the_list_itself(self):
        with tempfile.TemporaryDirectory() as folder:
            page = pathlib.Path(folder, "releases.html")
            page.write_text("<html><body>release 0.2.0</body></html>", encoding="utf-8")
            self.assertEqual(run("--page", str(page))[:2], (0, "https://azul.rs/releases"))

    def test_a_page_cannot_name_a_command(self):
        """The address went into the text of a shell on the runner once: `RELEASES="${{ ... }}"`."""
        for hostile in ("/ui/releases$(echo${IFS}HOSTILE)", "/ui/`echo`", "/ui/a;echo", "/ui/a b", "/ui/a&quot;b", "/ui/a%24b", "/ui/a\nb"):
            code, address, said = forwards_to(hostile)
            self.assertEqual((code, address), (1, ""), hostile)
            self.assertEqual(said.count("::error::"), 1, said)

    def test_a_page_cannot_choose_another_site(self):
        for other in ("https://other.example/ui/releases", "//other.example/ui/releases", "http://azul.rs/ui/releases", "https://azul.rs.other.example/x",
                      "https://azul.rs@other.example/x", "file:///etc/hostname", "/ui/../../x", "ui/releases"):
            self.assertEqual(forwards_to(other)[:2], (1, ""), other)
            self.assertEqual(run("--link", other)[:2], (1, ""), other)

    def test_a_link_of_the_page(self):
        self.assertEqual(run("--link", "/ui/release/0.2.0/")[:2], (0, "https://azul.rs/ui/release/0.2.0/"))

    def test_the_workflow_pastes_nothing_into_its_commands(self):
        """GitHub fills `${{ ... }}` in before a shell reads the line, so a value goes into `env:`. The table `matrix` stands in the file itself."""
        run_depth = None
        for number, line in enumerate(WORKFLOW.read_text(encoding="utf-8").splitlines(), 1):
            depth = len(line) - len(line.lstrip())
            if run_depth is not None and line.strip() and depth <= run_depth:
                run_depth = None
            begins = re.match(r"\s*(- )?run:", line)
            if begins and run_depth is None:
                run_depth = depth + len(begins[1] or "")
            if run_depth is not None:
                for value in re.findall(r"\$\{\{\s*(.*?)\s*\}\}", line):
                    self.assertRegex(value, r"^(matrix|runner)\.\w+$", f"line {number}")


if __name__ == "__main__":
    unittest.main()
