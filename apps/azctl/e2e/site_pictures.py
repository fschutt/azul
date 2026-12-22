#!/usr/bin/env python3
"""The pictures of AzCtl for the Storage Server page of the website, from the GUI E2E's screenshots.

    python3 apps/azctl/e2e/site_pictures.py --shots <folder of the E2E's PNG files> --out <folder>
        [--table apps/azctl/e2e/site_pictures.toml] [--scan-only]

The E2E (azctl_gui_e2e.py, the fake azctl behind every job) takes one PNG per page of a window of 1320 x 900 pixels
(`--out`; azctl-standalone.yml uploads them as the artifact `AzCtl-screens-<OS>-<arch>`). This script

  1. scans everything the fake shows (apps/azctl/fixtures/*.json and fake_azctl.py) for what must not be on a
     public page: an address outside the ranges reserved for documentation and private networks, a host name outside
     the allowed list, an e-mail address other than example.org, a long key-like string, a path of a real user.
     A finding stops the run (the fake is invented; this keeps it so);
  2. cuts each picture of the table out of its screenshot and writes it as lossy WebP;
  3. prints, for each picture, the file, its width, its height and its size in bytes, and writes them to
     pictures.json next to the files. The page's data (doc/storage_pages/storage_server.toml of the public repository)
     takes the width and the height from there. A picture is at most 120 000 bytes (the public repository's test).

It needs ImageMagick (`magick`) and `cwebp`. Nothing here is code of the public repository: only the PNG and WebP
files travel there.
"""
import argparse
import glob
import ipaddress
import json
import os
import re
import subprocess
import sys
import tempfile
import tomllib

HERE = os.path.dirname(os.path.abspath(__file__))
APP = os.path.dirname(HERE)
MAX_BYTES = 120_000

# Hosts the fake may name: our own product domain (the names under it are invented), documentation domains
# and the servers of well-known services a page compares against (a name in a price table, not a login).
HOSTS_ALLOWED = (
    "azlin.io", "example.com", "example.org", "example.net", "localhost",
    "w3.org", "apple.com", "google.com", "proton.me", "pcloud.com", "ziglang.org",
    "azlin-dns-failover.com", "azlin.cert-renew.dev", "envs.dev",
    # the Settings page names the trial environment's database (a Rust test reads it too); no picture of the
    # table shows that page, and every picture is looked at before it is committed
    "azlin-trial-ops.turso.io",
)
# The ranges of documentation (RFC 5737) and of private networks: nothing else is an address of a real machine.
NETS_ALLOWED = [ipaddress.ip_network(n) for n in (
    "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "127.0.0.0/8", "100.64.0.0/10",
    "192.0.2.0/24", "198.51.100.0/24", "203.0.113.0/24", "0.0.0.0/8",
)]
TLDS = "com|io|net|org|de|eu|dev|rs|app|cloud|me|co|ch|at|uk|fr|nl|info|xyz"


def scan(paths):
    """The findings in the files the fake shows: a list of "path: what"."""
    found = []
    for path in paths:
        try:
            text = open(path, encoding="utf-8", errors="replace").read()
        except OSError as e:
            found.append(f"{path}: cannot be read ({e})")
            continue
        for m in re.finditer(r"\b\d{1,3}(?:\.\d{1,3}){3}\b", text):
            try:
                ip = ipaddress.ip_address(m.group(0))
            except ValueError:
                continue
            if not any(ip in net for net in NETS_ALLOWED):
                found.append(f"{path}: the address {ip} is no documentation or private address")
        for m in re.finditer(rf"\b[a-z0-9][a-z0-9-]*(?:\.[a-z0-9-]+)*\.(?:{TLDS})\b", text, re.I):
            host = m.group(0).lower()
            if not any(host == h or host.endswith("." + h) for h in HOSTS_ALLOWED):
                found.append(f"{path}: the host {host} is not on the allowed list")
        for m in re.finditer(r"[\w.+-]+@([\w-]+\.[\w.-]+)", text):
            if not m.group(1).lower().endswith(("example.org", "example.com", "example.net")):
                found.append(f"{path}: the e-mail address {m.group(0)} is not an example address")
        for m in re.finditer(r"/Users/([A-Za-z0-9._-]+)/", text):
            if m.group(1) not in ("me", "user", "example", "op"):
                found.append(f"{path}: the path of the user {m.group(1)}")
        for m in re.finditer(r"/home/([A-Za-z0-9._-]+)/", text):
            if m.group(1) not in ("me", "user", "example", "runner", "op"):
                found.append(f"{path}: the path of the user {m.group(1)}")
        for m in re.finditer(r"(?<![A-Za-z0-9/_-])[A-Za-z0-9+/_-]{40,}={0,2}(?![A-Za-z0-9/_-])", text):
            s = m.group(0)
            # a key looks random: the invented ones repeat one or two characters or count up
            if len(set(s)) > 12 and not re.fullmatch(r"(?:[0-9a-f]{2})+", s) and "-" not in s and not s.startswith("data/"):
                found.append(f"{path}: a long string that may be a key ({s[:12]}...)")
    return found


def run(cmd):
    subprocess.run(cmd, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)


def size_of(png):
    out = subprocess.run(["magick", "identify", "-format", "%w %h", png], check=True, capture_output=True, text=True)
    w, h = out.stdout.split()
    return int(w), int(h)


def build(shots, out, table):
    os.makedirs(out, exist_ok=True)
    report = []
    with tempfile.TemporaryDirectory() as tmp:
        for pic in table["picture"]:
            src = os.path.join(shots, pic["shot"])
            if not os.path.isfile(src):
                sys.exit(f"site_pictures: no screenshot {pic['shot']} in {shots}")
            x, y, w, h = pic["crop"]
            cut = os.path.join(tmp, "cut.png")
            run(["magick", src, "-crop", f"{w}x{h}+{x}+{y}", "+repage", cut])
            width, height = size_of(cut)
            dest = os.path.join(out, pic["file"])
            quality = pic.get("quality", 80)
            while True:
                run(["cwebp", "-quiet", "-q", str(quality), "-m", "6", cut, "-o", dest])
                size = os.path.getsize(dest)
                if size <= MAX_BYTES or quality <= 40:
                    break
                quality -= 10
            if size > MAX_BYTES:
                sys.exit(f"site_pictures: {pic['file']} is {size} bytes, over {MAX_BYTES}")
            report.append({"file": pic["file"], "shot": pic["shot"], "width": width, "height": height,
                           "bytes": size, "quality": quality, "about": pic.get("about", "")})
    with open(os.path.join(out, "pictures.json"), "w", encoding="utf-8") as f:
        json.dump(report, f, indent=2)
        f.write("\n")
    return report


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--shots", help="the folder of the E2E's PNG files")
    ap.add_argument("--out", help="where the WebP files go")
    ap.add_argument("--table", default=os.path.join(HERE, "site_pictures.toml"))
    ap.add_argument("--scan-only", action="store_true", help="only scan the fake's files")
    args = ap.parse_args()
    files = sorted(glob.glob(os.path.join(APP, "fixtures", "*"))) + [os.path.join(HERE, "fake_azctl.py")]
    findings = scan(files)
    for f in findings:
        print("FINDING", f)
    print(f"scanned {len(files)} files, {len(findings)} findings")
    if findings:
        return 1
    if args.scan_only:
        return 0
    if not args.shots or not args.out:
        sys.exit("site_pictures: --shots and --out are needed (or --scan-only)")
    with open(args.table, "rb") as f:
        table = tomllib.load(f)
    report = build(args.shots, args.out, table)
    total = 0
    for r in report:
        total += r["bytes"]
        print(f"{r['file']:28} {r['width']:5} x {r['height']:<5} {r['bytes']:7} bytes  {r['about']}")
    print(f"{len(report)} pictures, {total} bytes")
    return 0


if __name__ == "__main__":
    sys.exit(main())
