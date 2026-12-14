#!/usr/bin/env python3
"""baseline-arm-features.py <wasmer source folder>

A scratch change for the experiment baseline-bench.sh, never one of the patches of tools.json and never kept.

Wasmer 7.6.0 knows one Arm feature, NEON (lib/types/src/target.rs), and the LLVM backend always names the CPU "generic" (lib/compiler-llvm/src/config.rs).
So `wasmer compile -m lse` is an error, and an artifact for a machine with more than Advanced SIMD cannot be made. This script adds eight features to the
enum so that the experiment can measure whether they buy anything on the module the CI runs: lse, dotprod, fullfp16, rcpc, i8mm, bf16, sve, sve2 (the names of LLVM and of `compile -m`).
It changes the enum, the detection of the host, the text of each feature (the flag of `compile -m` and the LLVM name) and nothing else.
An engine built with it must not load an artifact of the unchanged 7.6.0, and the unchanged one must not load an artifact of this one (the bits of a feature that
it does not know). The experiment only uses the one binary for both.
"""
import pathlib
import sys

src = pathlib.Path(sys.argv[1]) / "lib/types/src/target.rs"
text = src.read_text()
# (variant, the name for `compile -m` and for LLVM, the name for is_aarch64_feature_detected!)
names = [("LSE", "lse", "lse"), ("DOTPROD", "dotprod", "dotprod"), ("FP16", "fullfp16", "fp16"), ("RCPC", "rcpc", "rcpc"), ("I8MM", "i8mm", "i8mm"),
         ("BF16", "bf16", "bf16"), ("SVE", "sve", "sve"), ("SVE2", "sve2", "sve2")]


def once(old, new):
    global text
    if text.count(old) != 1:
        sys.exit("baseline-arm-features: %r is not found exactly once in target.rs" % old[:60])
    text = text.replace(old, new)


once("    // ARM features\n    NEON,\n", "    // ARM features\n    NEON,\n" + "".join("    %s,\n" % v for v, _, _ in names))
once(
    '        if std::arch::is_aarch64_feature_detected!("neon") {\n            features.insert(Self::NEON);\n        }\n',
    '        if std::arch::is_aarch64_feature_detected!("neon") {\n            features.insert(Self::NEON);\n        }\n'
    + "".join('        if std::arch::is_aarch64_feature_detected!("%s") {\n            features.insert(Self::%s);\n        }\n' % (s, v) for v, _, s in names),
)
once('            "neon" => Ok(Self::NEON),\n', '            "neon" => Ok(Self::NEON),\n' + "".join('            "%s" => Ok(Self::%s),\n' % (n, v) for v, n, _ in names))
once('                Self::NEON => "neon",\n', '                Self::NEON => "neon",\n' + "".join('                Self::%s => "%s",\n' % (v, n) for v, n, _ in names))
src.write_text(text)
print("baseline-arm-features: %d features added to %s" % (len(names), src))
