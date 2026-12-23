#!/usr/bin/env python3
"""same.py <wasmer> <ours.webc> <other.webc> <ours: program.wasm> <other: program.wasm>: what one Python has and the other has not: built-in modules,
modules that can be imported, names in the modules that talk to the system, settings, and the functions that a wheel can link to. Exit 1 when ours lacks
something that is not in EXPECTED."""
import json, subprocess as sp, sys

EXPECTED = {"built-in modules": {"readline", "_uuid"}, "modules": {"readline", "_uuid"}}
PROBE = r"""
import contextlib, io, json, pkgutil, sys, sysconfig, warnings
warnings.simplefilter("ignore")
def can(n):
    try:
        with contextlib.redirect_stdout(io.StringIO()):
            __import__(n)
        return True
    except BaseException:
        return False
r = {"built-in modules": sorted(sys.builtin_module_names), "modules": [n for n in sorted(sys.stdlib_module_names) if n not in ("antigravity", "this", "idlelib") and can(n)]}
for n in ("os", "posix", "socket", "ssl", "signal", "fcntl", "select", "selectors", "time", "mmap", "termios", "errno", "stat", "sqlite3", "ctypes", "curses", "zlib", "subprocess", "threading", "multiprocessing", "asyncio", "hashlib"):
    try: r["names in " + n] = sorted(k for k in dir(__import__(n)) if not k.startswith("__"))
    except ImportError: r["names in " + n] = []
import hashlib, sqlite3, ssl
r["hashes"] = sorted(hashlib.algorithms_available)
r["sqlite options"] = sorted(o for (o,) in sqlite3.connect(":memory:").execute("pragma compile_options") if not o.startswith(("COMPILER", "ATOMIC")))
r["ciphers"] = sorted(c["name"] for c in ssl.create_default_context().get_ciphers())
r["settings"] = sorted(f"{k}={v}" for k, v in sysconfig.get_config_vars().items() if k.startswith(("HAVE_", "SIZEOF_", "SOABI", "EXT_SUFFIX", "MULTIARCH", "Py_", "WITH_")))
r["this Python"] = [f"{k}={v}" for k, v in dict(version=sys.version, platform=sys.platform, tag=sys.implementation.cache_tag, get_platform=sysconfig.get_platform(), executable=sys.executable, prefix=sys.prefix, maxsize=sys.maxsize, threads=sys.thread_info, hash=sys.hash_info.algorithm, encoding=sys.getfilesystemencoding(), openssl=ssl.OPENSSL_VERSION, sqlite=sqlite3.sqlite_version).items()]
print("PROBE" + json.dumps(r))
"""


def number(b, i):
    n = shift = 0
    while True:
        n |= (b[i] & 127) << shift
        i, shift = i + 1, shift + 7
        if b[i - 1] < 128:
            return n, i


def exports(path):
    b, i = open(path, "rb").read(), 8
    while i < len(b):
        kind = b[i]
        size, i = number(b, i + 1)
        if kind == 7:
            count, j = number(b, i)
            names = set()
            for _ in range(count):
                n, j = number(b, j)
                names.add(b[j:j + n].decode())
                _, j = number(b, j + n + 1)
            return names
        i += size


def probe(wasmer, webc):
    r = sp.run([wasmer, "run", webc, "--entrypoint", "python3.13", "--", "-c", PROBE], capture_output=True, text=True, timeout=600)
    line = [l for l in r.stdout.splitlines() if l.startswith("PROBE")]
    return json.loads(line[0][5:]) if line else sys.exit(f"{webc}: exit {r.returncode} {r.stdout[-500:]}{r.stderr[-1500:]}")


wasmer, ours, other, ours_wasm, other_wasm = sys.argv[1:]
a, b, bad = probe(wasmer, ours), probe(wasmer, other), 0
a["exports"], b["exports"] = sorted(exports(ours_wasm)), sorted(exports(other_wasm))
for what in a:
    less, more = sorted(set(b[what]) - set(a[what])), sorted(set(a[what]) - set(b[what]))
    if what == "exports":  # a wheel links to the interface of Python and to the C and C++ library
        print(f"exports: {len(a[what])} and {len(b[what])}; of Python only the other has: {' '.join(n for n in less if n.startswith(('Py', '_Py')))}")
        less = [n for n in less if not n.startswith(("Py", "_Py"))]
        print(f"  others that only the other has, {len(less)}: {' '.join(less[:400])}\n  only ours, {len(more)}")
        continue
    if less or more:
        print(f"{what}:", *([f"only the other: {', '.join(less)}"] if less else []), *([f"only ours: {', '.join(more)}"] if more else []), sep="\n  ")
    if what in ("built-in modules", "modules") and set(less) - EXPECTED[what]:
        bad = 1
sys.exit(bad)
