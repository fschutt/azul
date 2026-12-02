#!/usr/bin/env python3
"""Tests of scripts/ci/sdk_install.sh: a package that did not arrive (the NDK download came back "Archive is not a ZIP archive" in run 46914040374) is seen at once and tried again,
and the function fails after the third try so that the job stops there and not twelve minutes later at a linker that does not exist."""
import os
import subprocess
import tempfile
import textwrap
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent

FAKE_SDKMANAGER = textwrap.dedent("""\
    #!/usr/bin/env bash
    # fails (with the damaged-download line) until the call number FAKE_OK_AT, then installs the NDK's clang
    n_file="$(dirname "$0")/calls"; n=$(cat "$n_file" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "$n_file"
    if [ "$n" -lt "${FAKE_OK_AT:-1}" ]; then
      echo "Warning: An error occurred while preparing SDK package NDK (Side by side) 27.0.12077973: Archive is not a ZIP archive."
      exit 0
    fi
    d="$ANDROID_HOME/ndk/27.0.12077973/toolchains/llvm/prebuilt/linux-x86_64/bin"
    mkdir -p "$d"; : > "$d/clang"
    echo "done"
    """)


def run_install(fake_ok_at):
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        (tmp / "sdk").mkdir()
        fake = tmp / "fake-sdkmanager"
        fake.write_text(FAKE_SDKMANAGER, encoding="utf-8")
        fake.chmod(0o755)
        env = dict(os.environ, ANDROID_HOME=str(tmp / "sdk"), AZ_SDK_RETRY_SLEEP="0", FAKE_OK_AT=str(fake_ok_at), RUNNER_TEMP=str(tmp))
        script = f'. "{HERE / "sdk_install.sh"}"; az_sdk_install "{fake}" "ndk;27.0.12077973" "build-tools;34.0.0"; echo "exit $?"'
        r = subprocess.run(["bash", "-c", script], env=env, capture_output=True, text=True)
        calls = int((tmp / "calls").read_text().strip()) if (tmp / "calls").exists() else 0
        return r.stdout + r.stderr, calls


class SdkInstallTest(unittest.TestCase):
    def test_a_package_that_arrives_at_once_is_installed_in_one_try(self):
        out, calls = run_install(1)
        self.assertIn("installed (try 1)", out)
        self.assertIn("exit 0", out)
        self.assertEqual(calls, 1)

    def test_a_damaged_download_is_tried_again(self):
        out, calls = run_install(2)
        self.assertIn("try 1 of 3 did not bring every package", out)
        self.assertIn("Archive is not a ZIP archive", out)
        self.assertIn("installed (try 2)", out)
        self.assertIn("exit 0", out)
        self.assertEqual(calls, 2)

    def test_three_failed_tries_fail_the_function(self):
        out, calls = run_install(99)
        self.assertIn("packages missing after 3 tries", out)
        self.assertIn("exit 1", out)
        self.assertEqual(calls, 3)

    def test_every_qa_job_script_uses_it_and_not_the_silent_line(self):
        silent = '"$SDKM" --install "ndk;27.0.12077973"'
        for name in ("text_size_job", "audit_job", "e2e_job", "android_tabs_job", "android_startup_job", "fontwait_build", "a11y_job", "android_build_smoke"):
            text = (HERE / f"{name}.sh").read_text(encoding="utf-8")
            self.assertIn("az_sdk_install", text, name)
            self.assertNotIn(silent, text.replace('az_sdk_install "$SDKM" "ndk;27.0.12077973"', ""), name)


if __name__ == "__main__":
    unittest.main()
