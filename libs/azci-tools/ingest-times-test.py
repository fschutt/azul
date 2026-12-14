#!/usr/bin/env python3
"""ingest-times-test.py <work folder>: fix_times of ingest.sh gives every file, folder and link of a tree the time that npm gives the files of a package.

The function is read from ingest.sh (the text between `def fix_times` and the next `def`) and run here, so the test covers the text that ingest.sh runs.
Why: a package file (.webc) keeps those times, and a folder that was just made has the time of now (run 49320621129).
The test follows no link. It lists with scandir and reads every time with lstat. Under relatime, Linux moves the time of access of a link that is followed
(run 49359031230, ubuntu-22.04) and of a folder that is listed.
Run: python3 -I libs/azci-tools/ingest-times-test.py <work folder>"""
import os, pathlib, re, stat, sys, time

HERE = pathlib.Path(__file__).resolve().parent
text = (HERE / "ingest.sh").read_text()
m = re.search(r"^NPM_TIME = (\d+).*?\n\n\n(def fix_times\(folder\):.*?)(?=\n\n\ndef )", text, re.S | re.M)
assert m, "ingest.sh has no fix_times"
env = {"os": os}
exec(f"NPM_TIME = {m.group(1)}\n\n" + m.group(2), env)
NPM_TIME = int(m.group(1))
assert NPM_TIME == 499162500, NPM_TIME

def entries_of(root):
    """The root and everything under it. A link is listed and never followed, whatever it points to."""
    found = [root]
    todo = [root]
    while todo:
        with os.scandir(todo.pop()) as it:
            for e in it:
                found.append(pathlib.Path(e.path))
                if e.is_dir(follow_symlinks=False):
                    todo.append(e.path)
    return found


work = pathlib.Path(sys.argv[1]).resolve()
work.mkdir(parents=True, exist_ok=True)
assert not any(work.iterdir()), "the work folder is not empty"
tree = work / "package"
(tree / "lib" / "rustlib" / "etc").mkdir(parents=True)
(tree / "bin").mkdir()
(tree / "bin" / "tool.wasm").write_bytes(b"\0asm")
(tree / "lib" / "rustlib" / "a.rlib").write_bytes(b"x")
os.symlink("tool.wasm", tree / "bin" / "link")
os.symlink("no-such-target", tree / "bin" / "dangling")
now = time.time()
os.utime(tree / "bin" / "tool.wasm", (now, now))
# an entry that already has the time stays; the others change
os.utime(tree / "lib", (NPM_TIME, NPM_TIME))
env["fix_times"](tree)
entries = entries_of(tree)
# The time of access moves when the entry is used: relatime on Linux moves it for a folder that is listed and for a link that is followed. So it is checked for
# regular files only. The time of modification is checked for every entry. A package does not hold the time of access: two builds three seconds apart are
# equal (run 49329375286).
wrong = [f"{p.relative_to(work)} mtime {os.lstat(p).st_mtime}" for p in entries if os.lstat(p).st_mtime != NPM_TIME]
wrong += [f"{p.relative_to(work)} atime {os.lstat(p).st_atime}" for p in entries if stat.S_ISREG(os.lstat(p).st_mode) and os.lstat(p).st_atime != NPM_TIME]
assert len(entries) == 9, [str(p) for p in entries]
assert not wrong, f"not the npm time ({NPM_TIME}): {wrong}"
assert (tree / "bin" / "tool.wasm").read_bytes() == b"\0asm", "the contents changed"
assert os.readlink(tree / "bin" / "dangling") == "no-such-target", "a link was followed or changed"
# two trees made a second apart are the same to the second
second = work / "second"
(second / "bin").mkdir(parents=True)
time.sleep(1.1)
(second / "bin" / "tool.wasm").write_bytes(b"\0asm")
env["fix_times"](second)
assert [os.lstat(p).st_mtime for p in (second, second / "bin", second / "bin" / "tool.wasm")] == [NPM_TIME] * 3
print("ingest-times-test: all passed")
