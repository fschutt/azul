#!/usr/bin/env python3
"""The address of a page of the site, when another page of the site names it.

    release_page.py --base https://azul.rs --page releases.html      the page forwards the reader: prints where to
    release_page.py --base https://azul.rs --link /ui/release/0.2.0/  prints the full address of a link

`https://azul.rs/releases` only forwards to the real list (`<meta http-equiv="refresh" content="0; url=/ui/releases">`). The checks after a release
download the list from there. A page is not our source: whoever can change it would choose what the checks download. So only an address of the same
site passes, over https and with a plain path (letters, digits, `/`, `.`, `_`, `-`). Any other one ends here with exit 1 and one sentence.

A page that forwards nowhere is the list itself: then `--page` prints `BASE/releases`.
"""
import argparse, html.parser, re, sys, urllib.parse


class Refused(Exception):
    pass


class Forward(html.parser.HTMLParser):
    """The address in `<meta http-equiv="refresh" content="0; url=...">`: the first one counts."""
    address = None

    def handle_starttag(self, tag, attrs):
        words = dict(attrs)
        if tag == "meta" and self.address is None and (words.get("http-equiv") or "").lower() == "refresh":
            found = re.match(r"\s*[\d.]*\s*[;,]\s*url\s*=\s*(.*?)\s*$", words.get("content") or "", re.I | re.S)
            self.address = found[1].strip("'\"") if found else None


def on_the_site(base, link):
    """The full address of `link`, which stands in a page of the site `base`."""
    site = urllib.parse.urlsplit(base)
    if site.scheme != "https" or not re.fullmatch(r"[a-z0-9.-]+", site.netloc) or site.path.strip("/") or site.query or site.fragment:
        raise Refused(f"the site has to be an address such as https://azul.rs, and it is {base!r}")
    here = f"https://{site.netloc}"
    path = link[len(here):] if link.startswith(here + "/") else link
    # `//other.example/x` begins with a slash too, and is another site
    if not re.fullmatch(r"/[A-Za-z0-9/._-]*", path) or "//" in path or ".." in path:
        raise Refused(f"a page of {here} names an address that is not a plain one on the same site: {link[:200]!r}")
    return here + path


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", required=True)
    what = ap.add_mutually_exclusive_group(required=True)
    what.add_argument("--page")
    what.add_argument("--link")
    a = ap.parse_args()
    link = a.link
    if link is None:
        forward = Forward()
        with open(a.page, encoding="utf-8", errors="replace") as page:
            forward.feed(page.read())
        link = forward.address or "/releases"
    try:
        print(on_the_site(a.base.rstrip("/"), link))
    except Refused as why:
        print(f"::error::{why}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
