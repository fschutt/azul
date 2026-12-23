#!/usr/bin/env python3
"""Checks every link of the finished website.

    python3 scripts/check_site_links.py SITE                  links inside the site: red (exit 1) when one is dead
    python3 scripts/check_site_links.py SITE --outside FILE   also writes the addresses outside the site, one per line
    python3 scripts/check_site_links.py SITE --ask            also asks each outside address once and lists what did not answer

SITE is the folder that is published (`doc/target/deploy` after `azul-doc deploy`, `website` in the deploy job).

WHAT COUNTS AS A LINK
  - href, src, srcset, poster, action, data-src, data-src-<language>, data-href, data-lang-href of every page, and the pictures of a style (`url(...)`)
  - the address of a page for search engines and chats (canonical, og:url, og:image, twitter:image) and the target of a forward
  - the addresses in sitemap.xml, robots.txt, the feed of the blog and the lists of the search
  - an address of the site that stands as text in a page (a command to copy)

WHAT IS CHECKED
  - the file exists, under the rules of the host: `/a` is `a`, `a.html` or `a/index.html`
  - the part after `#` is an id or a name on that page
  - a link to a host below azlin.io goes to one that doc/site_hosts.toml lists as answering

An outside address is never a reason for red: another host can be slow today. `--ask` lists what did not answer, a person decides.
The downloads of our own releases are not asked: scripts/prune_dead_release_links.py holds them against the list of the release.

The files of a release and the package registries come from other jobs (`[files]` of doc/site_hosts.toml). A build of the pages alone
passes `--pages-only`, and the job that has all the files does not.
"""

import argparse
import ast
import concurrent.futures
import json
import pathlib
import re
import sys
import urllib.error
import urllib.parse
import urllib.request
from collections import defaultdict
from html.parser import HTMLParser

HERE = pathlib.Path(__file__).resolve().parent
CONFIG = HERE.parent / "doc" / "site_hosts.toml"

LINK_ATTRS = {"href", "src", "poster", "action", "formaction", "xlink:href", "data-src", "data-href"}
META_LINKS = {"og:url", "og:image", "twitter:image"}
# a link with one of these is no address of a page or a file
NO_ADDRESS = ("mailto:", "tel:", "data:", "javascript:", "blob:", "about:", "sms:")
CSS_URL = re.compile(r"""url\(\s*(?:"([^"]*)"|'([^']*)'|([^)"']*))\s*\)""")
TEXT_URL = re.compile(r"""https?://[^\s<>"'`\\)\]},;|“”„‚‘’«»]+""")
# where the part begins that the reader of a command fills in: `$arch`, `{version}`, `...`
FILLED_IN = re.compile(r"\$|\{|\*|%s|\.\.\.|…")
REFRESH = re.compile(r"url\s*=\s*['\"]?([^'\">]+)", re.I)
OWN_DOWNLOADS = "https://github.com/fschutt/azul/releases/download/"
# the longest page that is read: a page above it is no page
PAGE_MAX = 64 * 1024 * 1024


class Page(HTMLParser):
    """The links, the ids and the text addresses of one page."""

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.links = []  # (kind, address, line)
        self.ids = set()
        self.base = None
        self.style = False
        self.script = False

    def add(self, kind, address):
        if address is not None:
            self.links.append((kind, address.strip(), self.getpos()[0]))

    def handle_starttag(self, tag, attrs):
        named = {name: value for name, value in attrs if value is not None}
        if tag == "base" and "href" in named:
            self.base = named["href"]
        for name in ("id", "name"):
            if name in named and (name == "id" or tag == "a"):
                self.ids.add(named[name])
        if tag == "link" and "preconnect" in named.get("rel", "") or tag == "link" and "dns-prefetch" in named.get("rel", ""):
            return
        for name, value in named.items():
            if name in LINK_ATTRS or name.startswith("data-src-") or (tag, name) == ("object", "data"):
                self.add(f"{tag} {name}", value)
            elif name in ("srcset", "imagesrcset"):
                for part in value.split(","):
                    if part.strip():
                        self.add(f"{tag} {name}", part.split()[0])
            elif name == "style":
                self.css(value)
        if tag == "a" and "data-lang-href" in named and "href" in named:
            # the page is also at /de/...: the script leads a reader of German there
            for language in named["data-lang-href"].split(","):
                self.add("a data-lang-href", f"/{language.strip()}{named['href']}")
        if tag == "meta":
            what = named.get("property") or named.get("name")
            if what in META_LINKS:
                self.add(f"meta {what}", named.get("content"))
            if named.get("http-equiv", "").lower() == "refresh":
                found = REFRESH.search(named.get("content", ""))
                if found:
                    self.add("forward", found.group(1))
        self.style = tag == "style"
        self.script = tag == "script"

    def handle_endtag(self, tag):
        if tag == "style":
            self.style = False
        if tag == "script":
            self.script = False

    def css(self, text):
        for found in CSS_URL.finditer(text):
            self.add("style", next((g for g in found.groups() if g is not None), ""))

    def handle_data(self, data):
        if self.style:
            self.css(data)
        elif not self.script and "http" in data:
            for found in TEXT_URL.finditer(data):
                address = found.group(0)
                cut = FILLED_IN.search(address.partition("#")[0])
                # a command that goes on with a part to fill in is held against the folder before it
                self.add("text", address[: cut.start()].rpartition("/")[0] + "/" if cut else address.rstrip(".:!?*'"))


class Site:
    """The files of the site and the ids of its pages."""

    def __init__(self, root, address):
        self.root = pathlib.Path(root)
        self.address = address.rstrip("/")
        self.host = urllib.parse.urlsplit(self.address).netloc
        self.files = {"/" + p.relative_to(self.root).as_posix() for p in self.root.rglob("*") if p.is_file()}
        self.pages = {}
        for path in sorted(f for f in self.files if f.endswith((".html", ".htm"))):
            self.pages[path] = self.read(path)

    def read(self, path):
        page = Page()
        with open(self.root / path.lstrip("/"), encoding="utf-8", errors="replace") as file:
            page.feed(file.read(PAGE_MAX))
        page.close()
        return page

    def file_of(self, path):
        """The file the host answers with for the path, or None."""
        path = re.sub(r"/{2,}", "/", path) or "/"
        if path.endswith("/"):
            found = path + "index.html"
            return found if found in self.files else None
        for candidate in (path, path + ".html", path + "/index.html"):
            if candidate in self.files:
                return candidate
        return None

    def forward_of(self, file):
        """The page a stub forwards to, so that an anchor is looked up where the reader arrives."""
        seen = set()
        while file in self.pages and file not in seen:
            seen.add(file)
            target = next((a for kind, a, _ in self.pages[file].links if kind == "forward"), None)
            if target is None:
                return file
            target = urllib.parse.urlsplit(urllib.parse.urljoin(self.url_of(file), target))
            if target.netloc != self.host:
                return None
            file = self.file_of(urllib.parse.unquote(target.path))
        return file

    def url_of(self, file):
        """The address of a file. A page is read at its clean address: `a.html` and `a/index.html` are both `/a`, so a relative link
        of a page has to work from the file's own place, and that is what is used here."""
        return self.address + urllib.parse.quote(file)


class Hosts:
    """What doc/site_hosts.toml says."""

    def __init__(self, config):
        own, outside = config.get("own", {}), config.get("outside", {})
        self.domains = own.get("domains", [])
        self.up = set(own.get("up", []))
        self.own_examples = tuple(own.get("examples", []))
        self.examples = outside.get("examples", [])
        self.not_asked = outside.get("not_asked", [])
        self.other_jobs = tuple(config.get("files", {}).get("from_other_jobs", []))

    @staticmethod
    def matches(entry, host, path):
        """True when an entry (`example.org`, or `github.com/me/` with the start of a path) names the address."""
        name, slash, start = entry.partition("/")
        return (host == name or host.endswith("." + name)) and path.startswith(slash + start)

    def is_example(self, address, host, path):
        # a name without a dot (`HOST`) is a word to fill in
        return address.startswith(self.own_examples) or "." not in host or any(self.matches(e, host, path) for e in self.examples)

    def is_silent(self, host):
        return any(host == d or host.endswith("." + d) for d in self.domains) and host not in self.up

    def is_asked(self, address, host, path):
        return not address.startswith(OWN_DOWNLOADS) and not any(self.matches(e, host, path) for e in self.not_asked)


def problem_of(site, address, kind):
    """Why an address of the site is dead, or None."""
    parts = urllib.parse.urlsplit(address)
    path = urllib.parse.unquote(parts.path) or "/"
    file = site.file_of(path)
    if file is None:
        # a command names a folder (`--index-url https://.../ui/azul/`), and no page has to stand there
        folder = path.rstrip("/") + "/"
        if kind == "text" and any(f.startswith(folder) for f in site.files):
            return None
        return "no such file"
    fragment = urllib.parse.unquote(parts.fragment)
    if not fragment or fragment == "top" or fragment.startswith(":~:"):
        return None
    fragment = fragment.split(":~:")[0]
    target = site.forward_of(file)
    if target in site.pages and fragment not in site.pages[target].ids:
        return f"no `#{fragment}` on that page"
    return None


def joined(here, address):
    """The address as a browser reaches it from `here`; one that is none stays as it is written, and `check` says so."""
    try:
        return urllib.parse.urljoin(here, address)
    except ValueError:
        return address


def links_of(site):
    """Every link of the site as (file, line, kind, absolute address, address as written)."""
    for file, page in site.pages.items():
        here = urllib.parse.urljoin(site.url_of(file), page.base) if page.base else site.url_of(file)
        for kind, address, line in page.links:
            if address.lower().startswith(NO_ADDRESS):
                continue
            yield file, line, kind, joined(here, address), address
    for file in sorted(site.files):
        text_kind = None
        if file.endswith(".css"):
            text_kind = "style"
        elif file in ("/sitemap.xml", "/robots.txt") or file.endswith("/feed.xml"):
            text_kind = "sitemap"
        elif file.endswith("search.json"):
            text_kind = "search"
        if text_kind is None:
            continue
        text = (site.root / file.lstrip("/")).read_text(encoding="utf-8", errors="replace")
        here = site.url_of(file)
        if text_kind == "style":
            for found in CSS_URL.finditer(text):
                address = next((g for g in found.groups() if g is not None), "").strip()
                if address and not address.lower().startswith(NO_ADDRESS) and not address.startswith("#"):
                    yield file, text.count("\n", 0, found.start()) + 1, "style", joined(here, address), address
        elif text_kind == "sitemap":
            for found in TEXT_URL.finditer(text):
                if "sitemaps.org" not in found.group(0) and "www.w3.org" not in found.group(0):
                    yield file, text.count("\n", 0, found.start()) + 1, "sitemap", found.group(0), found.group(0)
        else:
            for address in addresses_in(json.loads(text)):
                yield file, 1, "search", joined(here, address), address


def addresses_in(value):
    """The addresses anywhere in a list of the search: the values of `url` and `href`, and of `a` where it is a path
    of the site (search.rs, site_map.rs: in the list of the API it is an anchor that the script completes)."""
    if isinstance(value, dict):
        for key, inner in value.items():
            if isinstance(inner, str) and (key in ("url", "href") or key == "a" and inner.startswith("/")):
                yield inner
            else:
                yield from addresses_in(inner)
    elif isinstance(value, list):
        for inner in value:
            yield from addresses_in(inner)


def load_config(path=CONFIG):
    """The sections of doc/site_hosts.toml with their lists of texts. The Python of the machine that builds the site is 3.10 and reads
    no TOML, so the three forms that the file has are read here: `[section]`, `key = [texts]` over one or more lines, `key = true`."""
    sections, section, rest = {}, None, []
    for line in pathlib.Path(path).read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if not rest and line.startswith("["):
            section = sections.setdefault(line.strip("[]"), {})
            continue
        rest.append(line)
        key, _, value = " ".join(rest).partition("=")
        value = value.strip()
        if value.startswith("[") and not value.endswith("]"):
            continue
        section[key.strip()] = {"true": True, "false": False}[value] if value in ("true", "false") else ast.literal_eval(value)
        rest = []
    if rest:
        raise ValueError(f"{path}: the list {rest[0]!r} has no end")
    return sections


def check(site, hosts, pages_only=False):
    """The dead links as {(address as reached, reason): [file:line (kind)]} and the outside addresses as {address: places}."""
    dead = defaultdict(list)
    outside = defaultdict(list)
    for file, line, kind, address, _ in links_of(site):
        place = f"{file}:{line} ({kind})"
        try:
            parts = urllib.parse.urlsplit(address)
            host = (parts.hostname or "").lower()
        except ValueError:
            # a text may show the form of an address; a link has to be one
            if kind != "text":
                dead[(address, "no valid address")].append(place)
            continue
        if parts.scheme not in ("http", "https"):
            dead[(address, f"`{parts.scheme}` is no kind of address that a page links")].append(place)
            continue
        if parts.netloc.lower().removesuffix(":443") == site.host:
            if pages_only and parts.path.startswith(hosts.other_jobs):
                continue
            reason = problem_of(site, address, kind)
            if reason:
                dead[(address, reason)].append(place)
        elif hosts.is_example(address, host, parts.path):
            continue
        elif hosts.is_silent(host):
            dead[(address, f"{host} does not answer (doc/site_hosts.toml)")].append(place)
        else:
            outside[urllib.parse.urldefrag(address).url].append(place)
    return dead, outside


def ask(address, timeout=25):
    """One ordinary request. The answer as a short word: `200`, `404`, `no answer: ...`."""
    request = urllib.request.Request(address, headers={"User-Agent": "Mozilla/5.0 (compatible; link check)", "Accept": "text/html,*/*;q=0.8", "Range": "bytes=0-0"})
    try:
        with urllib.request.urlopen(request, timeout=timeout) as answer:
            final = answer.geturl()
            code = "200" if answer.status in (200, 206) else str(answer.status)
            return code if urllib.parse.urldefrag(final).url == address else f"{code}, at {final}"
    except urllib.error.HTTPError as error:
        return "200" if error.code == 416 else str(error.code)
    except (OSError, ValueError) as error:
        return f"no answer: {getattr(error, 'reason', error)}"


def ask_all(addresses):
    """Asks each address once, and one host never twice at the same time."""
    by_host = defaultdict(list)
    for address in addresses:
        by_host[urllib.parse.urlsplit(address).netloc].append(address)

    def one_host(group):
        return [(address, ask(address)) for address in group]

    with concurrent.futures.ThreadPoolExecutor(max_workers=6) as pool:
        return sorted(answer for group in pool.map(one_host, by_host.values()) for answer in group)


def main(argv=None):
    parser = argparse.ArgumentParser(description="Checks every link of the finished website.")
    parser.add_argument("site", type=pathlib.Path)
    parser.add_argument("--address", default="https://azul.rs", help="where the site is published")
    parser.add_argument("--pages-only", action="store_true", help="the files of the release and the package registries are not there")
    parser.add_argument("--outside", type=pathlib.Path, metavar="FILE", help="write the outside addresses and a page of each to FILE")
    parser.add_argument("--ask", action="store_true", help="ask each outside address once")
    args = parser.parse_args(argv)
    if not (args.site / "index.html").is_file():
        print(f"{args.site} has no index.html: this is not a built site", file=sys.stderr)
        return 2
    site = Site(args.site, args.address)
    hosts = Hosts(load_config())
    dead, outside = check(site, hosts, args.pages_only)
    if args.outside:
        args.outside.write_text("".join(f"{a}\t{len(p)}\t{p[0]}\n" for a, p in sorted(outside.items())), encoding="utf-8")
    if args.ask:
        asked = [a for a in outside if hosts.is_asked(a, (urllib.parse.urlsplit(a).hostname or "").lower(), urllib.parse.urlsplit(a).path)]
        for address, answer in ask_all(asked):
            if answer != "200":
                print(f"outside: {answer}: {address}\n    {outside[address][0]}, {len(outside[address])} time(s)")
    for (address, reason), places in sorted(dead.items()):
        more = f" and {len(places) - 3} more" if len(places) > 3 else ""
        print(f"dead: {address}: {reason}\n    {', '.join(places[:3])}{more}")
    print(f"{len(site.pages)} pages, {len(outside)} outside addresses, {len(dead)} dead")
    return 1 if dead else 0


if __name__ == "__main__":
    sys.exit(main())
