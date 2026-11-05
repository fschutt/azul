#!/usr/bin/env python3
"""wrangler_deploy_config.py - a Worker's wrangler.toml without its `[build]` table (REVIEW28 T2-9).

    python3 scripts/wrangler_deploy_config.py azworker/token/wrangler.toml > azworker/token/wrangler.deploy.toml

`wrangler deploy` runs the `[build] command` of its config first - for the Workers `cargo install worker-build
... && worker-build --release` - with the deploy token in its environment, so the build scripts and proc
macros of every crate in the Workers' lock ran with a token that can deploy any code to the token server. The
release workflow builds the Workers in a step that has no secret and deploys with this file instead, where
`wrangler` builds nothing. Everything else in the file (the routes, the vars, the rate limits, every
`[env.*]`) is kept; the script refuses to write a file that differs from the original in anything but `build`.
Python 3.11 (tomllib).
"""
import re
import sys
import tomllib


def strip_build(text: str) -> str:
    """`text` without its [build] table (its comment lines included, up to the next table header)."""
    kept = re.sub(r"(?ms)^\[build\]\n.*?(?=^\[|\Z)", "", text)
    before = tomllib.loads(text)
    before.pop("build", None)
    if before != tomllib.loads(kept):
        raise SystemExit("stripping [build] changed something else in the file: refused")
    return kept


def main(argv: list[str]) -> int:
    if len(argv) != 2:
        print(__doc__.strip().split("\n")[0], file=sys.stderr)
        return 2
    with open(argv[1], encoding="utf-8") as f:
        sys.stdout.write(strip_build(f.read()))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
