#!/usr/bin/env python3
"""The English of the site stays the English of the site, byte for byte.

The localisation adds markers to the English pages (`data-i18n*` attributes, a boot script, a
language switcher). It adds no word and takes none. This script compares two finished sites, the
one of the base commit and the one of the commit under test, after it has taken the markers
out of the second.

    l10n_identity.py compare <base-site> <head-site> <report>   exit 1 when a file differs
    l10n_identity.py same <site-a> <site-b> <report>            the two runs of the base: is the build deterministic?
    l10n_identity.py selftest

What the normaliser takes out of the head site, and nothing else:

  - the attributes `data-i18n`, `data-i18n-t`, `-attr`, `-args`, `-dc`, `-en`, `-areas`
  - the attribute `data-n` (the name of an anchor of a message)
  - the runtime, between `<!--i18n-->` and `<!--/i18n-->` (boot script, script tag, switcher)
  - a block of the runtime in a stylesheet or a script, between `/* i18n:begin */` and `/* i18n:end */`
  - a call `azT('key', 'English')` of a script, which is its English text
  - the files of the runtime: `i18n.js` and the folder `i18n/`

The folder `ui/release/` of a full build is not compared on either side: it holds what the machine built of the release, and
that depends on the steps that ran before in that checkout.
"""
import difflib
import os
import re
import sys

TEXT = {".html", ".css", ".js", ".json", ".xml", ".txt", ".svg", ".toml", ".md", ".webmanifest"}

ATTR = re.compile(r"""[ \t]*\bdata-(?:i18n(?:-[a-z]+)?|n)(?=[\s=>/])(?:=(?:"[^"]*"|'[^']*'))?""")
RUNTIME = re.compile(r"<!--i18n-->.*?<!--/i18n-->", re.S)
CSS_BLOCK = re.compile(r"\n?[ \t]*/\* i18n:begin \*/.*?/\* i18n:end \*/[ \t]*\n?", re.S)
# a script asks for a word with azT('key', 'English'): the English is what the page had
AZT = re.compile(r"""\bazT\('[a-z0-9-]+',\s*('(?:[^'\\\n]|\\.)*')\)""")
SKIP_HEAD = ("i18n.js", "i18n/")


def normalise(text, name=""):
    """The text of a head file without the markers."""
    text = RUNTIME.sub("", text)
    if name.endswith((".css", ".js", ".html")):
        text = CSS_BLOCK.sub("\n", text)
    if name.endswith((".js", ".html")):
        text = AZT.sub(r"\1", text)
    if name.endswith(".html"):
        # an attribute is the whole of ` data-i18n...="..."`, the space before it included
        text = ATTR.sub("", text)
    return text


def files_of(root):
    out = {}
    for base, _dirs, names in os.walk(root):
        for n in names:
            p = os.path.join(base, n)
            out[os.path.relpath(p, root).replace(os.sep, "/")] = p
    return out


def read(path):
    with open(path, "rb") as f:
        return f.read()


def first_difference(a, b):
    la, lb = a.splitlines(), b.splitlines()
    for i, (x, y) in enumerate(zip(la, lb), 1):
        if x != y:
            # a long line (a page is one line in places): show where it starts to differ
            at = next((k for k, (c, d) in enumerate(zip(x, y)) if c != d), min(len(x), len(y)))
            lo = max(0, at - 60)
            return f"line {i}, column {at}:\n    base: ...{x[lo:at + 100]!r}\n    head: ...{y[lo:at + 100]!r}"
    if len(la) != len(lb):
        return f"the base has {len(la)} lines, the head {len(lb)}"
    return "the lines are the same; the line ends or the last byte differ"


def is_runtime(name):
    return name == "i18n.js" or name.startswith("i18n/")


def is_release_output(name):
    """What the build machine made of the release (the packed bindings, the examples, the page that links them) depends on what
    was built before in that checkout, not on the words of the site."""
    return name.startswith("ui/release/")


def compare(base, head, report, normalise_head=True):
    """Compares the base with the head. With `normalise_head` the markers are taken out of both: a base that is a
    commit after the markers came in has them too, and the base then proves what the head added to it."""
    a, b = files_of(base), files_of(head)
    lines, wrong = [], 0
    runtime = sorted(n for n in set(a) | set(b) if is_runtime(n))
    a = {n: p for n, p in a.items() if not is_release_output(n)}
    b = {n: p for n, p in b.items() if not is_release_output(n)}
    if normalise_head:
        a = {n: p for n, p in a.items() if not is_runtime(n)}
        b = {n: p for n, p in b.items() if not is_runtime(n)}
    extra = sorted(n for n in b if n not in a)
    missing = sorted(n for n in a if n not in b)
    for n in missing:
        lines.append(f"MISSING in the head: {n}")
        wrong += 1
    for n in extra:
        lines.append(f"EXTRA in the head: {n}")
        wrong += 1
    same = changed = 0
    grown = []
    for n in sorted(set(a) & set(b)):
        ra, rb = read(a[n]), read(b[n])
        ext = os.path.splitext(n)[1]
        if ext in TEXT:
            try:
                ta, tb = ra.decode("utf-8"), rb.decode("utf-8")
            except UnicodeDecodeError:
                ta = tb = None
            if ta is not None:
                if normalise_head:
                    tb_norm = normalise(tb, n)
                    ta_norm = normalise(ta, n)
                else:
                    tb_norm = tb
                    ta_norm = ta
                if ta_norm == tb_norm:
                    same += 1
                    if n.endswith(".html") and len(rb) != len(ta_norm.encode("utf-8")):
                        grown.append((n, len(ta_norm.encode("utf-8")), len(rb)))
                    continue
                changed += 1
                wrong += 1
                lines.append(f"DIFFERS: {n}\n  {first_difference(ta_norm, tb_norm)}")
                continue
        if ra == rb:
            same += 1
        else:
            changed += 1
            wrong += 1
            lines.append(f"DIFFERS (binary): {n}: {len(ra)} bytes against {len(rb)}")
    total_a = sum(x for _, x, _ in grown)
    total_b = sum(y for _, _, y in grown)
    lines.append("")
    lines.append(f"files in the base: {len(a)}, in the head: {len(b)} (runtime files not counted: {len(runtime)})")
    lines.append(f"identical after the markers are taken out: {same}")
    lines.append(f"different: {changed}, missing: {len(missing)}, extra: {len(extra)}")
    if grown:
        pct = 100.0 * (total_b - total_a) / max(1, total_a)
        lines.append(f"pages with markers: {len(grown)}; {total_a} bytes became {total_b} ({pct:+.2f} %)")
        worst = sorted(grown, key=lambda g: g[2] / max(1, g[1]), reverse=True)[:5]
        for n, x, y in worst:
            lines.append(f"  largest growth: {n}: {x} -> {y} ({100.0 * (y - x) / max(1, x):+.2f} %)")
    lines.append("IDENTITY: " + ("OK" if wrong == 0 else f"FAILED, {wrong} file(s)"))
    text = "\n".join(lines) + "\n"
    with open(report, "w", encoding="utf-8") as f:
        f.write(text)
    print(text)
    return wrong == 0


def selftest():
    cases = [
        # the markers go and the English stays
        ('<a href="/x" data-i18n="k">Go</a>', '<a href="/x">Go</a>'),
        ('<p data-i18n="k" data-i18n-t="1">Hi</p>', "<p>Hi</p>"),
        ('<a data-i18n-attr="aria-label:k" aria-label="X">y</a>', '<a aria-label="X">y</a>'),
        ("""<b data-i18n-args='{"":{"n":"3"}}'>3</b>""", "<b>3</b>"),
        ('<a href="x" data-n="docs">d</a>', '<a href="x">d</a>'),
        ('<p data-i18n-dc="k" class="a">T</p>', '<p class="a">T</p>'),
        ("<div data-i18n-en>E</div>", "<div>E</div>"),
        ('<html lang="en" data-i18n-areas="shell,home">', '<html lang="en">'),
        ("<head><!--i18n--><script>1</script><!--/i18n--><title>T</title></head>", "<head><title>T</title></head>"),
        ("<footer><p>f</p><!--i18n--><nav>x\n</nav><!--/i18n--></footer>", "<footer><p>f</p></footer>"),
        ("a\n/* i18n:begin */\n.x{y:z}\n/* i18n:end */\nb", "a\nb"),
        ("<script>x = azT('shell-copied', 'Copied!');</script>", "<script>x = 'Copied!';</script>"),
        ("<script>\n/* i18n:begin */ function azT(k, d) { return d; } /* i18n:end */\nvar a;</script>", "<script>\nvar a;</script>"),
        # a name that only starts like a marker is English and stays
        ('<a data-index="1">x</a>', '<a data-index="1">x</a>'),
        ('<a data-nav="1">x</a>', '<a data-nav="1">x</a>'),
    ]
    wrong = []
    for i, (head, want) in enumerate(cases):
        name = "x.css" if head.startswith("a\n/*") else "x.html"
        got = normalise(head, name)
        if got != want:
            wrong.append(f"case {i}: {head!r}\n   got  {got!r}\n   want {want!r}")
    # a changed word is a difference
    import tempfile

    with tempfile.TemporaryDirectory() as d:
        for side, body in (("base", "<p>Download</p>"), ("head", '<p data-i18n="k">Download</p>')):
            os.makedirs(os.path.join(d, side))
            with open(os.path.join(d, side, "index.html"), "w") as f:
                f.write(body)
        if not compare(os.path.join(d, "base"), os.path.join(d, "head"), os.path.join(d, "r.txt")):
            wrong.append("a page with a marker is not identical")
        with open(os.path.join(d, "head", "index.html"), "w") as f:
            f.write('<p data-i18n="k">Downloads</p>')
        if compare(os.path.join(d, "base"), os.path.join(d, "head"), os.path.join(d, "r2.txt")):
            wrong.append("a changed word is not found")
        # a base that has markers already (a commit after the markers came in) is compared without them
        with open(os.path.join(d, "base", "index.html"), "w") as f:
            f.write('<p data-i18n="k">Download</p>')
        with open(os.path.join(d, "head", "index.html"), "w") as f:
            f.write('<p data-i18n="k" data-i18n-t="2">Download</p>')
        if not compare(os.path.join(d, "base"), os.path.join(d, "head"), os.path.join(d, "r3.txt")):
            wrong.append("a base with markers is not compared without them")
    if wrong:
        print("\n".join(wrong))
        return False
    print("selftest ok")
    return True


def main(argv):
    if len(argv) == 2 and argv[1] == "selftest":
        return 0 if selftest() else 1
    if len(argv) == 5 and argv[1] == "compare":
        return 0 if compare(argv[2], argv[3], argv[4]) else 1
    if len(argv) == 5 and argv[1] == "same":
        return 0 if compare(argv[2], argv[3], argv[4], normalise_head=False) else 1
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
