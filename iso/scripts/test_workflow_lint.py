#!/usr/bin/env python3
"""Tests of workflow_lint.py: every rule has a planted case it must find and a clean case it must not
(a lint that nothing tests is a lint that may find nothing, ARCH28 rule 22).

    python3 -m unittest scripts/test_workflow_lint.py        (from iso/; needs PyYAML, AZ_REQUIRE=1 makes
                                                              a missing one a failure instead of a skip)
"""
import os
import sys
import textwrap
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import workflow_lint as wl  # noqa: E402

HAVE_YAML = wl._yaml() is not None
SHA = "0123456789abcdef0123456789abcdef01234567"
H64 = "ab" * 32

PINS = {
    "rust": {"toolchain": "1.99.1", "nightly": "nightly-2026-10-28"},
    "cargo": {"cargo-deny": "0.19.7", "worker-build": "0.8.7"},
    "npm": {"wrangler": "4.148.0"},
    "pip": {"requirements": ["iso/scripts/ci-requirements.txt"], "awscli": "1.46.2", "PyYAML": "6.0.2"},
    "download": {"tool": {"version": "v1.2.3", "sha256": H64}},
    "apt": {"ok": ["build-essential", "xz-utils"]},
}
LOCK = textwrap.dedent(f"""\
    awscli==1.46.2 \\
        --hash=sha256:{H64}
    pyyaml==6.0.2 \\
        --hash=sha256:{H64}
    """)
RELEASE_TAG = "=~ cat-file -t merge-base --is-ancestor default_branch"


def ctx(**kw):
    c = wl.Context(PINS, "1.99.1", {"iso/scripts/ci-requirements.txt": LOCK}, RELEASE_TAG)
    for k, v in kw.items():
        setattr(c, k, v)
    return c


HEAD = f"""\
name: t
on:
  workflow_dispatch:
    inputs:
      jobs: {{description: x, default: ""}}
permissions:
  contents: read
"""

CHECKOUT = f"""\
      - uses: actions/checkout@{SHA} # v4.2.2
        with:
          persist-credentials: false
"""


def wf(steps: str, head: str = HEAD, job_extra: str = "") -> str:
    """A workflow with one job whose steps are `steps` (indented 6)."""
    return head + f"jobs:\n  j:\n    runs-on: ubuntu-24.04\n{job_extra}    steps:\n" + CHECKOUT + textwrap.indent(textwrap.dedent(steps), "      ")


def lint(text, path=".github/workflows/t.yml", c=None):
    return wl.lint_text(path, text, c or ctx())


def rules(found):
    return sorted({f.rule for f in found})


@unittest.skipUnless(HAVE_YAML or os.environ.get("AZ_REQUIRE") == "1", "PyYAML is not installed (AZ_REQUIRE=1 makes this a failure)")
class Lint(unittest.TestCase):
    def test_pyyaml_is_there_when_required(self):
        self.assertTrue(HAVE_YAML, "AZ_REQUIRE=1 and PyYAML is missing")

    def test_a_clean_workflow_has_no_finding(self):
        self.assertEqual([str(f) for f in lint(wf("- run: echo hi\n"))], [])

    # WL1
    def test_wl1_a_tag_is_not_a_pin(self):
        t = wf("- uses: actions/cache@v4\n")
        self.assertEqual(rules(lint(t)), ["WL1"])

    def test_wl1_a_commit_without_its_version_comment(self):
        t = wf(f"- uses: actions/cache@{SHA}\n")
        found = lint(t)
        self.assertEqual(rules(found), ["WL1"])
        self.assertIn("version comment", found[0].msg)

    def test_wl1_a_pinned_action_a_local_one_and_a_digest_image_are_fine(self):
        t = wf(f"- uses: actions/cache@{SHA} # v4.2.0\n- uses: ./.github/actions/x\n")
        self.assertEqual(lint(t), [])
        img = wf("- run: echo\n", job_extra=f"    container:\n      image: debian:trixie@sha256:{H64}\n")
        self.assertEqual(lint(img), [])

    def test_wl1_an_image_without_a_digest(self):
        t = wf("- run: echo\n", job_extra="    container:\n      image: debian:trixie\n")
        self.assertEqual(rules(lint(t)), ["WL1"])

    # WL2
    def test_wl2_no_permissions_and_a_write_that_is_not_listed(self):
        self.assertEqual(rules(lint(wf("- run: echo\n", head=HEAD.replace("permissions:\n  contents: read\n", "")))), ["WL2"])
        w = HEAD.replace("contents: read", "contents: write")
        self.assertEqual(rules(lint(wf("- run: echo\n", head=w))), ["WL2"])

    def test_wl2_a_listed_write_is_fine_only_for_its_workflow(self):
        w = HEAD.replace("contents: read", "contents: write\n  issues: write\n  pull-requests: write")
        saved = dict(wl.WRITE_PERMISSIONS)
        wl.WRITE_PERMISSIONS["t.yml"] = ({"contents", "issues", "pull-requests"}, "opens pull requests")
        try:
            self.assertEqual(lint(wf("- run: echo\n", head=w)), [])
            self.assertEqual(rules(lint(wf("- run: echo\n", head=w), path=".github/workflows/other.yml")), ["WL2"])
        finally:
            wl.WRITE_PERMISSIONS.clear()
            wl.WRITE_PERMISSIONS.update(saved)

    def test_wl2_write_all_and_pull_request_target(self):
        self.assertEqual(rules(lint(wf("- run: echo\n", head=HEAD.replace("contents: read", "write-all").replace("permissions:\n  write-all", "permissions: write-all")))), ["WL2"])
        t = wf("- run: echo\n", head=HEAD.replace("workflow_dispatch:", "pull_request_target:\n    branches: [main]\n  workflow_dispatch:"))
        self.assertEqual(rules(lint(t)), ["WL2"])

    # WL3
    def test_wl3_an_input_a_step_output_and_a_matrix_value_in_a_run_line(self):
        for expr in ("inputs.jobs", "github.event.inputs.jobs", "steps.a.outputs.b", "needs.a.outputs.b", "matrix.t", "github.ref_name", "vars.X"):
            t = wf(f"- run: echo ${{{{ {expr} }}}}\n")
            self.assertEqual(rules(lint(t)), ["WL3"], expr)

    def test_wl3_through_env_and_the_workflows_own_numbers_it_is_fine(self):
        t = wf('- env:\n    JOBS: ${{ inputs.jobs }}\n  run: echo "$JOBS" ${{ github.run_number }} ${{ github.sha }} ${{ github.server_url }}\n')
        self.assertEqual(lint(t), [])

    def test_wl3_names_the_line_inside_a_block(self):
        t = wf("- run: |\n    echo a\n    echo ${{ inputs.jobs }}\n")
        found = lint(t)
        self.assertEqual([f.rule for f in found], ["WL3"])
        self.assertEqual(t.split("\n")[found[0].line - 1].strip(), "echo ${{ inputs.jobs }}")

    # WL4
    def test_wl4_a_secret_in_the_env_of_an_installing_or_building_step(self):
        for run in ("cargo install worker-build --version 0.8.7 --locked", "npx wrangler@4.148.0 deploy", "cargo build --release",
                    "npm install --ignore-scripts wrangler@4.148.0", "pip install x==1"):
            t = wf(f"- env:\n    TOKEN: ${{{{ secrets.T }}}}\n  run: {run}\n")
            self.assertIn("WL4", rules(lint(t)), run)

    def test_wl4_a_secret_for_a_plain_command_and_for_an_action_is_fine(self):
        t = wf('- env:\n    TOKEN: ${{ secrets.T }}\n  run: curl -sS -X POST -d x "$TOKEN"\n'
               f"- uses: actions/cache@{SHA} # v4\n  with:\n    key: ${{{{ secrets.K }}}}\n")
        self.assertEqual(lint(t), [])

    def test_wl4_a_secret_in_a_run_line_or_a_jobs_env(self):
        self.assertEqual(rules(lint(wf("- run: echo ${{ secrets.T }}\n"))), ["WL4"])
        t = wf("- run: echo\n", job_extra="    env:\n      T: ${{ secrets.T }}\n")
        self.assertEqual(rules(lint(t)), ["WL4"])

    # WL5
    def test_wl5_a_checkout_that_keeps_its_credentials(self):
        t = wf("- run: echo\n").replace("        with:\n          persist-credentials: false\n", "")
        self.assertEqual(rules(lint(t)), ["WL5"])
        t = wf("- run: echo\n").replace("persist-credentials: false", "persist-credentials: true")
        self.assertEqual(rules(lint(t)), ["WL5"])

    def test_wl5_a_listed_job_may_push(self):
        t = wf("- run: echo\n").replace("        with:\n          persist-credentials: false\n", "")
        saved = dict(wl.CHECKOUT_PUSH)
        wl.CHECKOUT_PUSH[("t.yml", "j")] = "pushes a tag"
        try:
            self.assertEqual(lint(t), [])
        finally:
            wl.CHECKOUT_PUSH.clear()
            wl.CHECKOUT_PUSH.update(saved)

    # WL6
    def test_wl6_cargo_install(self):
        good = "cargo install cargo-deny --version 0.19.7 --locked"
        self.assertEqual(lint(wf(f"- run: {good}\n")), [])
        for bad, why in (("cargo install cargo-deny --locked", "exact"), ("cargo install cargo-deny --version 0.19.7", "locked"),
                         ("cargo install cargo-deny --version 0.20.0 --locked", "tool-pins"), ("cargo install cargo-deny cargo-vet --version 0.19.7 --locked", "one tool"),
                         ("cargo install cargo-vet --version 0.10.2 --locked", "tool-pins"), ("cargo install cargo-deny --version ^0.19 --locked", "exact")):
            found = lint(wf(f"- run: {bad}\n"))
            self.assertEqual(rules(found), ["WL6"], bad)
            self.assertIn(why, found[0].msg, bad)

    def test_wl6_pip(self):
        self.assertEqual(lint(wf("- run: pip3 install --require-hashes -r iso/scripts/ci-requirements.txt\n")), [])
        self.assertEqual(lint(wf("- run: pip install x==1.0\n")), [])
        for bad in ("pip3 install awscli", "pip3 install --user awscli>=1", "pip3 install -r iso/scripts/ci-requirements.txt",
                    "pip3 install --require-hashes -r other.txt", "python3 -m pip install foo"):
            self.assertEqual(rules(lint(wf(f"- run: {bad}\n"))), ["WL6"], bad)

    def test_wl6_a_lock_needs_a_hash_per_requirement_and_the_pinned_versions(self):
        no_hash = ctx(requirements={"iso/scripts/ci-requirements.txt": "awscli==1.46.2\npyyaml==6.0.2\n"})
        t = wf("- run: pip3 install --require-hashes -r iso/scripts/ci-requirements.txt\n")
        self.assertIn("no hash", " ".join(f.msg for f in lint(t, c=no_hash)))
        old = ctx(requirements={"iso/scripts/ci-requirements.txt": LOCK.replace("1.46.2", "1.40.0")})
        self.assertIn("awscli", " ".join(f.msg for f in lint(t, c=old)))

    def test_wl6_npm_and_npx(self):
        self.assertEqual(lint(wf("- run: npm install --ignore-scripts --no-save wrangler@4.148.0\n")), [])
        self.assertEqual(lint(wf("- run: npx --yes wrangler@4.148.0 deploy\n")), [])
        # an option's value is no package
        self.assertEqual(lint(wf('- run: npm install --ignore-scripts --no-save --prefix "$RUNNER_TEMP/w" wrangler@4.148.0\n')), [])
        for bad in ("npm install wrangler@4.148.0", "npm install --ignore-scripts wrangler", "npm install --ignore-scripts wrangler@4.1.0",
                    "npx wrangler deploy", "npx --yes wrangler@4.1.0 deploy"):
            self.assertEqual(rules(lint(wf(f"- run: {bad}\n"))), ["WL6"], bad)

    def test_wl6_apt(self):
        self.assertEqual(lint(wf("- run: sudo apt-get update && sudo apt-get install -y --no-install-recommends build-essential xz-utils\n")), [])
        self.assertEqual(lint(wf("- run: sudo apt-get install -y rclone=1.60.1\n")), [])
        self.assertEqual(rules(lint(wf("- run: sudo apt-get install -y rclone\n"))), ["WL6"])

    def test_wl6_downloads_carry_their_sha256(self):
        ok = (f'- run: |\n    curl -sSL -o /tmp/t.zip https://x/v1.2.3/t.zip\n    echo "{H64}  /tmp/t.zip" | sha256sum -c -\n')
        self.assertEqual(lint(wf(ok)), [])
        self.assertEqual(rules(lint(wf("- run: curl -sSL -o /tmp/t.zip https://x/v1.2.3/t.zip\n"))), ["WL6"])
        wrong = ok.replace(H64, "cd" * 32)
        self.assertIn("not one of tool-pins", " ".join(f.msg for f in lint(wf(wrong))))
        old = ok.replace("v1.2.3", "v1.0.0")
        self.assertIn("pinned version", " ".join(f.msg for f in lint(wf(old))))
        self.assertEqual(rules(lint(wf("- run: curl -sSL https://x/i.sh | sh\n"))), ["WL6"])
        # a POST and a probe download nothing
        self.assertEqual(lint(wf('- run: curl -sS -X POST -d x https://x && curl -fsS -o /dev/null https://y\n')), [])

    def test_wl6_toolchains(self):
        t = wf(f"- uses: dtolnay/rust-toolchain@{SHA} # stable\n  with:\n    toolchain: nightly\n")
        self.assertEqual(rules(lint(t)), ["WL6"])
        for tc in ("1.99.1", "nightly-2026-10-28"):
            self.assertEqual(lint(wf(f"- uses: dtolnay/rust-toolchain@{SHA} # stable\n  with:\n    toolchain: {tc}\n")), [])
        self.assertEqual(rules(lint(wf("- run: echo\n"), c=ctx(toolchain="1.98.0"))), ["WL6"])

    # WL7
    def test_wl7_a_checkout_of_an_input_ref(self):
        t = wf(f"- uses: actions/checkout@{SHA} # v4\n  with:\n    ref: ${{{{ inputs.jobs }}}}\n    persist-credentials: false\n")
        self.assertEqual(rules(lint(t)), ["WL7"])
        t = wf(f"- uses: actions/checkout@{SHA} # v4\n  with:\n    ref: main\n    persist-credentials: false\n")
        self.assertEqual(lint(t), [])

    def test_wl7_the_release_tag_action_checks_what_it_says(self):
        action = "name: x\nruns:\n  using: composite\n  steps:\n    - run: echo\n      shell: bash\n"
        found = lint(action, path=".github/actions/release-tag/action.yml", c=ctx(release_tag_action="=~ cat-file -t"))
        self.assertEqual(rules(found), ["WL7"])
        self.assertEqual(lint(action, path=".github/actions/release-tag/action.yml"), [])

    # WL8
    def test_wl8_a_commit_id_outside_uses(self):
        t = wf(f"- env:\n    AZUL: {SHA}\n  run: echo\n")
        self.assertEqual(rules(lint(t)), ["WL8"])
        self.assertEqual(lint(wf(f"- env:\n    H: {H64}\n  run: echo\n")), [])

    # WL9
    def test_wl9_the_group_names_the_inputs_that_select(self):
        conc = "concurrency:\n  group: ${{ github.workflow }}-${{ github.ref }}\n  cancel-in-progress: true\n"
        bad = wf("- run: echo\n", head=HEAD + conc)
        found = lint(bad)
        self.assertEqual(rules(found), ["WL9"])
        good = wf("- run: echo\n", head=HEAD + conc.replace("${{ github.ref }}", "${{ github.ref }}-${{ inputs.jobs }}"))
        self.assertEqual(lint(good), [])
        # a group without cancelling excludes nothing
        self.assertEqual(lint(wf("- run: echo\n", head=HEAD + conc.replace("true", "false"))), [])

    def test_wl9_an_input_that_only_sizes_a_run_is_listed(self):
        conc = "concurrency:\n  group: ${{ github.workflow }}\n  cancel-in-progress: true\n"
        saved = dict(wl.PARAMETERS)
        wl.PARAMETERS["t.yml"] = {"jobs": "sizes"}
        try:
            self.assertEqual(lint(wf("- run: echo\n", head=HEAD + conc)), [])
        finally:
            wl.PARAMETERS.clear()
            wl.PARAMETERS.update(saved)

    # WL10
    def test_wl10_continue_on_error_and_or_true_on_a_gate(self):
        t = wf("- name: gate\n  continue-on-error: true\n  run: cargo test\n")
        self.assertEqual(rules(lint(t)), ["WL10"])
        self.assertEqual(rules(lint(wf("- run: cargo deny check || true\n"))), ["WL10"])
        self.assertEqual(lint(wf("- run: ./target/debug/azctl dev logs --lines 200 || true\n")), [])

    def test_wl10_a_listed_step_may_continue_and_a_stale_row_is_found(self):
        t = wf("- name: best effort\n  continue-on-error: true\n  uses: ./.github/actions/x\n")
        saved = dict(wl.CONTINUE_ON_ERROR)
        wl.CONTINUE_ON_ERROR[("t.yml", "best effort")] = "optional"
        try:
            self.assertEqual(lint(t), [])
            self.assertEqual(rules(lint(wf("- run: echo\n"))), ["WL10"])
        finally:
            wl.CONTINUE_ON_ERROR.clear()
            wl.CONTINUE_ON_ERROR.update(saved)

    # composite actions
    def test_a_composite_action_is_linted_too(self):
        action = "name: x\ndescription: y\nruns:\n  using: composite\n  steps:\n    - shell: bash\n      run: echo ${{ inputs.tag }}\n"
        self.assertEqual(rules(lint(action, path=".github/actions/x/action.yml")), ["WL3"])
        fine = action.replace("run: echo ${{ inputs.tag }}", 'env:\n        TAG: ${{ inputs.tag }}\n      run: echo "$TAG"')
        self.assertEqual(lint(fine, path=".github/actions/x/action.yml"), [])


@unittest.skipUnless(HAVE_YAML, "PyYAML is not installed")
class Shell(unittest.TestCase):
    def argvs(self, script):
        return [c.argv for c in wl.shell_commands(script)]

    def test_commands_are_split_and_prefixes_dropped(self):
        self.assertEqual(self.argvs("sudo apt-get update && sudo apt-get install -y a b\nFOO=1 cargo build || true"),
                         [["apt-get", "update"], ["apt-get", "install", "-y", "a", "b"], ["cargo", "build"], ["true"]])

    def test_heredocs_comments_continuations_and_redirects(self):
        script = "python3 - <<'EOF' >> out\nimport os; print('(')\nEOF\n# a comment\ncargo install \\\n  x --version 1.0.0 >/dev/null 2>&1\n(cd d && npx y)\n"
        self.assertEqual(self.argvs(script), [["python3", "-"], ["cargo", "install", "x", "--version", "1.0.0"], ["cd", "d"], ["npx", "y"]])

    def test_line_numbers_follow_the_script(self):
        cmds = wl.shell_commands("echo a\n\ncargo build", 10)
        self.assertEqual([(c.name, c.line) for c in cmds], [("echo", 10), ("cargo", 12)])


if __name__ == "__main__":
    unittest.main()
