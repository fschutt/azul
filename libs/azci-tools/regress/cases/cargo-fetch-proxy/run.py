#!/usr/bin/env python3
"""cargo fetch of a crate of crates.io through the TLS proxy on the host (the cargo of the store has no TLS)."""
import os, subprocess, sys, time
sys.path.insert(0, os.path.join(os.environ["AZCI_CASE"], "..", "..", "lib"))
import wasmcargo as w

proxy = subprocess.Popen([sys.executable, "-I", os.path.join(os.environ["AZCI_CASE"], "..", "..", "lib", "https-proxy.py"), "8899"],
                         stderr=subprocess.DEVNULL)
time.sleep(2)
try:
    w.write("Cargo.toml", '[package]\nname = "online"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n\n[dependencies]\nitoa = "1"\n')
    w.write("src/main.rs", "fn main() {}\n")
    code, out, seconds = w.cargo(["fetch", "--manifest-path", "/work/Cargo.toml"], net=True,
                                 env=["https_proxy=http://127.0.0.1:8899", "http_proxy=http://127.0.0.1:8899"], timeout=300)
    print("cargo fetch through the proxy: exit %d after %.1f s" % (code, seconds))
    print(w.tail(out, 8))
    got = [p for p in (w.WORK / "home" / "cargo" / "registry" / "src").glob("*/itoa-*")] if (w.WORK / "home" / "cargo" / "registry" / "src").exists() else []
    print("downloaded: " + " ".join(sorted(p.name for p in got)))
    sys.exit(code)
finally:
    proxy.terminate()
