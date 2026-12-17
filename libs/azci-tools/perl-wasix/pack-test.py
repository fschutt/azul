#!/usr/bin/env python3
"""pack-test.py <work folder>: pack.py gives the same archive twice, sorted, with owner 0, the fixed time and explicit modes, and leaves out what its text names.

Run: python3 -I libs/azci-tools/perl-wasix/pack-test.py <work folder>"""
import hashlib, os, pathlib, sys, tarfile

HERE = pathlib.Path(__file__).resolve().parent
env = {"__name__": "pack_under_test"}
exec((HERE / "pack.py").read_text(), env)
pack = env["pack"]

work = pathlib.Path(sys.argv[1])
assert not any(work.iterdir()), "the work folder must be empty"
tree = work / "tree"
for rel, data, mode in [
    ("bin/perl", b"\0asm" + bytes(2 << 20), 0o700), ("bin/perl5.44.0", b"\0asm" + bytes(2 << 20), 0o700), ("bin/perldoc", b"#!/usr/bin/perl\n", 0o755), ("lib/Foo.pm", b"package Foo;\n1;\n", 0o600),
    ("lib/Foo.pod", b"=head1 Foo\n", 0o644), ("lib/t/basic.t", b"ok 1\n", 0o644), ("lib/auto/.packlist", b"x\n", 0o644),
    ("lib/CORE/libperl.a", b"!<arch>\n", 0o644), ("man/man1/perl.1", b".TH perl\n", 0o644), ("lib/Pod/Text.pm", b"package Pod::Text;\n", 0o644),
]:
    p = tree / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(data)
    p.chmod(mode)
os.symlink("perl", tree / "bin" / "perl5")
(work / "cpanm").write_bytes(b"#!/usr/bin/env perl\nprint 1;\n")

outs = []
for i in range(2):
    os.utime(tree / "lib" / "Foo.pm", (1000 + i, 1000 + i))  # another time of the file on the second run
    out = work / f"a{i}.tar.gz"
    skipped, kept, size, digest = pack(tree, "perl", out, [f"{work / 'cpanm'}=bin/cpanm"])
    outs.append((out, skipped, kept, digest))
assert outs[0][3] == outs[1][3], "two packs of one tree differ"
assert hashlib.sha256(outs[0][0].read_bytes()).hexdigest() == outs[0][3]
assert outs[0][1] == 5, outs[0][1]  # Foo.pod, t, .packlist, libperl.a, man
with tarfile.open(outs[0][0]) as tar:
    members = tar.getmembers()
    names = [m.name for m in members]
    assert names == sorted(names), names
    got = {m.name: m for m in members}
    for m in members:
        assert (m.uid, m.gid, m.uname, m.gname, m.mtime) == (0, 0, "", "", 499162500), m.name
    assert got["perl/bin/perl"].mode == 0o755 and got["perl/bin/perldoc"].mode == 0o755 and got["perl/bin/cpanm"].mode == 0o755
    assert got["perl/lib/Foo.pm"].mode == 0o644 and got["perl/lib"].mode == 0o755
    assert got["perl/bin/perl5.44.0"].issym() and got["perl/bin/perl5.44.0"].linkname == "perl"
    assert got["perl/bin/perl5"].issym() and got["perl/bin/perl5"].linkname == "perl"
    for gone in ("perl/lib/Foo.pod", "perl/lib/t", "perl/lib/auto/.packlist", "perl/lib/CORE/libperl.a", "perl/man"):
        assert gone not in got, gone
    assert "perl/lib/Pod/Text.pm" in got
print("pack-test: ok")
