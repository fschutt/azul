#!/usr/bin/env python3
"""release_upload.py: put the files of a directory on a GitHub release so that no asset is missing, stale or half uploaded at any moment.

    release_upload.py --repo owner/name --tag 0.2.0 --dir release-assets [--skip release-assets.json]

`gh release upload --clobber` replaces an asset by deleting it and uploading the new file after it. Between the two the download link of
the asset is a 404, for as long as the upload takes (a binary of 20 to 90 MB, 200 times in a row). When an upload fails in the middle
(the network, a secondary rate limit) the asset the release had is already gone and the new one is not there, and an interrupted upload
can leave an asset in the state "starter" that blocks the name.

This script never touches a good asset before its replacement is on the release:

  1. It lists the release. A file whose asset is there with the same size and the same sha256 is left alone (so the run can be repeated:
     only what is missing is uploaded again). A half uploaded asset (state other than "uploaded") is deleted.
  2. Every other file is uploaded as `<name>.upload`, in batches, with retries. Nothing of the release changes for a reader: the old
     `<name>` is still the one that is linked. When a file cannot be uploaded in the end, the script stops HERE with the old assets intact.
  3. Only when every file is there, one asset after the other: delete the old `<name>` (if there is one), rename `<name>.upload` to
     `<name>`. The gap of one asset is two API calls long. A run that dies in this step is finished by running it again: the staged asset
     is found, its size is right, it is renamed.
  4. It lists the release again and checks that every file is there, as `uploaded`, with its size and its sha256, and that no
     `.upload` is left.

The exit status is 0 only when step 4 is clean. The standard library and `gh` only."""
import argparse
import hashlib
import json
import pathlib
import subprocess
import sys
import time

SUFFIX = ".upload"


class Gh:
    """The few calls of the `gh` command line this script makes. The tests put a stand-in with the same methods in its place."""

    def __init__(self, repo):
        self.repo = repo

    def run(self, *args):
        done = subprocess.run(["gh", *args], capture_output=True, text=True)
        if done.returncode != 0:
            raise RuntimeError(f"gh {' '.join(args[:3])} failed: {(done.stderr or done.stdout).strip()[:300]}")
        return done.stdout

    def release_id(self, tag):
        return int(self.run("api", f"repos/{self.repo}/releases/tags/{tag}", "--jq", ".id").strip())

    def assets(self, release_id):
        out = self.run("api", "--paginate", f"repos/{self.repo}/releases/{release_id}/assets?per_page=100", "--jq", ".[] | @json")
        return [json.loads(line) for line in out.splitlines() if line.strip()]

    def upload(self, tag, paths):
        self.run("release", "upload", tag, *[str(p) for p in paths], "--repo", self.repo)

    def delete(self, asset_id):
        self.run("api", "-X", "DELETE", f"repos/{self.repo}/releases/assets/{asset_id}")

    def rename(self, asset_id, name):
        self.run("api", "-X", "PATCH", f"repos/{self.repo}/releases/assets/{asset_id}", "-f", f"name={name}")


def sha256_of(path):
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def same_file(asset, size, digest):
    """Whether the release's `asset` is the file of `size` and `digest`: uploaded, the same size, and the same sha256 (a release that does
    not report one is not trusted: the file is uploaded again)."""
    if asset.get("state") != "uploaded" or asset.get("size") != size:
        return False
    return str(asset.get("digest") or "") == "sha256:" + digest


def stage(files, staging):
    """`<name>.upload` for every name of `files`: a hard link to the file (no second copy on the disk), a copy where that cannot be."""
    import os
    import shutil
    staging = pathlib.Path(staging)
    staging.mkdir(parents=True, exist_ok=True)
    staged = {}
    for name, path in files.items():
        dst = staging / (name + SUFFIX)
        if dst.exists():
            dst.unlink()
        try:
            os.link(path, dst)
        except OSError:
            shutil.copy2(path, dst)
        staged[name] = dst
    return staged


def publish(gh, tag, files, staging, retries=3, batch=10, pause=None, log=print):
    """`files`: {asset name: path}. -> {"replaced": [...], "new": [...], "unchanged": [...]}. Raises RuntimeError when the release is not as
    the files say after all steps (the old assets are untouched when the failure is in step 2)."""
    pause = pause or time.sleep
    release = gh.release_id(tag)
    digests = {name: (path.stat().st_size, sha256_of(path)) for name, path in files.items()}
    staged_files = stage(files, staging)

    def classify():
        by_name = {a["name"]: a for a in gh.assets(release)}
        unchanged, ready, todo = [], [], []
        for name in files:
            size, digest = digests[name]
            current, staged = by_name.get(name), by_name.get(name + SUFFIX)
            if current is not None and same_file(current, size, digest):
                unchanged.append(name)
                if staged is not None:
                    gh.delete(staged["id"])
            elif staged is not None and staged.get("state") == "uploaded" and staged.get("size") == size:
                ready.append(name)
            else:
                if staged is not None:       # half uploaded, or another size: not ours
                    gh.delete(staged["id"])
                if current is not None and current.get("state") != "uploaded":
                    gh.delete(current["id"])     # an interrupted upload holds the name and is no asset anybody can download
                todo.append(name)
        return by_name, unchanged, ready, todo

    # step 1 and 2: everything that is not on the release yet is uploaded under its staging name
    for attempt in range(1, retries + 1):
        _, unchanged, ready, todo = classify()
        if not todo:
            break
        log(f"release_upload: attempt {attempt}: {len(todo)} to upload, {len(ready)} staged already, {len(unchanged)} unchanged")
        for i in range(0, len(todo), batch):
            names = todo[i:i + batch]
            try:
                gh.upload(tag, [staged_files[n] for n in names])
            except RuntimeError as err:
                log(f"release_upload: a batch of {len(names)} failed: {err}")
                pause(5 * attempt)
    by_name, unchanged, ready, todo = classify()
    if todo:
        raise RuntimeError(f"{len(todo)} files could not be uploaded after {retries} attempts ({', '.join(todo[:5])}"
                           f"{' ...' if len(todo) > 5 else ''}); no asset of the release was changed")

    # step 3: the swap, one asset at a time
    replaced, new = [], []
    for name in ready:
        by_name = {a["name"]: a for a in gh.assets(release)}
        staged, current = by_name.get(name + SUFFIX), by_name.get(name)
        if staged is None:       # renamed by an earlier run of this very step
            continue
        if current is not None:
            gh.delete(current["id"])
            replaced.append(name)
        else:
            new.append(name)
        for attempt in range(1, retries + 1):
            try:
                gh.rename(staged["id"], name)
                break
            except RuntimeError as err:
                log(f"release_upload: renaming {name}{SUFFIX} failed ({attempt}/{retries}): {err}")
                if attempt == retries:
                    raise
                pause(2 * attempt)

    # step 4: the release is what the files say
    final = {a["name"]: a for a in gh.assets(release)}
    wrong = []
    for name in files:
        size, digest = digests[name]
        a = final.get(name)
        if a is None or a.get("state") != "uploaded" or a.get("size") != size:
            wrong.append(f"{name}: " + ("missing" if a is None else f"state {a.get('state')}, size {a.get('size')} (the file has {size})"))
        elif a.get("digest") and a["digest"] != "sha256:" + digest:
            wrong.append(f"{name}: the release's sha256 is not the file's")
        if name + SUFFIX in final:
            wrong.append(f"{name}{SUFFIX}: left on the release")
    if wrong:
        raise RuntimeError("the release is not as the files say: " + "; ".join(wrong[:8]) + (" ..." if len(wrong) > 8 else ""))
    return {"replaced": sorted(replaced), "new": sorted(new), "unchanged": sorted(unchanged)}


def main(argv=None, gh=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--repo", required=True)
    ap.add_argument("--tag", required=True)
    ap.add_argument("--dir", required=True)
    ap.add_argument("--skip", action="append", default=[], help="a file name of --dir that is not an asset (release-assets.json)")
    ap.add_argument("--staging", default=None, help="where the `<name>.upload` links are made (default: <dir>/../release-staging)")
    args = ap.parse_args(argv)
    root = pathlib.Path(args.dir)
    files = {p.name: p for p in sorted(root.iterdir()) if p.is_file() and p.name not in args.skip and not p.name.endswith(SUFFIX)}
    if not files:
        print(f"release_upload: {root} holds no file to upload", file=sys.stderr)
        return 1
    staging = pathlib.Path(args.staging) if args.staging else root.resolve().parent / "release-staging"
    try:
        done = publish(gh or Gh(args.repo), args.tag, files, staging)
    except RuntimeError as err:
        print(f"release_upload: {err}", file=sys.stderr)
        return 1
    print(f"release_upload: {len(files)} assets on {args.tag}: {len(done['new'])} new, {len(done['replaced'])} replaced, "
          f"{len(done['unchanged'])} unchanged (same size and sha256)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
