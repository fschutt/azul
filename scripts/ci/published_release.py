#!/usr/bin/env python3
"""Which release do the checks after a release look at? The published one, and it says so.

    published_release.py --base https://azul.rs --latest 0.2.0 [--version 0.3.0] [--api api.json]

`--latest` is the tag of the newest GitHub Release. `--version` asks for another one. The repository (`--api`) is ahead of the
published release from the day its version is raised until the release is out: then the checks run against the release, and one notice
says that the two differ. A version that the site does not serve ends here with one sentence, instead of one red job for each language.

Prints the version on stdout; notices and errors go to stderr. Exit 1: there is nothing to check.
"""
import argparse, json, sys, urllib.error, urllib.request


def served(base, version, timeout=30):
    """Does the site have the api.json of this release? The routes of every language are read from it."""
    url = f"{base.rstrip('/')}/ui/release/{version}/api.json"
    try:
        with urllib.request.urlopen(urllib.request.Request(url, method="HEAD"), timeout=timeout) as answer:
            return url, answer.status
    except urllib.error.HTTPError as error:
        return url, error.code
    except OSError as error:
        return url, str(error)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--base", required=True)
    ap.add_argument("--latest", default="")
    ap.add_argument("--version", default="")
    ap.add_argument("--api", default="api.json")
    a = ap.parse_args()
    say = lambda kind, text: print(f"::{kind}::{text}", file=sys.stderr)

    version = a.version or a.latest
    if not version:
        say("error", "there is no published release of azul: nothing to check")
        return 1
    url, status = served(a.base, version)
    if status != 200:
        say("error", f"azul {version} is not on the site ({url}: {status}): publish the release first, then run this check")
        return 1
    here = next(iter(json.load(open(a.api, encoding="utf-8"))))
    if here != version:
        say("notice", f"the repository is at azul {here}, the checks run against the release {version}: a line that only {here} has is not checked here")
    say("notice", f"checking the published release azul {version} on {a.base}")
    print(version)
    return 0


if __name__ == "__main__":
    sys.exit(main())
