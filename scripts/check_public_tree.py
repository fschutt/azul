#!/usr/bin/env python3
"""This repository is public: nothing secret may be committed to it.

Checks every tracked text file for credentials (private keys, JWTs, cloud and GitHub tokens, a
password or API key written into a file), and for notes that belong in the private repository
(prompts, progress logs, dated plans, audit papers: `scripts/*.PROGRESS.md`,
`scripts/*_YYYY_MM_DD.md`, `audit/`, `scripts/ideas/`). Exit code 1 lists every finding.

    python3 scripts/check_public_tree.py            the tracked tree
    python3 scripts/check_public_tree.py --self-test
"""
import hashlib
import posixpath
import re
import subprocess
import sys

# Credentials, as their issuers write them. A test that needs a key makes one at run time.
CREDENTIALS = [
    # a header with a key body under it (a header alone is how tests spell a secret-shaped file)
    (
        "private key",
        re.compile(
            r"-----BEGIN (?:RSA |EC |DSA |OPENSSH |ENCRYPTED )?PRIVATE KEY-----\s*\n"
            r"(?:[A-Za-z0-9+/=]{20,}\s*\n){2,}"
        ),
    ),
    ("JWT", re.compile(r"\beyJ[A-Za-z0-9_-]{16,}\.eyJ[A-Za-z0-9_-]{16,}\.[A-Za-z0-9_-]{16,}")),
    # AWS's documentation keys (AKIAIOSFODNN7EXAMPLE) are the published SigV4 test vectors
    ("AWS access key id", re.compile(r"\b(?:AKIA|ASIA)(?![0-9A-Z]{9}EXAMPLE\b)[0-9A-Z]{16}\b")),
    ("GitHub token", re.compile(r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{36}\b|\bgithub_pat_[A-Za-z0-9_]{60,}")),
    ("Slack token", re.compile(r"\bxox[abprs]-[A-Za-z0-9-]{10,}")),
    ("Google API key", re.compile(r"\bAIza[0-9A-Za-z_-]{35}\b")),
    ("Stripe key", re.compile(r"\b(?:sk|rk)_live_[0-9A-Za-z]{20,}")),
    (
        "a secret written into a file",
        re.compile(
            r"(?i)\b(?:password|passwd|secret(?:_key)?|api[_-]?key|access[_-]?token|auth[_-]?token)"
            r"\s*[:=]\s*[\"'](?![<$])(?P<value>[A-Za-z0-9+/_=.-]{24,})[\"']"
        ),
    ),
]

# Prompts, progress logs, dated plans and audit papers: the private repository keeps them. What a
# reader of the code needs stands in the code.
AGENT_NOTE = re.compile(
    r"^(?:audit/|scripts/(?:audits|ideas|waves|refactor)/"
    r"|(?:scripts|docs?)/[^/]+(?:\.PROGRESS|_20[0-9]{2}_[0-9]{2}_[0-9]{2})\.md$)"
)

# Test data that looks like a secret and opens nothing: file -> (what it is, the first 12 digits of the SHA-256 of each text that is found). Each one
# was read before it came into this list; another text in the same file is a finding.
MADE_UP = {
    "apps/workspace/src/ws_e2e_runners.rs": ("ghp_ExampleOnlyNotARealToken: a scene types it", ("ca17037107c7",)),
    "apps/workspace/src/ws_runners_test.rs": ("ghp_ExampleOnlyNotARealToken", ("ca17037107c7",)),
    "iso/crates/azctl/src/ctl/secret_sinks_tests.rs": ("its signature is the text signature-bytes", ("fa56c7d8546e",)),
    "iso/crates/azctl/src/ctl/setup_tests.rs": ("0123456789abcdef repeated, in addresses that are refused", ("b16856bcebcc",)),
    "iso/crates/azctl/src/ctl/testing/differential.rs": ("AKIADIFFERENTIAL...: words of a dry run", ("db57337e0187",)),
    "iso/crates/azinit/src/s3d/admin.rs": ("k11-token-never-answered in base64", ("7121049d0edd",)),
    "iso/crates/azinit/src/s3d/memory/cache_tests.rs": ("a7f3c9e1-random-object-key", ("48b6ed4ea6d4",)),
    "iso/crates/azlin-proto/src/node_toml.rs": ("secret-seed-bytes-that-must-not-leak in base64", ("e715e8fab2a9", "4c4c873e8648", "3691e2ba3d50", "c7a7cf1a8e18")),
    "iso/crates/azlin-proto/src/scrub.rs": ("what the scrubber has to take out of a log", ("fa56c7d8546e", "2b7ffbea4c39")),
    "iso/crates/azlin-token/src/tests/hello_tests.rs": ("pi_3Qk11_secret_neverlogged", ("d4bcc4b410ce",)),
    "iso/fixtures/rsa/jws-test-key.pem": ("the key of the tests of signatures", ("178e99d4af00",)),
    "iso/fixtures/rsa/notify-test-key.pem": ("the key of the tests of notifications", ("b0166a34ec2b",)),
    "iso/fixtures/turso/POST v1_organizations_azlin_databases_azlin-trial_auth_tokens.json": ("an answer written by hand, for fixture-db-id", ("ca820fb68a4c",)),
    "libs/azci-tools/experiments/e1-wordpress.py": ("e1-password-not-a-secret", ("7e8a6121f9dd",)),
    "libs/azci/src/door_secrets_test.rs": ("the letters and digits in their order, for a stand-in of the same shape", ("d8fe76b428b9",)),
    "libs/forge/src/gitlab_test.rs": ("0123456789abcdef repeated", ("097ee8a5f6e0",)),
    "libs/workspace-core/testdata/openssh_mldsa44_ed25519_1": ("a key of the reader's tests, made by OpenSSH for them", ("5bec8924af09",)),
    "libs/workspace-core/testdata/openssh_mldsa44_ed25519_2": ("a key of the reader's tests, made by OpenSSH for them", ("10d5f4525c79",)),
}

# The names of the texts that a person reads: `azworkspace-person-password = Password of this computer` in an `.ftl` file. Code takes a text by its
# name, for example `let password = "azworkspace-person-password";`, and such a name is no secret.
TEXT_NAME = re.compile(r"^([A-Za-z][A-Za-z0-9_-]*) *=", re.MULTILINE)

SKIP_SUFFIXES = (".lock", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".ico", ".ttf", ".otf", ".woff",
                 ".woff2", ".pdf", ".zip", ".gz", ".zst", ".wasm", ".bin", ".mp4", ".mp3", ".ogg")


def text_names(paths, read):
    names = set()
    for path in paths:
        if path.endswith(".ftl"):
            try:
                names.update(TEXT_NAME.findall(read(path).decode("utf-8", "replace")))
            except OSError:
                continue
    return names


def findings_in(path, text, made_up=(), names=frozenset()):
    out = []
    for name, pattern in CREDENTIALS:
        for m in pattern.finditer(text):
            if hashlib.sha256(m.group(0).encode()).hexdigest()[:12] in made_up:
                continue
            if m.groupdict().get("value") in names:
                continue
            line = text.count("\n", 0, m.start()) + 1
            out.append(f"{path}:{line}: {name}")
    return out


def note_finding(path):
    if AGENT_NOTE.match(path):
        return [f"{path}: an agent prompt or progress log (keep it in the private repository's notes/)"]
    return []


def link_finding(path, target):
    """A link that leads out of the repository names a folder of one computer, and a machine of an azci network refuses a tree with one."""
    end = posixpath.normpath(posixpath.join("/repo", posixpath.dirname(path), target))
    if target.startswith("/") or not (end + "/").startswith("/repo/"):
        return [f"{path}: a link to {target}, which is outside of the repository"]
    return []


def links():
    """Path and target of every link that git knows, also of one that is not checked out."""
    rows = subprocess.run(["git", "ls-files", "-s", "-z"], capture_output=True, check=True).stdout.decode().split("\0")
    for row in rows:
        head, _, path = row.partition("\t")
        if head.startswith("120000 "):
            yield path, subprocess.run(["git", "cat-file", "blob", head.split()[1]], capture_output=True, check=True).stdout.decode("utf-8", "replace")


def tracked():
    out = subprocess.run(["git", "ls-files", "-z"], capture_output=True, check=True).stdout
    return [p for p in out.decode().split("\0") if p]


def check(paths, read, made_up=MADE_UP):
    found, names = [], text_names(paths, read)
    for path in paths:
        found += note_finding(path)
        if path.endswith(SKIP_SUFFIXES):
            continue
        try:
            data = read(path)
        except OSError:
            continue
        if b"\0" in data[:8192] or len(data) > 4 * 1024 * 1024:
            continue
        found += findings_in(path, data.decode("utf-8", "replace"), made_up.get(path, ("", ()))[1], names)
    return found


def self_test():
    fake = {
        "a.py": b"-----BEGIN PRIVATE KEY-----\n" + b"MIIEvQIBADANBgkqhkiG9w0BAQEFAASC\n" * 3 + b"-----END PRIVATE KEY-----\n",
        "a2.py": b"KEY = '-----BEGIN PRIVATE KEY-----'  # a test's secret-shaped file\n",
        "e2.rs": b"const S3_ACCESS_KEY: &str = \"AKIAIOSFODNN7EXAMPLE\";\n",
        # split, so this file does not trip its own check
        "b.md": b"token: eyJ" + b"hbGciOiJFZERTQSJ9x.eyJ" + b"hIjoicncifQxxxxxxxxx.c2lnbmF0dXJlc2lnbmF0dXJl\n",
        "c.rs": b"let password = \"hunter2hunter2hunter2hunter2\";\n",
        "d.rs": b"let password = \"<from the keyring>\"; // fine\n",
        "e.txt": b"AKIA" + b"ABCDEFGHIJKLMNOP\n",
        "scripts/NEW_AGENT_2026_10_09.md": b"notes\n",
        "scripts/X.PROGRESS.md": b"notes\n",
        "scripts/run_e2e.py": b"print('ok')\n",
        "audit/A1.md": b"findings\n",
        "doc/python_native_types.md": b"design\n",
    }
    got = check(list(fake), lambda p: fake[p])
    want = {"a.py", "b.md", "c.rs", "e.txt", "scripts/NEW_AGENT_2026_10_09.md", "scripts/X.PROGRESS.md",
            "audit/A1.md"}
    hit = {f.split(":")[0] for f in got}
    assert hit == want, f"self-test: flagged {sorted(hit)}, want {sorted(want)}"
    # a text that is known is no finding, another one in the same file is
    known = {"c.rs": ("made up", (hashlib.sha256(b'password = "' + b'hunter2' * 4 + b'"').hexdigest()[:12],))}
    assert not check(["c.rs"], lambda p: fake[p], known)
    assert check(["c.rs"], lambda p: fake[p].replace(b"hunter2h", b"another2"), known)
    assert len(check(["c.rs"], lambda p: fake[p] + fake["e.txt"], known)) == 1
    # the name of a text is no secret; without the text of that name the same line is a finding
    takes = 'let password = "%s";\n'
    name = "workspace-person-password"
    texts = {"field.rs": (takes % name).encode(), "other.rs": (takes % (name + "-1")).encode(), "en.ftl": f"{name} = Password of this computer\n".encode()}
    assert not check(["field.rs", "en.ftl"], lambda p: texts[p])
    assert check(["field.rs"], lambda p: texts[p])
    assert check(["other.rs", "en.ftl"], lambda p: texts[p])
    outside = [("a", "/Users/x/a"), ("a", "../a"), ("lib/a", "../../b"), ("lib/a", "../b/../../c")]
    assert all(link_finding(*link) for link in outside), "a link that leads out is let through"
    assert not any(link_finding(*link) for link in [("lib/a", "../b"), ("a", "lib/b"), ("lib/x/a", "../../..b")]), "a link inside is refused"
    print("self-test ok")


def main():
    if "--self-test" in sys.argv:
        self_test()
        return 0
    found = check(tracked(), lambda p: open(p, "rb").read())
    for link in links():
        found += link_finding(*link)
    if found:
        print("This repository is public; these must not be committed:", file=sys.stderr)
        for f in found:
            print("  " + f, file=sys.stderr)
        return 1
    print("public tree: no credentials, no agent notes, no link that leads out")
    return 0


if __name__ == "__main__":
    sys.exit(main())
