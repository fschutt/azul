#!/usr/bin/env python3
"""lto = "thin" in a profile, nothing changed: the rustc of the store (LLVM 21) cannot read the bitcode of its std (LLVM 22) and refuses.
This case passes only when a rustc builds it, which is the day the workaround lto-refusal can go."""
import os, sys
sys.path.insert(0, os.path.join(os.environ["AZCI_CASE"], "..", "..", "lib"))
import wasmcargo as w

w.write("Cargo.toml", '[package]\nname = "ltoprobe"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n\n[profile.release]\nlto = "thin"\ncodegen-units = 1\n')
w.write("src/main.rs", 'fn main() { println!("lto probe {}", 6 * 7); }\n')
code, out, seconds = w.build()
print("cargo build with lto = thin: exit %d after %.1f s" % (code, seconds))
print(w.tail(out, 6))
if code:
    sys.exit(1)
code, out, _ = w.run_built("ltoprobe")
print(out.strip())
sys.exit(code)
