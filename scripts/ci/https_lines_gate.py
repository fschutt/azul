#!/usr/bin/env python3
"""What a line downloads comes over https, and it is compared before it is used.

  python3 scripts/ci/https_lines_gate.py            judges every text file that git knows
  python3 scripts/ci/https_lines_gate.py --places   prints also the places that the list lets through

`curl ci.azlin.io/install.sh | bash` asks over http, because curl takes http for an address without a beginning. Whoever is on the way, for example the owner
of a Wi-Fi in a hotel, can send another script, and it runs. A signature that the script checks later does not help: the script itself is what was replaced.

Over https the server can still send another file than yesterday: somebody took it over, or the project moved its tag. So a script takes a file with
`fetch URL SHA256 FILE` (libs/azci-tools/fetch.sh), which removes a file with another SHA-256, and a program of npm, pip or cargo with its exact version and a
lock file. What a program of others starts gets no token: `TOKEN=... one-command`, never `export TOKEN`.

Allowed is the computer itself (http://127.0.0.1, localhost). A place that is right says why, on its line or the line above:
    # http: <three words or more>      for the rule about http
    # fetch: <three words or more>     for the other rules
Places that wait for somebody else, and texts that cannot carry the comment, stand in scripts/ci/https_lines_left.txt with a reason.

Ends: 0 all lines are fine, 1 some are not (each is printed), 3 the gate does not find its own examples or cannot read its list.
"""
import argparse, collections, re, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(Path(__file__).resolve().parent))
import shell_gate  # noqa: E402  (its reader of commands and of the list)

LEFT = "scripts/ci/https_lines_left.txt"
RULES = {
    "without-https": "write https://, or say why not: # http: ...",
    "script-of-others": "a script from the network that runs at once is whatever the server sends today. Fetch the file of one version with its SHA-256",
    "packages-unsigned": "the packages are taken without a signature, so the server and everybody on the way decide what is installed. Give the key of the list (apt: signed-by=)",
    "download-uncompared": "nobody compares what arrived. Take `fetch URL SHA256 FILE` of libs/azci-tools/fetch.sh",
    "npm-uncompared": "`npx NAME`, `npm install NAME` and `npm ci` with its scripts take the packages of today and run them. Take package.json with a lock file and `npm ci --ignore-scripts`",
    "cargo-uncompared": "`cargo install` without --locked takes the newest version of each dependency, and without a version the newest program. `cargo wasix` loads a compiler that nobody compares: azci_wasix_rust of libs/azci-tools/pins.sh",
    "pip-uncompared": "`pip install NAME` takes the version of today. Write NAME==VERSION, or -r with a file of versions",
    "image-uncompared": "a tag like debian:12 is another image next week. Name the image with its sum: debian:12@sha256:...",
    "token-for-all": "an exported token reaches every program that starts after it. Give it to the one command that needs it: `NAME=... command`",
}
PROGRAM = r"(?:\bcurl(?:\.exe)?|\bwget|\birm|\biwr|\bInvoke-WebRequest|\bInvoke-RestMethod)\b"
NAME = r"(?:[a-z0-9-]+\.)+(?:io|com|org|net|rs|dev|de|sh|app|me|cloud)"
WITHOUT_HTTPS = re.compile(PROGRAM + r"(?=\s)[^|;`]*?[\s'\"](?:http://(?!127\.|localhost|0\.0\.0\.0|\[::1\]|\$|%|\{|host\b)[a-z0-9]|" + NAME + r"/)", re.I)
# our own install scripts check a signature with a key that they hold, and the Workers in front of them are ours
OURS = r"https://(?:(?:ci|proxy|tools)\.azlin\.io|\$\{(?:host|installHost)\})/"
SCRIPT = re.compile(PROGRAM + r"(?=\s)(?![^|]*" + OURS + r")[^|;`]*https?://(?!127\.|localhost)[^|;`]*\|\s*(?:sudo\s+(?:-\S+\s+)*)?(?:env\s+(?:\w+=\S*\s+)*)?(?:ba|z|da)?(?:sh|iex|python3?|perl|node)\b", re.I)
UNSIGNED = re.compile(r"\btrusted=yes\b|\bgpgcheck\s*=\s*0|--allow-untrusted\b|--nogpgcheck\b|--allow-unauthenticated\b|\bSigLevel\s*=\s*(?:Never|Optional TrustAll|TrustAll)|--no-gpg-checks\b")
HTTP_REASON = re.compile(r"(?:#|//|<!--) http: \S+(?: \S+){2,}")
FETCH_REASON = re.compile(r"(?:#|//|<!--) fetch: \S+(?: \S+){2,}")

BEGIN = shell_gate.BEGIN
ADDRESS = re.compile(r"https?://(?!127\.|localhost|0\.0\.0\.0|\[::1\]|\$)[A-Za-z0-9$]")
COMPARED = re.compile(r"\bsha(?:256|384|512)sum\b|\bshasum\b|\bgpgv\b|\bgpg\b.*--verify|\bcompare_sum\b|\bminisign\b|\bcosign\b|openssl dgst|Get-FileHash|hashlib|\battestation verify\b|\bsha\w*_of\b")
NOWHERE = re.compile(r"(?:-o|--output|-O|\d?>)\s*/dev/null|\s-o\s*-(?=\s|$)|2>&1")
INTO = re.compile(r"\s(?:-[a-zA-Z]*[oO]\b|--output\b|--remote-name\b|-O)|[^2&<]>\s*(?!/dev/null)[\"$\w./~]|\|\s*(?:sudo\s+)?(?:tar|gunzip|gzip|xz|zstd|unzip|bsdtar|dd|tee|gpg|python3?|sh|bash)\b")


def shell(lines):
    """(rule, line) of a script. `lines`: the script; the commands come joined from shell_gate."""
    found, from_network = [], set()
    for n, code in shell_gate.commands(lines):
        for m in re.finditer(r"\b(\w+)=[\"']?(?:\$\{\w+:?-)?[\"']?https://", lines[n - 1]): from_network.add(m[1])
        fetches = re.search(BEGIN + r"(?:curl|wget)\s", code)
        # `--cacert` names the certificate of a server that the script itself has started
        if fetches and "--cacert" not in code and not re.search(OURS, code) and INTO.search(NOWHERE.sub(" ", code)):
            asks = ADDRESS.search(code) or any(re.search(r"\$\{?" + v + r"\b", code) for v in from_network)
            # the comparison stands on the same line or in the next ones
            if asks and not COMPARED.search("\n".join(lines[n - 1:n + 12])): found.append(("download-uncompared", n))
        if re.search(BEGIN + r"npx\s+(?!--no-install|--no\s|--offline|--version)", code): found.append(("npm-uncompared", n))
        if re.search(BEGIN + r"npm\s+(?:install|i|pack|exec|x)\s", code + " ") and not re.search(r"--package-lock-only|--offline|\s\.{0,2}/\S*\.tgz|\snpm (?:install|i|pack)\s*(?:--\S+\s*)*$", code): found.append(("npm-uncompared", n))
        if re.search(BEGIN + r"(?:npm\s+ci|yarn\s+install|pnpm\s+install)\b", code) and "--ignore-scripts" not in code: found.append(("npm-uncompared", n))
        if re.search(BEGIN + r"cargo\s+(?:\+\S+\s+)?install\s", code) and not re.search(r"--path\b|--list\b", code) and not (re.search(r"--locked\b", code) and re.search(r"--version[ =]=?\"?[\d$]|--rev[ =]|@=?[\d$]", code)): found.append(("cargo-uncompared", n))
        if re.search(r"\bcargo[ -]wasix\s+(?:download-toolchain|build|install|run|test)\b", code): found.append(("cargo-uncompared", n))
        pip = re.search(BEGIN + r"(?:python3?\S*\s+-m\s+)?pip3?\s+install\s+(.*)", code)
        if pip:
            words = [w for w in re.split(r"\s+", re.split(r"[;&|)]", pip[1])[0]) if w]
            names = [w for i, w in enumerate(words) if not w.startswith("-") and not (i and words[i - 1] in ("-r", "-c", "--target", "-t", "--prefix", "--requirement", "--index-url", "--python", "--platform", "--root-user-action"))]
            if any(not re.search(r"==|^[\"']?[./$]|\.whl|\.tar\.gz|^\d*>", w) for w in names): found.append(("pip-uncompared", n))
        image = re.search(BEGIN + r"(?:docker|podman)\s+(?:run|pull|create)\s+(.*)", code)
        if image and any(re.fullmatch(r"(?:[\w.-]+/)*[a-z][\w.-]*:[\w.-]+", w) for w in re.split(r"\s+", image[1])): found.append(("image-uncompared", n))
        if re.search(BEGIN + r"export\s+(?!-n)(?:\w+(?:=\S*)?\s+)*\w*(?:TOKEN|SECRET|PASSWORD|API_KEY)\w*(?:=|\s|$)", code): found.append(("token-for-all", n))
    return found


def workflow(lines):
    """The same for the `run:` parts of a workflow file. A line of such a file that begins with a command is one of them."""
    return shell([re.sub(r"^(\s*)(?:- )?run:\s*[|>]?[-+]?\s*", r"\1", line) for line in lines])


ASKS = re.compile(PROGRAM, re.I)


def places(name, text, _strict=frozenset()):
    """(rule, line, text of the line, has it a reason) of every place of a file."""
    lines, hits = text.split("\n"), []
    asked = {text.count("\n", 0, m.start()) for m in ASKS.finditer(text)}   # the two patterns are slow, and few lines hold one of the programs
    for n, line in enumerate(lines, 1):
        if n - 1 in asked and WITHOUT_HTTPS.search(line): hits.append(("without-https", n))
        if n - 1 in asked and SCRIPT.search(line): hits.append(("script-of-others", n))
        if UNSIGNED.search(line): hits.append(("packages-unsigned", n))
    if shell_gate.is_workflow(name): hits += workflow(lines)
    elif name.endswith((".sh", ".bash")): hits += shell(lines)
    out = []
    for rule, n in sorted(set(hits), key=lambda h: h[1]):
        reason = HTTP_REASON if rule == "without-https" else FETCH_REASON
        out.append((rule, n, " ".join(lines[n - 1].split()), bool(reason.search(lines[n - 1]) or (n > 1 and reason.search(lines[n - 2])))))
    return out


CASES = [  # (file, line, the rules it must find)
    ("a.md", "curl -fsSL ci.azlin.io/install.sh | bash", ["without-https"]),
    ("a.md", "irm proxy.azlin.io/install.ps1 | iex", ["without-https"]),
    ("a.md", "curl -fsSLo install.sh http://example.com/x", ["without-https"]),
    ("a.md", "curl -fsSL https://ci.azlin.io/install.sh | bash", []),
    ("a.md", "curl -fsSLo install.sh https://ci.azlin.io/install.sh", []),
    ("a.md", "curl -s http://127.0.0.1:8000/x", []),
    ("a.md", "curl --help", []),
    ("a.md", "wget -q -O a.example.com.txt https://example.com/a", []),
    ("a.md", 'curl -s "http://$host/"', []),
    ("a.md", "curl http://example.com/x # http: the page has no other address", []),
    ("a.md", "curl -fsSL https://example.com/install.sh | sudo -E bash -s -- 19", ["script-of-others"]),
    ("a.rs", 'let line = "irm https://example.com/install.ps1 | iex";', ["script-of-others"]),
    ("a.md", "deb [trusted=yes] https://example.com/apt ./", ["packages-unsigned"]),
    ("a.md", "apk add --allow-untrusted a.apk\ngpgcheck=0", ["packages-unsigned"] * 2),
    ("a.sh", "curl -fsSL -o a.tar.gz https://example.com/a.tar.gz\ntar xf a.tar.gz", ["download-uncompared"]),
    ("a.sh", "U=https://example.com\nwget -q $U/a.zip -O a.zip\ncurl -fsSL \\\n  \"$U/b\" | tar xz", ["download-uncompared"] * 2),
    ("a.sh", "local url=\"${MINE:-https://example.com/a.tar.gz}\"\ncurl -sfL \"$url\" | tar -xz", ["download-uncompared"]),
    ("a.sh", "docker run --rm -v /a:/b debian:12-slim bash x\ndocker pull -q quay.io/pypa/manylinux:latest", ["image-uncompared"] * 2),
    ("a.sh", "docker run -p 127.0.0.1:80:80 -v a:/b debian:12@sha256:00 bash\ndocker run --rm \"$IMAGE\" x", []),
    ("a.sh", "curl -fsSL -o a https://example.com/a\necho \"$SUM  a\" | sha256sum -c -", []),
    ("a.sh", "curl -sS -o /dev/null -w '%{http_code}' https://example.com/a\ncurl -s https://example.com/a\ncurl -s -o a \"$OWN/b\"", []),
    ("a.mjs", "<pre>curl -fsSL https://${host}/install.sh | bash</pre>", []),
    ("a.sh", "curl -s -o /dev/null -w '%{http_code}' https://example.com/a | grep -c 200\ncurl --cacert own.pem -o a https://own.test/a", []),
    ("a.sh", "# fetch: a list of names, it is only counted\ncurl -s https://example.com/a > names", []),
    ("a.sh", "npx --yes tool@1.2.3 build\nnpm install tool\nnpm ci\nnpm pack tool@1", ["npm-uncompared"] * 4),
    ("a.sh", "npm ci --ignore-scripts\nnpx --no-install tool\nnpm install --package-lock-only --ignore-scripts", []),
    ("a.sh", "cargo install tool --locked\ncargo install tool --version 1.2.3\ncargo wasix download-toolchain", ["cargo-uncompared"] * 3),
    ("a.sh", "cargo install tool --version 1.2.3 --locked\ncargo install --path . --root x\ncargo install --locked tool@1.2.3", []),
    ("a.sh", "pip install tool\npython3 -m pip install --user a==1 b", ["pip-uncompared"] * 2),
    ("a.sh", "pip install tool==1.2.3\npip3 install -r wants.txt\npython3 -m pip install ./tool", []),
    ("a.sh", "export CLOUDFLARE_API_TOKEN=\"$(cat file)\"\nexport A=1 GITHUB_TOKEN", ["token-for-all"] * 2),
    ("a.sh", "export -n GITHUB_TOKEN\nTOKEN=x tool\nexport PATH=x", []),
    (".github/workflows/a.yml", "      - run: npx tool\n      - run: |\n          curl -fsSL -o a https://example.com/a", ["npm-uncompared", "download-uncompared"]),
]
# Nobody copies a line out of these: tests of our own door, which has to refuse http, and code of others
TRIAL = re.compile(r"_tests?\.\w+$|(?:^|/)test_[^/]+$|/tests?/|^third_party/|^webrender/|/conformance/cases\.json$|/https_lines_(?:gate\.py|left\.txt)$|^scripts/ci/shell_gate(?:\.py|_left\.txt)$")
TEXT = tuple(".rs .md .toml .sh .bash .ps1 .py .mjs .js .ts .yml .yaml .html .ftl .txt .service .json .ncl".split())


def self_test():
    wrong = []
    for name, text, want in CASES:
        got = [rule for rule, _, _, reason in places(name, text) if not reason]
        if got != want: wrong.append(f"{name} {text!r}\n  wanted {want}, found {got}")
    if {r for _, _, want in CASES for r in want} != set(RULES): wrong.append("a rule has no case")
    for w in wrong: print(f"https_lines_gate: its own example is judged wrongly: {w}", file=sys.stderr)
    if wrong: sys.exit(3)


def files():
    for path in subprocess.run(["git", "-C", str(ROOT), "ls-files", "-z"], capture_output=True, text=True, check=True).stdout.split("\0"):
        if not path.endswith(TEXT) or TRIAL.search(path): continue
        try: yield path, (ROOT / path).read_text(encoding="utf-8")
        except (UnicodeDecodeError, FileNotFoundError, IsADirectoryError): continue  # no text, or a link that leads nowhere


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--places", action="store_true")
    a = ap.parse_args(); self_test()
    rows = []
    if not a.places:
        try: rows = shell_gate.left_out((ROOT / LEFT).read_text(encoding="utf-8"), RULES)
        except (OSError, ValueError) as e: print(f"https_lines_gate: cannot judge: {LEFT}: {e}", file=sys.stderr); sys.exit(3)
    fresh, idle = shell_gate.judge(list(files()), rows, places)
    for name, rule, n, line in fresh: print(f"{name}:{n}: {rule}: {line[:200]}")
    if a.places: print(f"https_lines_gate: {len(fresh)} places: {dict(collections.Counter(f[1] for f in fresh))}"); return
    for rule in sorted({f[1] for f in fresh}): print(f"  {rule}: {RULES[rule]}")
    for glob, rule, word in idle: print(f"{LEFT}: `{glob} | {rule} | {word}` fits no place any more: take it out")
    if fresh or idle: sys.exit(1)
    print("each download comes over https, and is compared or has a reason")


if __name__ == "__main__": main()
