#!/usr/bin/env python3
"""The two events that change the verdict on RUSTSEC-2023-0071 for the token server's issuer.

The issuer signs client-supplied blinded messages with `rsa` through blind-rsa-signatures. The
Marvin timing advisory has no fixed `rsa` release, and deny.toml ignores it because the issuer
uses the Randomized variant (blinding, the standard defence against that attack class). That
reasoning holds only while both of these stay true, so the weekly run checks them:

  1. azlin-token's issuer key is still `SecretKey<Sha384, PSS, Randomized>` (blind.rs).
  2. the advisory still lists no patched `rsa` version. Once it does, bump `rsa` and drop the
     ignore: a constant-time release is the real fix.

Exit 1 when either changed, 0 otherwise. `--self-test` checks the parsing on samples.
"""
import glob
import os
import re
import sys

RANDOMIZED = re.compile(r"SecretKey<\s*Sha384\s*,\s*PSS\s*,\s*Randomized\s*>")


def issuer_randomized(blind_rs: str) -> bool:
    return bool(RANDOMIZED.search(blind_rs))


def patched_versions(advisory_md: str) -> list:
    m = re.search(r"^\[versions\]\s*$(.*?)^```", advisory_md, re.S | re.M)
    block = m.group(1) if m else advisory_md
    p = re.search(r"patched\s*=\s*\[(.*?)\]", block, re.S)
    if not p:
        return []
    return [v.strip().strip('"') for v in p.group(1).split(",") if v.strip().strip('"')]


def locked_versions(lock: str, name: str) -> list:
    return re.findall(r'name = "%s"\nversion = "([^"]+)"' % re.escape(name), lock)


def find_advisory() -> str:
    home = os.path.expanduser("~/.cargo")
    for pattern in ("advisory-dbs/*/crates/rsa/RUSTSEC-2023-0071.md",
                    "advisory-db/crates/rsa/RUSTSEC-2023-0071.md"):
        hits = glob.glob(os.path.join(home, pattern))
        if hits:
            return hits[0]
    return ""


def self_test() -> int:
    assert issuer_randomized("pub type Sk = SecretKey<Sha384, PSS, Randomized>;")
    assert not issuer_randomized("pub type Sk = SecretKey<Sha384, PSS, Deterministic>;")
    md = '```toml\n[advisory]\nid = "RUSTSEC-2023-0071"\n[versions]\npatched = []\n```\n'
    assert patched_versions(md) == []
    md2 = md.replace("patched = []", 'patched = [">= 0.10.0"]')
    assert patched_versions(md2) == [">= 0.10.0"]
    lock = '[[package]]\nname = "rsa"\nversion = "0.10.0-rc.18"\n'
    assert locked_versions(lock, "rsa") == ["0.10.0-rc.18"]
    print("n19_triggers: self-test ok")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return self_test()
    iso = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    rc = 0
    blind = open(os.path.join(iso, "crates/azlin-token/src/blind.rs")).read()
    if issuer_randomized(blind):
        print("ok   the issuer key is SecretKey<Sha384, PSS, Randomized> (blinded signing)")
    else:
        print("FAIL the issuer key is no longer the Randomized variant: the RUSTSEC-2023-0071 "
              "ignore in deny.toml no longer holds; re-read it before anything ships")
        rc = 1
    lock = open(os.path.join(iso, "Cargo.lock")).read()
    print("     rsa %s, blind-rsa-signatures %s" % (
        ", ".join(locked_versions(lock, "rsa")) or "-",
        ", ".join(locked_versions(lock, "blind-rsa-signatures")) or "-"))
    adv = find_advisory()
    if not adv:
        print("warn the advisory database is not on this machine (cargo deny fetch): "
              "the patched-release check did not run")
        return rc
    patched = patched_versions(open(adv).read())
    if patched:
        print("FAIL RUSTSEC-2023-0071 now lists a patched rsa (%s): bump rsa and remove the "
              "ignore from deny.toml" % ", ".join(patched))
        rc = 1
    else:
        print("ok   RUSTSEC-2023-0071 still lists no patched rsa release")
    return rc


if __name__ == "__main__":
    sys.exit(main())
