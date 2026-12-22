#!/usr/bin/env python3
"""The runner of the install lines: a route that renders passes, a wrong line fails, and the tools it starts stay quiet and inside the run.

    python3 scripts/test_run_install_steps.py
"""
import json, os, pathlib, subprocess, sys, tempfile, unittest

RUNNER = pathlib.Path(__file__).resolve().parent / "run_install_steps.py"
FRAME = "echo 'a frame rendered, exiting 0'"


class Lines(unittest.TestCase):
    def run_lines(self, *lines, options=(), env=None):
        with tempfile.TemporaryDirectory() as folder:
            api = {"installation": {"languages": {"x": {"displayName": "X", "install": [{
                "id": "one", "label": "One", "os": ["linux"], "steps": [{"type": "command", "content": line} for line in lines]}]}}}}
            path = os.path.join(folder, "api.json")
            with open(path, "w", encoding="utf-8") as f:
                json.dump(api, f)
            done = subprocess.run([sys.executable, str(RUNNER), "--api", path, "--lang", "x", "--platform", "linux", "--base", "http://127.0.0.1:1",
                                   "--version", "9.9.9", "--workdir", os.path.join(folder, "work"), *options],
                                  capture_output=True, text=True, env={**os.environ, **(env or {})})
            return done.returncode, done.stdout + done.stderr, folder

    def test_a_route_that_renders_a_frame_passes(self):
        code, text, _ = self.run_lines("cd . && X=1", FRAME)
        self.assertEqual(code, 0, text)

    def test_a_line_that_is_nonsense_fails_the_route(self):
        code, text, _ = self.run_lines("this-is-no-command --at-all", FRAME)
        self.assertNotEqual(code, 0, text)

    def test_a_program_that_renders_nothing_fails_the_route(self):
        code, text, _ = self.run_lines("echo hello")
        self.assertNotEqual(code, 0, text)

    def test_a_program_that_fails_after_its_frame_fails_the_route(self):
        code, text, _ = self.run_lines(FRAME, "exit 7")
        self.assertNotEqual(code, 0, text)

    def test_the_files_of_the_release_come_from_the_staging_server(self):
        line = "echo GOT https://github.com/fschutt/azul/releases/download/$VERSION/azul.d $HOSTNAME/ui"
        _, text, _ = self.run_lines(line, FRAME, options=("--release-base", "http://127.0.0.1:2/files/"))
        self.assertIn("\nGOT http://127.0.0.1:2/files/azul.d http://127.0.0.1:1/ui\n", text)

    def test_foreign_tools_report_nothing(self):
        names = ["V_C_ERROR_BUG_REPORT_DISABLED", "DOTNET_CLI_TELEMETRY_OPTOUT", "HOMEBREW_NO_ANALYTICS", "DO_NOT_TRACK", "npm_config_audit"]
        _, text, _ = self.run_lines("echo QUIET " + " ".join(f"${n}" for n in names), FRAME, env={"V_C_ERROR_BUG_REPORT_DISABLED": ""})
        self.assertIn("\nQUIET 1 1 1 1 false\n", text)

    def test_the_home_of_a_route_is_its_own(self):
        code, text, folder = self.run_lines('echo "AT $HOME $GRADLE_USER_HOME $JAVA_TOOL_OPTIONS"; touch "$HOME/left-behind"', FRAME, options=("--own-home",))
        self.assertEqual(code, 0, text)
        home = os.path.join(folder, "work", "one", ".home")
        self.assertIn(f"\nAT {home} {home}/.gradle -Duser.home={home} ", text)


if __name__ == "__main__":
    unittest.main()
