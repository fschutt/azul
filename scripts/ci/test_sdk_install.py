#!/usr/bin/env python3
"""Tests of scripts/ci/sdk_install.sh: the CI's downloads that must not fail quietly.

2 Dec 2026, run 46914040374: sdkmanager printed "Warning: An error occurred while preparing SDK package NDK (Side by side) 27.0.12077973: Archive is not a ZIP archive." (a damaged
download), the line `sdkmanager --install ... >/dev/null` went on, and the job ran twelve minutes to a linker that was not there. The helper sees a package that did not arrive at once and
tries again; after the third try it fails and the caller stops. The last test is a GUARD over the repository: no script or workflow step installs an SDK package, or adds a rustup target,
in a way that hides a failure.
"""
import os
import re
import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent

# a fake sdkmanager: fails (with the damaged-download line) until the call number FAKE_OK_AT, then makes the folder of every package it was asked for (and the NDK's clang)
FAKE_SDKMANAGER = textwrap.dedent("""\
    #!/usr/bin/env bash
    n_file="$(dirname "$0")/calls"; n=$(cat "$n_file" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "$n_file"
    [ "$1" = "--licenses" ] && exit 0
    if [ "$n" -lt "${FAKE_OK_AT:-1}" ]; then
      echo "Warning: An error occurred while preparing SDK package NDK (Side by side) 27.0.12077973: Archive is not a ZIP archive."
      exit "${FAKE_RC:-0}"
    fi
    shift
    for p in "$@"; do
      d="$ANDROID_HOME/$(printf '%s' "$p" | tr ';' '/')"
      mkdir -p "$d"
      case "$p" in ndk\\;*) mkdir -p "$d/toolchains/llvm/prebuilt/linux-x86_64/bin"; : > "$d/toolchains/llvm/prebuilt/linux-x86_64/bin/clang" ;; esac
    done
    echo "done"
    """)

# a fake rustup: `target add` fails until the call number FAKE_OK_AT; `target list --installed` says what was added (nothing when FAKE_LIE: ok but not installed)
FAKE_RUSTUP = textwrap.dedent("""\
    #!/usr/bin/env bash
    here="$(dirname "$0")"
    if [ "$1 $2" = "target add" ]; then
      n=$(cat "$here/rcalls" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "$here/rcalls"
      if [ "$n" -lt "${FAKE_OK_AT:-1}" ]; then echo "error: component download failed for rust-std-$3"; exit 1; fi
      shift 2
      [ -n "${FAKE_LIE:-}" ] || printf '%s\\n' "$@" >> "$here/installed"
      exit 0
    fi
    if [ "$1 $2 $3" = "target list --installed" ]; then cat "$here/installed" 2>/dev/null; exit 0; fi
    exit 0
    """)


def bash(script, env_extra, tmp):
    env = dict(os.environ, ANDROID_HOME=str(tmp / "sdk"), AZ_RETRY_SLEEP="0", RUNNER_TEMP=str(tmp), PATH=f"{tmp / 'bin'}:{os.environ['PATH']}")
    env.update(env_extra)
    return subprocess.run(["bash", "-c", script], env=env, capture_output=True, text=True, cwd=str(tmp))


def setup(tmp):
    (tmp / "sdk").mkdir()
    (tmp / "bin").mkdir()
    for name, text in (("sdkmanager", FAKE_SDKMANAGER), ("rustup", FAKE_RUSTUP)):
        f = tmp / "bin" / name
        f.write_text(text, encoding="utf-8")
        f.chmod(0o755)


def calls(tmp, name="calls"):
    f = tmp / "bin" / name
    return int(f.read_text().strip()) if f.exists() else 0


class SdkInstallTest(unittest.TestCase):
    def run_install(self, fake_ok_at, packages=("ndk;27.0.12077973", "build-tools;34.0.0"), extra=None):
        with tempfile.TemporaryDirectory() as t:
            tmp = Path(t)
            setup(tmp)
            pk = " ".join(f'"{p}"' for p in packages)
            r = bash(f'. "{HERE / "sdk_install.sh"}"; az_sdk_install sdkmanager {pk}; echo "exit $?"', dict(FAKE_OK_AT=str(fake_ok_at), **(extra or {})), tmp)
            log = (tmp / "az-sdk-install.log").read_text() if (tmp / "az-sdk-install.log").exists() else ""
            return r.stdout + r.stderr, calls(tmp), log

    def test_a_package_that_arrives_at_once_is_installed_in_one_try(self):
        out, n, _ = self.run_install(1)
        self.assertIn("installed (try 1)", out)
        self.assertIn("exit 0", out)
        self.assertEqual(n, 1)

    def test_a_damaged_download_is_tried_again_and_every_try_is_in_the_log(self):
        out, n, log = self.run_install(2)
        self.assertIn("try 1 of 3 did not bring every package", out)
        self.assertIn("Archive is not a ZIP archive", out)
        self.assertIn("installed (try 2)", out)
        self.assertIn("exit 0", out)
        self.assertEqual(n, 2)
        self.assertIn("== az_sdk_install try 1", log)
        self.assertIn("== az_sdk_install try 2", log)

    def test_three_failed_tries_fail_the_function(self):
        out, n, _ = self.run_install(99)
        self.assertIn("packages missing after 3 tries", out)
        self.assertIn("exit 1", out)
        self.assertEqual(n, 3)

    def test_a_non_zero_exit_of_sdkmanager_is_a_failed_try_even_without_an_error_line(self):
        out, n, _ = self.run_install(99, extra={"FAKE_RC": "1"})
        self.assertIn("(sdkmanager exit 1)", out)
        self.assertIn("exit 1", out)
        self.assertEqual(n, 3)

    def test_a_package_whose_folder_is_missing_is_a_failed_try(self):
        with tempfile.TemporaryDirectory() as t:
            tmp = Path(t)
            setup(tmp)
            (tmp / "bin" / "sdkmanager").write_text("#!/usr/bin/env bash\necho fine\nexit 0\n", encoding="utf-8")   # says nothing and installs nothing
            r = bash(f'. "{HERE / "sdk_install.sh"}"; az_sdk_install sdkmanager "platforms;android-34"; echo "exit $?"', {}, tmp)
            self.assertIn("packages missing after 3 tries", r.stdout)
            self.assertIn("exit 1", r.stdout)

    def test_the_emulator_image_and_the_other_packages_are_checked_by_their_folder(self):
        out, n, _ = self.run_install(1, packages=("emulator", "platform-tools", "build-tools;34.0.0", "platforms;android-34", "system-images;android-34;default;x86_64"))
        self.assertIn("exit 0", out)
        self.assertEqual(n, 1)

    def test_az_retry_tries_again_and_returns_the_last_status(self):
        with tempfile.TemporaryDirectory() as t:
            tmp = Path(t)
            setup(tmp)
            script = f'. "{HERE / "sdk_install.sh"}"; n=0; flaky() {{ n=$((n+1)); [ $n -ge 2 ]; }}; az_retry 3 0 flaky; echo "exit $? after $n"; az_retry 2 0 bash -c "exit 7"; echo "exit $?"'
            r = bash(script, {}, tmp)
            self.assertIn("exit 0 after 2", r.stdout)
            self.assertIn("az_retry: try 1 of 3 failed", r.stdout)
            self.assertIn("exit 7", r.stdout)
            self.assertIn("az_retry: failed 2 times", r.stdout)

    def test_rustup_target_add_is_tried_again_and_the_target_must_be_installed_afterwards(self):
        with tempfile.TemporaryDirectory() as t:
            tmp = Path(t)
            setup(tmp)
            r = bash(f'. "{HERE / "sdk_install.sh"}"; az_rustup_target_add aarch64-apple-ios-sim; echo "exit $?"', {"FAKE_OK_AT": "2"}, tmp)
            self.assertIn("component download failed", r.stdout)
            self.assertIn("exit 0", r.stdout)
            self.assertEqual(calls(tmp, "rcalls"), 2)
        with tempfile.TemporaryDirectory() as t:
            tmp = Path(t)
            setup(tmp)
            r = bash(f'. "{HERE / "sdk_install.sh"}"; az_rustup_target_add aarch64-apple-ios-sim; echo "exit $?"', {"FAKE_LIE": "1"}, tmp)
            self.assertIn("is not among the installed targets", r.stdout)
            self.assertIn("exit 1", r.stdout)

    def run_step(self, fake_ok_at, args, with_sdkmanager=True):
        """the helper as a workflow step: bash scripts/ci/sdk_install.sh <packages>"""
        with tempfile.TemporaryDirectory() as t:
            tmp = Path(t)
            setup(tmp)
            if not with_sdkmanager:
                (tmp / "bin" / "sdkmanager").unlink()
            pk = " ".join(f'"{a}"' for a in args)
            r = bash(f'bash "{HERE / "sdk_install.sh"}" {pk}; echo "exit $?"', {"FAKE_OK_AT": str(fake_ok_at), "PATH": f"{tmp / 'bin'}:/usr/bin:/bin"}, tmp)
            return r.stdout + r.stderr

    def test_as_a_workflow_step_it_installs_and_exits_0(self):
        out = self.run_step(3, ["build-tools;34.0.0", "platforms;android-34"])      # call 1 is `--licenses`, call 2 the first try (fails), call 3 the second try
        self.assertIn("installed (try 2)", out)
        self.assertIn("exit 0", out)

    def test_as_a_workflow_step_a_missing_package_is_exit_3(self):
        out = self.run_step(99, ["build-tools;34.0.0"])
        self.assertIn("packages missing after 3 tries", out)
        self.assertIn("exit 3", out)

    def test_as_a_workflow_step_no_sdkmanager_is_exit_2(self):
        out = self.run_step(1, ["build-tools;34.0.0"], with_sdkmanager=False)
        self.assertIn("no sdkmanager", out)
        self.assertIn("exit 2", out)


class GuardTest(unittest.TestCase):
    """Nothing in the repository installs an SDK package or adds a rustup target in a way that hides a failure."""

    @staticmethod
    def files():
        out = []
        for pattern in ("scripts/ci/*.sh", "scripts/*.sh", ".github/workflows/*.yml", ".github/actions/*/action.yml"):
            out.extend(sorted(REPO.glob(pattern)))
        return out

    def test_every_sdkmanager_install_goes_through_the_helper(self):
        offenders = []
        for f in self.files():
            if f.name in ("sdk_install.sh",):
                continue
            for i, line in enumerate(f.read_text(encoding="utf-8", errors="replace").split("\n"), 1):
                s = line.strip()
                if not s or s.startswith("#"):
                    continue
                if re.search(r"\becho\b|\byellow\b|\bred\b|\bgreen\b|\bmissing\b", s):       # a message that names the command
                    continue
                uses_sdkmanager = re.search(r"\bsdkmanager\b|\$\{?SDKM\}?|\$\{?sdkm\}?", s)
                if not uses_sdkmanager:
                    continue
                installs = "--install" in s or re.search(r"sdkmanager\s+[\"'][a-z]", s)
                if installs and "az_sdk_install" not in s and "sdk_install.sh" not in s:
                    offenders.append(f"{f.relative_to(REPO)}:{i}: {s[:140]}")
        self.assertEqual(offenders, [], "an sdkmanager install that hides a failure (use az_sdk_install / bash scripts/ci/sdk_install.sh):\n" + "\n".join(offenders))

    def test_no_ci_script_hides_a_failed_rustup_target_add(self):
        offenders = []
        for f in sorted((REPO / "scripts" / "ci").glob("*.sh")):
            for i, line in enumerate(f.read_text(encoding="utf-8", errors="replace").split("\n"), 1):
                s = line.strip()
                if s.startswith("#") or "rustup target add" not in s or "az_rustup_target_add" in s:
                    continue
                if "/dev/null" in s or re.search(r"\|\|\s*true\b", s):
                    offenders.append(f"{f.relative_to(REPO)}:{i}: {s[:140]}")
        self.assertEqual(offenders, [], "a `rustup target add` whose failure is hidden (use az_rustup_target_add):\n" + "\n".join(offenders))

    def test_the_apps_android_step_of_demos_yml_uses_the_helper(self):
        text = (REPO / ".github" / "workflows" / "demos.yml").read_text(encoding="utf-8")
        self.assertIn('bash scripts/ci/sdk_install.sh "platform-tools" "build-tools;34.0.0" "platforms;android-34"', text)


if __name__ == "__main__":
    unittest.main()
