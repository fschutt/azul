#!/usr/bin/env python3
"""The workaround lto-refusal: a profile with lto = "thin" is turned into lto = false through the environment of cargo, and the build works."""
import os, sys
sys.path.insert(0, os.path.join(os.environ["AZCI_CASE"], "..", "..", "lib"))
import wasmcargo as w

w.write("Cargo.toml", '[package]\nname = "ltoprobe"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n\n[profile.release]\nlto = "thin"\ncodegen-units = 1\n')
w.write("src/main.rs", 'fn main() { println!("lto probe {}", 6 * 7); }\n')
code, out, seconds = w.build(env=["CARGO_PROFILE_RELEASE_LTO=false"])
print("cargo build with CARGO_PROFILE_RELEASE_LTO=false over a profile with lto = thin: exit %d after %.1f s" % (code, seconds))
if code:
    print(w.tail(out))
    sys.exit(1)
code, out, _ = w.run_built("ltoprobe")
print(out.strip())
sys.exit(code)
