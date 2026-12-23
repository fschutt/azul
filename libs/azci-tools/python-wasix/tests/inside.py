"""The proofs of the row python that run in the guest: inside.py GROUP... prints one line for each, `ok NAME` or `BAD NAME: why`.
The folder of this file is the current one and can be written to. tests/run.py starts it."""
import os, sys, signal, subprocess as sp, threading, time

GROUPS, BAD = {}, []


def group(function):
    GROUPS[function.__name__] = function
    return function


def check(name, got, want=True):
    if got == want:
        print("ok", name, flush=True)
    else:
        BAD.append(name)
        print(f"BAD {name}: got {got!r}, wanted {want!r}", flush=True)


def raises(name, error, function, *args, **more):
    try:
        got = function(*args, **more)
    except error as e:
        print("ok", name, flush=True)
        return e
    except BaseException as e:
        check(name, f"{type(e).__name__}: {e}", error.__name__)
    else:
        check(name, f"no error but {got!r}", error.__name__)


def child(code, *args, **more):
    more.setdefault("capture_output", True)
    more.setdefault("text", True)
    more.setdefault("timeout", 120)
    return sp.run([sys.executable, "-c", code, *args], **more)


@group
def children():
    r = child("import sys; d = sys.stdin.read(); print(d.upper()); print('to stderr', file=sys.stderr); sys.exit(7)", input="text")
    check("pipes and exit code", (r.stdout, r.stderr, r.returncode), ("TEXT\n", "to stderr\n", 7))
    big = "x" * 1_000_000
    check("a megabyte through both pipes", child("import sys; sys.stdout.write(sys.stdin.read())", input=big).stdout == big)
    os.makedirs("sub", exist_ok=True)
    here = os.getcwd()
    check("cwd of the child", child("import os; print(os.getcwd())", cwd="sub").stdout.strip(), os.path.join(here, "sub"))
    check("cwd of the parent stays", os.getcwd(), here)
    with open("relative.txt", "w") as f:
        f.write("1")
    check("a relative name in the parent after it", os.path.exists(os.path.join(here, "relative.txt")))
    with open("sub/program", "w") as f:
        f.write("#!/bin/sh\necho from $(pwd)\n")
    os.chmod("sub/program", 0o755)
    check("a relative program in the new cwd", sp.run(["./program"], cwd="sub", capture_output=True, text=True).stdout, f"from {here}/sub\n")
    missed, end = [], threading.Event()

    def look():
        while not end.is_set():
            os.path.exists("relative.txt") or missed.append(1)
    t = threading.Thread(target=look)
    t.start(), [child("pass", cwd="sub") for _ in range(20)], end.set(), t.join()
    check("relative names in another thread meanwhile", len(missed), 0)
    check("env", child("import os; print(os.environ.get('A'), os.environ.get('HOME_X'))", env={**os.environ, "A": "b c"}).stdout, "b c None\n")
    r, w = os.pipe()
    code = "import os, sys; fd = int(sys.argv[1])\ntry: os.write(fd, b'passed'); print('open')\nexcept OSError as e: print(e.errno)"
    check("pass_fds", child(code, str(w), pass_fds=[w]).stdout, "open\n")
    check("pass_fds arrives", os.read(r, 100), b"passed")
    os.set_inheritable(w, True)
    check("close_fds=True", child(code, str(w)).stdout, "8\n")
    check("close_fds=False", child(code, str(w), close_fds=False).stdout, "open\n")
    os.close(r), os.close(w)
    e = raises("no such program", FileNotFoundError, sp.Popen, ["/no/such/program"])
    check("its name", e and e.filename, "/no/such/program")
    e = raises("no such program in PATH", FileNotFoundError, sp.Popen, ["no-such-program"])
    e = raises("no such cwd", FileNotFoundError, sp.Popen, [sys.executable, "-c", ""], cwd="missing")
    check("its name", e and e.filename, "missing")
    check("nothing is left to wait for", raises("wait without a child", ChildProcessError, os.wait) is not None)
    raises("preexec_fn", NotImplementedError, sp.Popen, [sys.executable, "-c", ""], preexec_fn=print)
    ids = "import os; print(os.getpid() == os.getsid(0), os.getpid() == os.getpgid(0))"
    check("start_new_session", child(ids, start_new_session=True).stdout, "True True\n")
    check("process_group=0", child(ids, process_group=0).stdout, "False True\n")
    check("neither", child(ids).stdout, "False False\n")
    old = os.umask(0o022)
    check("umask", child("import os; print(oct(os.umask(0)))", umask=0o077).stdout, "0o77\n")
    check("umask of the parent stays", os.umask(old), 0o022)
    check("shell=True", sp.run("echo $((6 * 7)); exit 3", shell=True, capture_output=True, text=True).stdout, "42\n")
    check("os.system", os.waitstatus_to_exitcode(os.system("exit 5")), 5)
    check("os.popen", os.popen("echo popen").read(), "popen\n")
    r = child("import os, signal; os.kill(os.getpid(), signal.SIGTERM)")
    check("ended by a signal", r.returncode, -signal.SIGTERM)
    p = sp.Popen([sys.executable, "-c", "import time; print('up', flush=True); time.sleep(60)"], stdout=sp.PIPE)
    p.stdout.readline(), p.terminate()
    check("terminate", p.wait(30), -signal.SIGTERM)
    raises("timeout", sp.TimeoutExpired, child, "import time; time.sleep(60)", timeout=2)


@group
def signals():
    "A vfork child shares the memory of the parent: its handlers have to survive."
    seen = []
    signal.signal(signal.SIGUSR1, lambda *a: seen.append("usr1"))
    before = {s: signal.getsignal(s) for s in (signal.SIGINT, signal.SIGPIPE, signal.SIGUSR1)}
    for _ in range(3):
        child("pass")
        raises("a child that never ran", FileNotFoundError, sp.Popen, ["/no/such/program"])
    check("handlers as Python knows them", {s: signal.getsignal(s) for s in before}, before)
    os.kill(os.getpid(), signal.SIGUSR1), time.sleep(0.1)
    check("SIGUSR1 comes to its handler", seen, ["usr1"])
    r, w = os.pipe()
    os.close(r)
    raises("SIGPIPE is still ignored", BrokenPipeError, os.write, w, b"x")
    os.close(w)
    raises("SIGINT is still KeyboardInterrupt", KeyboardInterrupt, lambda: (os.kill(os.getpid(), signal.SIGINT), time.sleep(1)))
    check("SIGPIPE in the child", child("import os, signal; signal.signal(signal.SIGPIPE, signal.SIG_DFL); r, w = os.pipe(); os.close(r); os.write(w, b'x')").returncode, -signal.SIGPIPE)


@group
def many():
    start = time.monotonic()
    check("200 children in a row", [child("print(1)").stdout for _ in range(200)], ["1\n"] * 200)
    print(f"   {(time.monotonic() - start) * 5:.0f} ms each", flush=True)
    got, threads = [], []
    for i in range(20):
        threads.append(threading.Thread(target=lambda i=i: got.append(child("import sys; print(int(sys.argv[1]) * 2)", str(i)).stdout)))
    [t.start() for t in threads], [t.join() for t in threads]
    check("20 at once from threads", sorted(int(g or -1) for g in got), [2 * i for i in range(20)])
    fds = sum(1 for fd in range(256) if is_open(fd))
    child("pass")
    check("no descriptor is left open", sum(1 for fd in range(256) if is_open(fd)), fds)


def is_open(fd):
    try:
        os.fstat(fd)
    except OSError:
        return False
    return True


def add(lock, shared, plain, queue):
    for _ in range(500):
        with lock:
            shared.value += 1
    plain.append(os.getpid())
    queue.put(os.getpid())


def square(n):
    return n * n


@group
def multiprocess():
    import concurrent.futures as cf, multiprocessing as mp
    from multiprocessing import shared_memory
    check("start methods", mp.get_all_start_methods(), ["spawn"])
    with mp.Manager() as manager:
        lock, shared, plain, queue = mp.Lock(), mp.Value("i", 0, lock=False), manager.list(), mp.Queue()
        ps = [mp.Process(target=add, args=(lock, shared, plain, queue)) for _ in range(4)]
        [p.start() for p in ps]
        pids = sorted(queue.get(timeout=60) for _ in ps)
        [p.join(60) for p in ps]
        check("exit codes", [p.exitcode for p in ps], [0] * 4)
        check("a lock and shared memory", shared.value, 2000)
        check("a queue and a manager", (pids, sorted(plain)), (sorted(p.pid for p in ps),) * 2)
    with mp.Pool(3) as pool:
        check("Pool", pool.map(square, range(50)), [n * n for n in range(50)])
    with cf.ProcessPoolExecutor(2) as pool:
        check("ProcessPoolExecutor", list(pool.map(square, range(20))), [n * n for n in range(20)])
    s = shared_memory.SharedMemory(create=True, size=100)
    child(f"from multiprocessing import shared_memory as m; s = m.SharedMemory({s.name!r}, track=False); s.buf[0] = 42; s.close()")
    check("shared_memory", s.buf[0], 42)
    s.close(), s.unlink()


@group
def database():
    import sqlite3
    # On WASI the lock of SQLite is a folder, in the program sqlite3 of the store too. A WAL works for one program that holds the database.
    db = sqlite3.connect("wal.db")
    check("no shared WAL, and it says so", db.execute("pragma journal_mode=wal").fetchone()[0], "delete")
    db.execute("pragma locking_mode=exclusive")
    check("a WAL of one program", db.execute("pragma journal_mode=wal").fetchone()[0], "wal")
    db.close()
    for mode in ("delete", "truncate"):
        name = f"{mode}.db"
        db = sqlite3.connect(name)
        check(f"journal {mode}", db.execute(f"pragma journal_mode={mode}").fetchone()[0], mode)
        db.execute("create table t(who, n)"), db.commit(), db.close()
        code = "import sqlite3, sys\nfor n in range(200):\n d = sqlite3.connect(sys.argv[1], timeout=60)\n with d: d.execute('insert into t values(?, ?)', (sys.argv[2], n))\n d.close()"
        ps = [sp.Popen([sys.executable, "-c", code, name, str(i)], stderr=sp.PIPE, text=True) for i in range(2)]
        check(f"two writers, {mode}", [(p.communicate()[1], p.returncode) for p in ps], [("", 0)] * 2)
        db = sqlite3.connect(name)
        check(f"their rows, {mode}", db.execute("select count(*), count(distinct who), (select * from pragma_integrity_check) from t").fetchone(), (400, 2, "ok"))
        db.close()
    db = sqlite3.connect(":memory:")
    db.execute("create virtual table f using fts5(x)"), db.execute("insert into f values('some words')")
    check("full text search", db.execute("select x from f where f match 'words'").fetchall(), [("some words",)])


@group
def files():
    import fcntl, mmap, pathlib, shutil, tempfile
    d = pathlib.Path(tempfile.mkdtemp(dir="."))
    (d / "a").write_text("äöü\n", encoding="utf-8")
    check("text", (d / "a").read_bytes(), "äöü\n".encode())
    os.chmod(d / "a", 0o640)
    check("mode", oct((d / "a").stat().st_mode & 0o7777), "0o640")
    os.symlink("a", d / "l"), os.link(d / "a", d / "h"), os.rename(d / "h", d / "b")
    check("links", (os.readlink(d / "l"), (d / "a").stat().st_nlink, sorted(os.listdir(d))), ("a", 2, ["a", "b", "l"]))
    os.utime(d / "a", ns=(1, 1_700_000_000_123_456_789))
    check("times", (d / "a").stat().st_mtime_ns, 1_700_000_000_123_456_789)
    with open(d / "m", "w+b") as f:
        f.truncate(4096)
        with mmap.mmap(f.fileno(), 4096) as m:
            m[:4] = b"mmap"
            m.flush()
        f.seek(0)
        check("mmap writes the file", f.read(4), b"mmap")
        fcntl.flock(f, fcntl.LOCK_EX)
        r = child("import fcntl, sys\ntry: fcntl.flock(open(sys.argv[1]), fcntl.LOCK_EX | fcntl.LOCK_NB); print('free')\nexcept OSError: print('locked')", str(d / "m"))
        check("flock holds against another process", r.stdout, "locked\n")
    shutil.make_archive(str(d / "z"), "xztar", d, "a")
    shutil.unpack_archive(d / "z.tar.xz", d / "out")
    check("tar with xz", (d / "out/a").read_bytes(), "äöü\n".encode())
    shutil.rmtree(d)
    check("rmtree", d.exists(), False)


@group
def concurrency():
    import asyncio, ctypes, socket, unittest.mock
    count = threading.local(), [0], threading.Lock()

    def work():
        for _ in range(10_000):
            with count[2]:
                count[1][0] += 1
    ts = [threading.Thread(target=work) for _ in range(8)]
    [t.start() for t in ts], [t.join() for t in ts]
    check("threads", count[1][0], 80_000)

    def deep(n):
        return n and 1 + deep(n - 1)
    out = []
    t = threading.Thread(target=lambda: out.append(deep(900)))
    t.start(), t.join()
    check("a deep call in a thread", out, [900])
    e = raises("too deep in a thread", RecursionError, lambda: deep(10_000))
    import json
    e = raises("too deep in C", RecursionError, json.loads, "[" * 200_000)

    async def main():
        async def echo(reader, writer):
            writer.write(await reader.readline())
            writer.close()
        server = await asyncio.start_server(echo, "127.0.0.1", 0)
        port = server.sockets[0].getsockname()[1]

        async def ask(i):
            r, w = await asyncio.open_connection("127.0.0.1", port)
            w.write(f"{i}\n".encode())
            answer = await r.readline()
            w.close()
            return int(answer)
        check("asyncio streams", await asyncio.gather(*map(ask, range(20))), list(range(20)))
        p = await asyncio.create_subprocess_exec(sys.executable, "-c", "print(input())", stdin=sp.PIPE, stdout=sp.PIPE)
        check("asyncio child", (await p.communicate(b"hello\n"))[0], b"hello\n")
        check("asyncio thread", await asyncio.to_thread(square, 5), 25)
        server.close()
    asyncio.run(main())
    a, b = socket.socketpair()
    a.sendall(b"pair")
    check("socketpair", b.recv(10), b"pair")
    with socket.socket(socket.AF_UNIX) as s, socket.socket(socket.AF_UNIX) as c:
        s.bind("u.sock"), s.listen(), c.connect("u.sock")
        c.sendall(b"unix")
        check("unix socket", s.accept()[0].recv(10), b"unix")


@group
def clocks():
    import datetime as dt, zoneinfo
    at = dt.datetime(2026, 7, 1, 12, tzinfo=dt.timezone.utc)
    for zone, want in (("Europe/Berlin", "14:00 CEST"), ("America/New_York", "08:00 EDT"), ("Asia/Kolkata", "17:30 IST"), ("UTC", "12:00 UTC")):
        check(zone, at.astimezone(zoneinfo.ZoneInfo(zone)).strftime("%H:%M %Z"), want)
    check("many zones", len(zoneinfo.available_timezones()) > 550)
    check("%Z", (time.strftime("%Z", time.gmtime()), time.strftime("%Z", time.localtime()), time.strftime("%Z")), ("UTC",) * 3)
    for clock in (time.process_time, time.thread_time):
        a, b = clock(), time.monotonic()
        time.sleep(0.3)
        c = clock()
        sum(i * i for i in range(3_000_000))
        check(f"{clock.__name__} counts work and no sleep", c - a < 0.1 < clock() - c < time.monotonic() - b)
    check("sleep", 0.19 < (lambda a: (time.sleep(0.2), time.monotonic() - a)[1])(time.monotonic()) < 2)


@group
def loaded():
    "A shared library made with wasixcc: an extension module that casts a function of one parameter, and a plain library for ctypes."
    import ctypes
    from ctypes.util import find_library
    sys.path.insert(0, os.path.abspath("so"))
    import trial
    check("an extension module", (trial.noargs(), trial.one(20), trial.many(1, 2, c=3)), ("noargs", 40, 6))
    t = trial.Thing()
    t.value = 5
    check("a getter and a setter", (t.value, t.read()), (5, 5))
    raises("an error from C++", ValueError, trial.throws)
    check("a child after a library was loaded", child("print('child')").stdout, "child\n")
    lib = ctypes.CDLL(os.path.abspath("so/libplain.so"))
    lib.mixed.argtypes, lib.mixed.restype = [ctypes.c_int8, ctypes.c_double, ctypes.c_int64, ctypes.c_float], ctypes.c_double
    check("ctypes call", lib.mixed(-3, 0.5, 1 << 40, 0.25), -3 + 0.5 + (1 << 40) + 0.25)

    class Pair(ctypes.Structure):
        _fields_ = [("a", ctypes.c_int), ("b", ctypes.c_double)]

    class One(ctypes.Structure):
        _fields_ = [("a", ctypes.c_double)]
    lib.swap.argtypes, lib.swap.restype = [Pair, One], Pair
    r = lib.swap(Pair(1, 2.5), One(4.0))
    check("ctypes structs", (r.a, r.b), (2, 5.0))
    lib.total.restype = ctypes.c_double
    check("ctypes variadic", variadic(lib), 6.5)
    callback = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int))
    numbers = (ctypes.c_int * 6)(5, 1, 4, 2, 6, 3)
    ctypes.CDLL(None).qsort(numbers, 6, 4, callback(lambda a, b: a[0] - b[0]))
    check("ctypes callback", list(numbers), [1, 2, 3, 4, 5, 6])
    os.environ["LD_LIBRARY_PATH"] = os.path.abspath("so")
    check("the C library is the program", ctypes.CDLL(find_library("c")).abs(-5), 5)
    check("find_library", (find_library("plain"), find_library("c"), find_library("missing")), ("libplain.so", None, None))


def variadic(lib):
    import ctypes
    lib.total.argtypes = [ctypes.c_int]
    return lib.total(3, ctypes.c_double(1.5), ctypes.c_double(2.0), ctypes.c_double(3.0))


@group
def without_readline():
    check("no readline", child("import readline").returncode, 1)
    r = child("import pdb; pdb.run('x = 6 * 7')", input="n\np x\nc\n")
    check("pdb", ("42" in r.stdout, r.returncode), (True, 0))
    r = child("import cmd\nclass C(cmd.Cmd):\n def do_twice(self, a): print(a * 2)\n def do_EOF(self, a): return True\nC().cmdloop()", input="twice ab\n")
    check("cmd", ("abab" in r.stdout, r.returncode), (True, 0))
    r = sp.run([sys.executable, "-i", "-q"], input="6 * 7\n", capture_output=True, text=True)
    check("the prompt", ("42" in r.stdout, r.returncode), (True, 0))


@group
def packages():
    import shutil
    r = sp.run([sys.executable, "-m", "pip", "--version"], capture_output=True, text=True)
    check("pip --version", r.stdout.startswith("pip 26.2.2 from /python/lib/python3.13/site-packages/pip"), True)
    r = sp.run([sys.executable, "-m", "pip", "install", "--no-index", "--find-links", "wheels", "tiny"], capture_output=True, text=True)
    check("externally managed", ("externally-managed-environment" in r.stderr, r.returncode), (True, 1))
    shutil.rmtree("env", ignore_errors=True)
    r = sp.run([sys.executable, "-m", "venv", "env"], capture_output=True, text=True)
    check("venv", (r.returncode, r.stderr), (0, ""))
    python = os.path.abspath("env/bin/python")
    r = sp.run([python, "-m", "pip", "install", "--no-index", "--find-links", "wheels", "tiny"], capture_output=True, text=True)
    check("pip install of a wheel", (r.returncode, "Successfully installed tiny-1.0" in r.stdout), (0, True))
    r = sp.run([python, "-c", "import sys, tiny; print(tiny.WORD, sys.prefix == sys.argv[1])", os.path.abspath("env")], capture_output=True, text=True)
    check("the wheel in the venv", r.stdout, "small True\n")
    r = sp.run(["env/bin/tiny"], capture_output=True, text=True)
    check("its script", (r.stdout, r.stderr), ("small\n", ""))
    check("the venv only", child("import tiny").returncode, 1)


@group
def https():
    import ssl, urllib.request, urllib.error
    url = os.environ["HTTPS_URL"]
    check("a good certificate", urllib.request.urlopen(url, timeout=30).read(), b"over TLS\n")  # by SSL_CERT_FILE, as azci sets it

    def refused(name, url, authority):
        context = ssl.create_default_context(cafile=authority)
        e = raises(name, urllib.error.URLError, urllib.request.urlopen, url, timeout=30, context=context)
        check("why: " + str(getattr(e, "reason", None)), isinstance(getattr(e, "reason", None), ssl.SSLCertVerificationError), True)
    os.environ["SSL_CERT_FILE"] = os.path.abspath("tls/other.pem")
    refused("a certificate of another authority", url, None)
    refused("the same, the authority named", url, "tls/other.pem")
    refused("a certificate of another name", url.replace("localhost", "127.0.0.1"), "tls/ca.pem")


@group
def versions():
    import platform, pyexpat, sqlite3, ssl, sysconfig, zlib, lzma, bz2, curses, decimal
    check("Python", (sys.version_info[:4], sys.platform, os.name, sys.implementation.cache_tag), ((3, 13, 18, "final"), "wasix", "posix", "cpython-313"))
    check("SOABI", (sysconfig.get_config_var("SOABI"), sysconfig.get_config_var("EXT_SUFFIX")), ("cpython-313-wasm32-wasi", ".cpython-313-wasm32-wasi.so"))
    check("OpenSSL", ssl.OPENSSL_VERSION.split()[1], "3.5.10")
    check("SQLite", sqlite3.sqlite_version, "3.55.0")
    check("Expat", pyexpat.EXPAT_VERSION, "expat_2.11.0")
    check("zlib", (zlib.ZLIB_VERSION, zlib.ZLIB_RUNTIME_VERSION), (zlib.ZLIB_RUNTIME_VERSION, "1.4"))
    check("ncurses", curses.ncurses_version[:2], (6, 6))
    check("terminals", curses.setupterm("xterm-256color") is None and curses.tigetnum("colors"), 256)
    check("no fork", (hasattr(os, "fork"), hasattr(os, "posix_spawn")), (False, True))
    check("authorities", ssl.get_default_verify_paths().openssl_capath, "/etc/ssl/certs")


if __name__ == "__main__":
    for name in sys.argv[1:] or GROUPS:
        print("==", name, flush=True)
        try:
            GROUPS[name]()
        except BaseException as e:
            import traceback
            traceback.print_exc()
            check(f"{name} runs to its end", f"{type(e).__name__}: {e}", "no error")
    print(f"END {len(BAD)} bad", flush=True)
    sys.exit(bool(BAD))
