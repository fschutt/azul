#!/usr/bin/env python3
"""The token server's issuer and RUSTSEC-2023-0071 (Marvin, timing of RSA private-key operations).

The issuer signs client-supplied blinded messages with `rsa` through blind-rsa-signatures. The
advisory is fixed in rsa 0.10.0, and nothing here ignores it any more. Every run checks that it
stays so:

  1. azlin-token's issuer key is still `SecretKey<Sha384, PSS, Randomized>` (blind.rs): the
     blinding stays as a second defence beside the constant-time release.
  2. every `rsa` in iso's, the Workers', the payments' and the fuzz crate's lock is 0.10.0 or newer.
  3. no deny.toml of iso ignores the advisory.

Exit 1 when one of them does not hold, 0 otherwise. `--self-test` checks the parsing on samples.
"""
import os
import re
import sys

ADVISORY = "RUSTSEC-2023-0071"
FIXED = (0, 10, 0)
LOCKS = ("Cargo.lock", "azworker/token/Cargo.lock", "azworker/watcher/Cargo.lock", "crates/azlin-pay-service/Cargo.lock", "fuzz/Cargo.lock")
DENY = ("deny.toml", "azworker/token/deny.toml", "azworker/watcher/deny.toml")
RANDOMIZED = re.compile(r"SecretKey<\s*Sha384\s*,\s*PSS\s*,\s*Randomized\s*>")


def issuer_randomized(blind_rs: str) -> bool:
    return bool(RANDOMIZED.search(blind_rs))


def fixed(version: str) -> bool:
    """rsa 0.10.0 or newer; a pre-release of 0.10.0 is older than the fix."""
    core, _, pre = version.partition("-")
    number = tuple(int(part) for part in core.split("+")[0].split("."))
    return number > FIXED or (number == FIXED and not pre)


def ignores(deny_toml: str) -> bool:
    """Whether the advisory stands on a line that is no comment."""
    return any(ADVISORY in line.split("#")[0] for line in deny_toml.splitlines())


def locked_versions(lock: str, name: str) -> list:
    return re.findall(r'name = "%s"\nversion = "([^"]+)"' % re.escape(name), lock)


def self_test() -> int:
    assert issuer_randomized("pub type Sk = SecretKey<Sha384, PSS, Randomized>;")
    assert not issuer_randomized("pub type Sk = SecretKey<Sha384, PSS, Deterministic>;")
    assert fixed("0.10.0") and fixed("0.10.1") and fixed("1.0.0")
    assert not fixed("0.9.10") and not fixed("0.10.0-rc.18")
    assert ignores('ignore = [\n    { id = "RUSTSEC-2023-0071", reason = "x" },\n]')
    assert not ignores("ignore = [\n    # RUSTSEC-2023-0071 is fixed\n]")
    lock = '[[package]]\nname = "rsa"\nversion = "0.10.0-rc.18"\n'
    assert locked_versions(lock, "rsa") == ["0.10.0-rc.18"]
    print("n19_triggers: self-test ok")
    return 0


def main() -> int:
    if "--self-test" in sys.argv:
        return self_test()
    iso = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    rc = 0
    with open(os.path.join(iso, "crates/azlin-token/src/blind.rs")) as f:
        blind = f.read()
    if issuer_randomized(blind):
        print("ok   the issuer key is SecretKey<Sha384, PSS, Randomized> (blinded signing)")
    else:
        print("FAIL the issuer key is no longer the Randomized variant: read %s again before "
              "anything ships" % ADVISORY)
        rc = 1
    for name in LOCKS:
        with open(os.path.join(iso, name)) as f:
            versions = locked_versions(f.read(), "rsa")
        old = [v for v in versions if not fixed(v)]
        if old:
            print("FAIL %s holds rsa %s: %s is fixed in 0.10.0" % (name, ", ".join(old), ADVISORY))
            rc = 1
        else:
            print("ok   %s: rsa %s" % (name, ", ".join(versions) or "-"))
    for name in DENY:
        with open(os.path.join(iso, name)) as f:
            if ignores(f.read()):
                print("FAIL %s ignores %s, which has a fixed release" % (name, ADVISORY))
                rc = 1
    return rc


if __name__ == "__main__":
    sys.exit(main())
