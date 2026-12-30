#!/usr/bin/env python3
"""engine-compilers-test.py: engine/build.sh builds no engine with a compiler of Wasmer that only its sponsors may use in production.
cargo and rustc are two small scripts here, so it needs neither of them, no source of Wasmer and no network.

    python3 libs/azci-tools/engine-compilers-test.py"""
import os
import pathlib
import re
import subprocess
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parent / "engine" / "build.sh"
CARGO = """#!/bin/sh
echo "$*" >> "$CALLS"
case "$1" in
  tree) cat "$LINKED"; exit "$TREE_ENDS" ;;
  build) mkdir -p "$CARGO_TARGET_DIR/x86_64-unknown-linux-gnu/release"; echo engine > "$CARGO_TARGET_DIR/x86_64-unknown-linux-gnu/release/wasmer" ;;
esac
"""


class Compilers(unittest.TestCase):
    def build(self, linked, tree_ends=0, words=(), v8_is_here=True):
        """Runs build.sh in a stand-in for the source of Wasmer: (its end, what it said, the calls of cargo)."""
        with tempfile.TemporaryDirectory() as d:
            work = pathlib.Path(d)
            (work / "lib/cli").mkdir(parents=True)
            (work / "lib/cli/Cargo.toml").write_text("")
            # the library V8 that an earlier run fetched
            pin = re.search(r"v8-linux-amd64\.tar\.xz ([0-9a-f]{64})", SCRIPT.read_text()).group(1)
            v8 = work / "target/v8" / pin[:16]
            for name in ("lib/libv8.a", "include/v8.h") if v8_is_here else ():
                (v8 / name).parent.mkdir(parents=True)
                (v8 / name).write_text("")
            (work / "bin").mkdir()
            for name, text in (("cargo", CARGO), ("rustc", "#!/bin/sh\necho 'host: x86_64-unknown-linux-gnu'\n")):
                (work / "bin" / name).write_text(text)
                (work / "bin" / name).chmod(0o755)
            (work / "linked").write_text("".join(f"{crate} v7.6.0 (/source)\n" for crate in linked))
            env = {"PATH": f"{work / 'bin'}:{os.environ['PATH']}", "CARGO_TARGET_DIR": str(work / "target"), "CALLS": str(work / "calls"),
                   "LINKED": str(work / "linked"), "TREE_ENDS": str(tree_ends)}
            ended = subprocess.run(["bash", str(SCRIPT), *words], cwd=work, env=env, capture_output=True, text=True)
            return ended.returncode, ended.stderr, (work / "calls").read_text().splitlines() if (work / "calls").exists() else []

    def test_cranelift_alone_is_built(self):
        code, said, calls = self.build(["wasmer-cli", "wasmer-compiler-cranelift"])
        self.assertEqual(code, 0, said)
        self.assertEqual([call.split()[0] for call in calls], ["tree", "build"])
        for call in calls:
            features = call.split("--features ")[1].split()[0].split(",")
            self.assertEqual(features, ["cranelift", "wasm-c-api", "napi-v8"])

    def test_the_first_step_loads_the_crates_and_builds_nothing(self):
        code, said, calls = self.build(["wasmer-cli"], words=["fetch"])
        self.assertEqual((code, calls), (0, ["fetch --locked --manifest-path lib/cli/Cargo.toml"]), said)

    def test_the_build_loads_no_library(self):
        code, said, calls = self.build(["wasmer-cli", "wasmer-compiler-cranelift"], v8_is_here=False)
        self.assertEqual((code, calls), (2, []), said)
        self.assertIn("run build.sh fetch first", said)

    def test_an_engine_with_a_compiler_for_sponsors_is_not_built(self):
        for name in ("wasmer-compiler-singlepass", "wasmer-compiler-llvm"):
            code, said, calls = self.build(["wasmer-cli", "wasmer-compiler-cranelift", name])
            self.assertEqual((code, len(calls)), (2, 1), said)
            self.assertIn("only sponsors of Wasmer", said)

    def test_without_an_answer_of_cargo_no_engine_is_built(self):
        for linked, ends in (([], 0), (["wasmer-cli"], 0), (["wasmer-compiler-cranelift"], 101)):
            code, said, calls = self.build(linked, ends)
            self.assertEqual((code, len(calls)), (2, 1), said)


if __name__ == "__main__":
    unittest.main()
