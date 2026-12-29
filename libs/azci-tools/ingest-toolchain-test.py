#!/usr/bin/env python3
"""ingest-toolchain-test.py <work folder>: somebody exchanges the archive of the WASIX Rust compiler, under the same name and the same tag. No network.

What this compiler makes is measured, signed and given to every user of azci, so it may not start before its archive was compared. The whole of ingest.sh runs in
a copy of its folder with a row of each kind that needs the compiler. The archive lies at a file:// address; its rustc writes down that it was started, and so do
stand-ins for cargo, rustup and cargo-wasix, which could fetch a compiler by themselves. Proven for each kind of row:
  another archive than tools.json names: exit 2, both digests are printed, none of these programs was started, the archive is not unpacked;
  the named archive: its rustc is started, and nobody asked rustup or cargo for one.
Run: python3 -I libs/azci-tools/ingest-toolchain-test.py <work folder>"""
import hashlib, io, json, os, pathlib, shutil, subprocess, sys, tarfile

HERE = pathlib.Path(__file__).resolve().parent
work = pathlib.Path(sys.argv[1]).resolve()
work.mkdir(parents=True, exist_ok=True)
assert not any(work.iterdir()), "the work folder is not empty"
tools_dir = work / "repo" / "libs" / "azci-tools"
tools_dir.mkdir(parents=True)
for name in ("ingest.sh", "pins.sh", "fetch.sh", "engine_pin.py"):
    shutil.copy(HERE / name, tools_dir / name)
started = work / "started"


def program(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    path.chmod(0o755)
    return path


engine = program(work / "engine" / "wasmer", '#!/bin/bash\n[ "${1:-}" = "--version" ] && echo "wasmer 7.6.0"\n')
data = engine.read_bytes()
pin = {"size": len(data), "sha384": hashlib.sha384(data).hexdigest(), "store_version": "7.6.0-test"}
ENGINE = {"name": "wasmer", "version": "7.6.0", "get": "no", "engines": {k: pin for k in ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "aarch64-apple-darwin")}}
for name in ("cargo", "rustup", "cargo-wasix"):
    program(work / "bin" / name, f'#!/bin/bash\necho "{name} $*" >> "{started}"\n')
program(work / "bin" / "ld.lld", "#!/bin/bash\necho LLD\n")


def archive(note):
    """A toolchain archive as the publisher packs it: rust/bin/rustc, without an execute bit."""
    made, text = io.BytesIO(), f'#!/bin/bash\necho "rustc of the {note} archive" >> "{started}"\n'.encode()
    with tarfile.open(fileobj=made, mode="w:gz") as tar:
        info = tarfile.TarInfo("rust/bin/rustc")
        info.size, info.mode = len(text), 0o644
        tar.addfile(info, io.BytesIO(text))
    return made.getvalue()


good, other = archive("named"), archive("exchanged")
served = work / "rust-toolchain.tar.gz"
SHA = hashlib.sha256(good).hexdigest()
PINS = {f"{key}_{what}": value for key in ("linux_amd64", "linux_aarch64", "darwin_arm64") for what, value in (("url", served.as_uri()), ("sha256", SHA))}
KINDS = {"cargo": {"base": {"repo": "x", "ref": "v1", "commit": "0" * 40}, "cargo": {"args": [], "bin": "x"}},
         "crate": {"crate": "libs/x"}, "wasix_program": {"wasix_program": {"crate": "libs/x", "bin": "x"}}}


def ingest(kind, name):
    row = {"name": kind, "version": "1", "needed_by": "this test", "get": "build", "smoke": {"args": [], "expect": "x"}, **KINDS[kind]}
    (tools_dir / "tools.json").write_text(json.dumps({"wasmer": {"version": "7.6.0"}, "wasix_build": PINS, "tools": [ENGINE, row]}))
    out = work / name
    env = {"PATH": f"{work / 'bin'}:{os.environ['PATH']}", "HOME": str(work), "TMPDIR": str(work), "AZCI_OUT": str(out), "AZCI_WORK": str(work / "w"), "WASMER": str(engine),
           "AZCI_DOWNLOAD_PAUSE": "0"}
    r = subprocess.run(["bash", str(tools_dir / "ingest.sh"), kind], capture_output=True, text=True, env=env, cwd=work, timeout=300)
    ran = started.read_text().split("\n")[:-1] if started.exists() else []
    started.unlink(missing_ok=True)
    return r, out, ran


for kind in KINDS:
    served.write_bytes(other)
    r, out, ran = ingest(kind, f"{kind}-exchanged")
    said = r.stdout + r.stderr
    assert r.returncode == 2 and hashlib.sha256(other).hexdigest() in said and SHA in said, (kind, r.returncode, said)
    assert not ran, (kind, ran)
    assert not list(out.rglob("rustc")) and not (out / "ingest.json").exists(), kind
    served.write_bytes(good)
    r, out, ran = ingest(kind, f"{kind}-named")
    # there is no wasixcc in this tools.json, so the run ends after the compiler was started
    assert r.returncode == 2 and "no wasixcc pinned" in r.stderr, (kind, r.returncode, r.stdout + r.stderr)
    assert ran == ["rustc of the named archive"], (kind, ran)
    print(f"ok: {kind}: an exchanged archive ends the run before its compiler is unpacked or started")
print("ingest-toolchain-test: all passed")
