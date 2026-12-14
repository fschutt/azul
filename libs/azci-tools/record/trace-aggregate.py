#!/usr/bin/env python3
"""trace-aggregate.py: the guest system calls of a Wasmer run, summed up from its trace log. Standard library only.

  RUST_LOG=wasmer_wasix=trace wasmer run <module> ... 2>&1 >/dev/null | python3 trace-aggregate.py --out DIR --label NAME
  python3 trace-aggregate.py --out DIR --label NAME < trace.log

What goes in: stderr of a wasmer process (or of azci, which starts wasmer) with `RUST_LOG=wasmer_wasix=trace` (the filter may also be
`warn,wasmer_wasix=trace`). The format is the text format of `--log-format text` (the default, the compact layout of tracing-subscriber)
or `--log-format json`. 145 system calls of lib/wasix carry `#[instrument(level = "trace", ...)]`, and `--log-events close` (the default)
prints one line when a call returns: `... path_open: wasmer_wasix::syscalls::wasi::path_open: close time.busy=12.3us time.idle=1.2us dirfd=3
path="/x" ret_fd=7`. The time of a call is `time.busy`. All other lines (the output of the guest, the `return=` lines, other targets) are not
parsed; the first 200 of them are copied to stderr so that an error of the program stays visible.

What comes out, in DIR (default the current folder):
  trace-summary.md          the tables, ready for the job summary (the script also appends them to $GITHUB_STEP_SUMMARY when it is set)
  trace-summary.json        the same numbers for a program
  trace-first-50MB.log.gz   the first 50 MB of the raw log, gzipped (--raw-mb changes the 50)
The tables: per system call name the count, the total, the mean and the maximum of time.busy (and the total of time.idle); the 30 most
expensive paths of path_open, and of fd_read (a read is given the path of the descriptor, found from the `ret_fd` of the path_open that opened
it, by thread and descriptor; a read of a descriptor that was opened before the log began, by another process with the same number, or
by a thread that is not the one that opened it, is counted as attributed by descriptor number only, or as unattributed, and the numbers
say how many of each).

Read the totals with care. A call that runs inside another traced call is counted in both. The threads of the guest run at the same time,
so the sum is not the wall time. A recorded run is slower than a clean one: never quote its wall time as a result.

  --selftest   runs the parser on built-in lines of both formats and exits 0 when the numbers are right
"""
import argparse
import collections
import gzip
import json
import os
import re
import sys

UNITS = {"ns": 1.0, "us": 1e3, "µs": 1e3, "μs": 1e3, "ms": 1e6, "s": 1e9}
DURATION = re.compile(r"^([0-9]*\.?[0-9]+)\s*(ns|us|µs|μs|ms|s)$")
FIELD = re.compile(r'([A-Za-z_][A-Za-z0-9_.]*)=("(?:[^"\\]|\\.)*"|\S+)')
ANSI = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
THREAD = re.compile(r"^ThreadId\((\d+)\)$")
# the compact layout: <time> <LEVEL> [ThreadId(n)] [<span names:>] [<target>:] close time.busy=<d> time.idle=<d><span fields>
CLOSE_AT = re.compile(r"\bclose\s+time\.busy=(\S+)\s+time\.idle=(\S+)(.*)$")
PATH_SYSCALLS = ("path_open", "fd_read", "fd_pread")
STDIO = {"0": "<stdin>", "1": "<stdout>", "2": "<stderr>"}


def duration_ns(text):
    m = DURATION.match(text.strip().strip('"'))
    return float(m.group(1)) * UNITS[m.group(2)] if m else None


def unquote(value):
    value = value.strip()
    if len(value) >= 2 and value[0] == '"' and value[-1] == '"':
        value = value[1:-1]
        try:
            return json.loads('"' + value + '"')
        except ValueError:
            return value
    return value


def parse_text(line):
    m = CLOSE_AT.search(line)
    if not m:
        return None
    busy, idle = duration_ns(m.group(1)), duration_ns(m.group(2))
    if busy is None:
        return None
    head = line[: m.start()].split()
    if not head or not head[-1].endswith(":"):
        return None
    tid = ""
    for token in head[:6]:
        t = THREAD.match(token)
        if t:
            tid = t.group(1)
            break
    last = head[-1][:-1]
    target, spans = "", []
    if "::" in last:
        target = last
        if len(head) >= 2 and head[-2].endswith(":") and "::" not in head[-2]:
            spans = [n for n in head[-2].split(":") if n]
    else:
        spans = [n for n in head[-1].split(":") if n]
    name = spans[-1] if spans else target.rsplit("::", 1)[-1]
    if not name:
        return None
    fields = {}
    for key, value in FIELD.findall(m.group(3)):
        fields[key] = unquote(value)
    return name, busy, idle or 0.0, tid, fields


def parse_line(line):
    """(syscall name, busy ns, idle ns, thread id, fields) of a span close line, or None."""
    if "time.busy" not in line:
        return None
    if "\x1b" in line:
        line = ANSI.sub("", line)
    if line.startswith("{"):
        try:
            record = json.loads(line)
        except ValueError:
            return None
        fields = record.get("fields") or {}
        if fields.get("message") != "close":
            return None
        busy, idle = duration_ns(str(fields.get("time.busy", ""))), duration_ns(str(fields.get("time.idle", "0ns")))
        if busy is None:
            return None
        span = record.get("span") or {}
        values = {}
        for scope in record.get("spans") or []:
            values.update({k: v for k, v in scope.items() if k != "name"})
        values.update({k: v for k, v in span.items() if k != "name"})
        name = span.get("name") or record.get("target", "").rsplit("::", 1)[-1]
        tid = re.sub(r"\D", "", str(record.get("threadId", "")))
        return name, busy, idle or 0.0, tid, {k: unquote(str(v)) for k, v in values.items()}
    return parse_text(line)


class Totals:
    def __init__(self, max_paths):
        self.calls = {}  # name -> [count, busy, idle, max busy]
        self.paths = {}  # (syscall, path) -> [count, busy, bytes]
        self.max_paths = max_paths
        self.paths_capped = 0
        self.fd_thread = {}
        self.fd_any = {}
        self.attributed = collections.Counter()
        self.lines = 0
        self.parsed = 0
        self.other = 0

    def add(self, name, busy, idle, tid, fields):
        row = self.calls.get(name)
        if row is None:
            row = self.calls[name] = [0, 0.0, 0.0, 0.0]
        row[0] += 1
        row[1] += busy
        row[2] += idle
        if busy > row[3]:
            row[3] = busy
        fd = str(fields.get("fd", fields.get("ret_fd", "")))
        if name == "path_open":
            path = fields.get("path")
            if path is not None:
                path = self.resolve(tid, str(fields.get("dirfd", "")), str(path))
                self.count_path(("path_open", path), busy, 0)
                ret = str(fields.get("ret_fd", ""))
                if ret and ret.isdigit():
                    self.fd_thread[(tid, ret)] = path
                    self.fd_any[ret] = path
        elif name in ("fd_read", "fd_pread"):
            path, kind = self.fd_thread.get((tid, fd)), "thread and descriptor"
            if path is None:
                path, kind = self.fd_any.get(fd), "descriptor number only"
            if path is None:
                path, kind = STDIO.get(fd, "<unattributed fd %s>" % (fd or "?")), "unattributed"
            self.attributed[kind] += 1
            nread = fields.get("nread", "0")
            nread = int(nread) if str(nread).isdigit() else 0
            self.count_path(("fd_read", path), busy, nread, 1 if kind == "descriptor number only" else 0)
        elif name == "fd_close" and fd:
            self.fd_thread.pop((tid, fd), None)
            self.fd_any.pop(fd, None)

    def resolve(self, tid, dirfd, path):
        """The path of a path_open that is relative to a directory descriptor: behind the path of that directory when it is known, else behind its number."""
        if path.startswith("/") or not dirfd:
            return path
        base = self.fd_thread.get((tid, dirfd)) or self.fd_any.get(dirfd)
        if base is None:
            return "[dirfd %s]/%s" % (dirfd, path)
        return base.rstrip("/") + "/" + path

    def count_path(self, key, busy, nbytes, uncertain=0):
        row = self.paths.get(key)
        if row is None:
            if len(self.paths) >= self.max_paths:
                self.paths_capped += 1
                key = (key[0], "<other paths: more than %d distinct>" % self.max_paths)
                row = self.paths.get(key)
            if row is None:
                row = self.paths[key] = [0, 0.0, 0, 0]
        row[0] += 1
        row[1] += busy
        row[2] += nbytes
        row[3] += uncertain


def feed(lines, totals, raw=None, raw_limit=0, echo_limit=200):
    """Reads bytes lines; returns the number of bytes written to the raw log."""
    written = 0
    echoed = 0
    for chunk in lines:
        totals.lines += 1
        if raw is not None and written < raw_limit:
            raw.write(chunk)
            written += len(chunk)
        line = chunk.decode("utf-8", "replace").rstrip("\n")
        got = parse_line(line)
        if got is None:
            totals.other += 1
            if echoed < echo_limit and line.strip():
                sys.stderr.write(line[:300] + "\n")
                echoed += 1
            continue
        totals.parsed += 1
        totals.add(*got)
    return written


def ms(ns):
    return "%.1f" % (ns / 1e6) if ns >= 1e8 else "%.2f" % (ns / 1e6) if ns >= 1e6 else "%.3f" % (ns / 1e6)


def us(ns):
    return "%.1f" % (ns / 1e3)


def tables(totals, label, top_calls, top_paths, raw_written, raw_limit):
    all_busy = sum(r[1] for r in totals.calls.values()) or 1.0
    out = []
    out.append("### Guest system calls, recorded rep (%s)" % label)
    out.append("")
    out.append(
        "Recorded rep: tracing is on, so the wall time of this repetition is not a result. %d lines read, %d span closes parsed, %d other lines."
        % (totals.lines, totals.parsed, totals.other)
    )
    out.append("")
    out.append("| syscall | count | total busy ms | mean us | max ms | total idle ms | share of busy time |")
    out.append("|---|---:|---:|---:|---:|---:|---:|")
    ranked = sorted(totals.calls.items(), key=lambda kv: -kv[1][1])
    for name, (count, busy, idle, peak) in ranked[:top_calls]:
        out.append("| %s | %d | %s | %s | %s | %s | %.1f%% |" % (name, count, ms(busy), us(busy / count), ms(peak), ms(idle), 100.0 * busy / all_busy))
    if len(ranked) > top_calls:
        rest = ranked[top_calls:]
        out.append("| (%d more names) | %d | %s | | | | %.1f%% |" % (len(rest), sum(r[1][0] for r in rest), ms(sum(r[1][1] for r in rest)), 100.0 * sum(r[1][1] for r in rest) / all_busy))
    for syscall, title in (("path_open", "path_open"), ("fd_read", "fd_read (the path of the descriptor)")):
        rows = sorted(((k[1], v) for k, v in totals.paths.items() if k[0] == syscall), key=lambda kv: -kv[1][1])
        out.append("")
        out.append("#### The %d most expensive paths of %s" % (top_paths, title))
        out.append("")
        out.append("| path | count | total busy ms | mean us | bytes | found by fd number only |" if syscall == "fd_read" else "| path | count | total busy ms | mean us |")
        out.append("|---|---:|---:|---:|---:|---:|" if syscall == "fd_read" else "|---|---:|---:|---:|")
        for path, (count, busy, nbytes, uncertain) in rows[:top_paths]:
            cell = path if len(path) <= 110 else path[:50] + "..." + path[-57:]
            cell = cell.replace("|", "\\|")
            if syscall == "fd_read":
                out.append("| %s | %d | %s | %s | %d | %d |" % (cell, count, ms(busy), us(busy / count), nbytes, uncertain))
            else:
                out.append("| %s | %d | %s | %s |" % (cell, count, ms(busy), us(busy / count)))
        if not rows:
            out.append("| (none: the log has no %s with a path) | | | |" % syscall)
    out.append("")
    out.append(
        "Reads by how the path was found: %s. Paths kept: %d%s. Raw log kept: %d of at most %d bytes."
        % (
            ", ".join("%s %d" % kv for kv in sorted(totals.attributed.items())) or "no read",
            len(totals.paths),
            " (%d calls fell into an 'other paths' row)" % totals.paths_capped if totals.paths_capped else "",
            raw_written,
            raw_limit,
        )
    )
    if totals.parsed == 0:
        out.append("")
        out.append(
            "NO SPAN CLOSE WAS PARSED. Check that RUST_LOG has wasmer_wasix=trace, that the engine is not built with disable-all-logging "
            "(headless-minimal turns it on) and that --log-events is close or all."
        )
    out.append("")
    return "\n".join(out)


def as_json(totals, label):
    return {
        "label": label,
        "recorded_rep": True,
        "lines": totals.lines,
        "parsed": totals.parsed,
        "other": totals.other,
        "syscalls": {
            name: {"count": c, "busy_ns": round(b), "idle_ns": round(i), "max_busy_ns": round(m), "mean_busy_ns": round(b / c)}
            for name, (c, b, i, m) in sorted(totals.calls.items(), key=lambda kv: -kv[1][1])
        },
        "paths": {
            syscall: [
                {"path": k[1], "count": v[0], "busy_ns": round(v[1]), "bytes": v[2], "found_by_fd_number_only": v[3]}
                for k, v in sorted(((k, v) for k, v in totals.paths.items() if k[0] == syscall), key=lambda kv: -kv[1][1])[:200]
            ]
            for syscall in ("path_open", "fd_read")
        },
        "attribution": dict(totals.attributed),
        "paths_capped": totals.paths_capped,
    }


SELFTEST_TEXT = [
    '2026-12-14T19:00:00.100000Z TRACE ThreadId(05) path_open: wasmer_wasix::syscalls::wasi::path_open: close time.busy=12.5µs time.idle=1.5µs dirfd=3 path="/rust/lib/a.rlib" follow_symlinks=true ret_fd=7',
    "2026-12-14T19:00:00.100100Z TRACE ThreadId(05) fd_read: wasmer_wasix::syscalls::wasi::fd_read: close time.busy=2.00ms time.idle=0ns fd=7 nread=4096",
    "2026-12-14T19:00:00.100200Z TRACE ThreadId(05) fd_read: wasmer_wasix::syscalls::wasi::fd_read: close time.busy=1.00ms time.idle=0ns fd=7 nread=100",
    "2026-12-14T19:00:00.100300Z TRACE ThreadId(06) fd_read: wasmer_wasix::syscalls::wasi::fd_read: close time.busy=500.0µs time.idle=0ns fd=7 nread=10",
    "2026-12-14T19:00:00.100400Z TRACE ThreadId(05) fd_close: wasmer_wasix::syscalls::wasi::fd_close: close time.busy=3.0µs time.idle=0ns pid=2 fd=7",
    "2026-12-14T19:00:00.100500Z TRACE ThreadId(05) fd_read: wasmer_wasix::syscalls::wasi::fd_read: close time.busy=4.0µs time.idle=0ns fd=0 nread=0",
    '2026-12-14T19:00:00.100600Z TRACE ThreadId(05) path_open: wasmer_wasix::syscalls::wasi::path_open: close time.busy=5.0µs time.idle=0ns dirfd=3 path="lib" follow_symlinks=true ret_fd=8',
    '2026-12-14T19:00:00.100700Z TRACE ThreadId(05) path_open: wasmer_wasix::syscalls::wasi::path_open: close time.busy=7.0µs time.idle=0ns dirfd=8 path="b.rlib" follow_symlinks=true ret_fd=9',
    "2026-12-14T19:00:00.100800Z TRACE ThreadId(05) fd_read: wasmer_wasix::syscalls::wasi::fd_read: close time.busy=9.0µs time.idle=0ns fd=9 nread=77",
    "\x1b[2m2026-12-14T19:00:00.1009Z\x1b[0m \x1b[34mTRACE\x1b[0m ThreadId(03) \x1b[1mfd_write\x1b[0m\x1b[1m:\x1b[0m \x1b[2mwasmer_wasix::syscalls::wasi::fd_write\x1b[0m\x1b[2m:\x1b[0m close \x1b[3mtime.busy\x1b[0m\x1b[2m=\x1b[0m2.00ms \x1b[3mtime.idle\x1b[0m\x1b[2m=\x1b[0m0ns fd=1 nwritten=10",
    '2026-12-14T19:00:00.2Z TRACE a_parent:path_open: wasmer_wasix::syscalls::wasi::path_open: close time.busy=1.0ms time.idle=0ns dirfd=4 path="/x/y" ret_fd=11',
    'tracing line of another kind: path_open: return=Ok(Errno::Success) path="x"',
    "error: could not compile `x` (the guest's own output)",
]
SELFTEST_JSON = [
    '{"timestamp":"2026-12-14T19:00:00.1Z","level":"TRACE","fields":{"message":"close","time.busy":"3.00ms","time.idle":"10.0µs"},"target":"wasmer_wasix::syscalls::wasi::path_open","span":{"dirfd":"3","path":"/b/x.rs","ret_fd":"9","name":"path_open"},"threadId":"ThreadId(7)"}',
    '{"timestamp":"2026-12-14T19:00:00.2Z","level":"TRACE","fields":{"message":"close","time.busy":"1.50s","time.idle":"0ns"},"target":"wasmer_wasix::syscalls::wasi::fd_read","span":{"fd":9,"nread":8192,"name":"fd_read"},"threadId":"ThreadId(7)"}',
]


def selftest():
    totals = Totals(1000)
    feed([(l + "\n").encode() for l in SELFTEST_TEXT + SELFTEST_JSON], totals, echo_limit=0)
    failures = []

    def check(what, got, want):
        if got != want:
            failures.append("%s: got %r, want %r" % (what, got, want))

    check("parsed", totals.parsed, 13)
    check("other", totals.other, 2)
    check("path_open count", totals.calls["path_open"][0], 5)
    check("fd_read count", totals.calls["fd_read"][0], 6)
    check("fd_read busy ns", round(totals.calls["fd_read"][1]), round(2e6 + 1e6 + 5e5 + 4e3 + 9e3 + 1.5e9))
    check("fd_read max ns", round(totals.calls["fd_read"][3]), round(1.5e9))
    check("fd_close count", totals.calls["fd_close"][0], 1)
    check("reads of the first path", totals.paths[("fd_read", "/rust/lib/a.rlib")][0], 3)
    check("bytes of the first path", totals.paths[("fd_read", "/rust/lib/a.rlib")][2], 4206)
    check("a read from another thread is found by number only", totals.paths[("fd_read", "/rust/lib/a.rlib")][3], 1)
    check("a read from another thread is found by number", totals.paths[("fd_read", "/rust/lib/a.rlib")][1] > 3e6, True)
    check("stdin", totals.paths[("fd_read", "<stdin>")][0], 1)
    check("json read", totals.paths[("fd_read", "/b/x.rs")][2], 8192)
    check("a path behind a directory descriptor of a preopen", totals.paths[("path_open", "[dirfd 3]/lib")][0], 1)
    check("a path behind a directory that was opened", totals.paths[("path_open", "[dirfd 3]/lib/b.rlib")][0], 1)
    check("a read of it", totals.paths[("fd_read", "[dirfd 3]/lib/b.rlib")][2], 77)
    check("an absolute path next to spans of a parent", totals.paths[("path_open", "/x/y")][0], 1)
    check("colour codes", totals.calls["fd_write"][0], 1)
    check("colour codes busy", round(totals.calls["fd_write"][1]), round(2e6))
    check("attribution", dict(totals.attributed), {"thread and descriptor": 4, "descriptor number only": 1, "unattributed": 1})
    text = tables(totals, "selftest", 20, 30, 0, 0)
    check("table has the label", "recorded rep (selftest)" in text, True)
    check("table names the first path", "/rust/lib/a.rlib" in text, True)
    if failures:
        sys.stderr.write("selftest FAILED\n" + "\n".join(failures) + "\n")
        return 1
    sys.stdout.write("trace-aggregate selftest ok\n")
    return 0


def main():
    ap = argparse.ArgumentParser(description="Sums up the system calls of a Wasmer trace log (stderr in).")
    ap.add_argument("--out", default=".", help="folder for trace-summary.md, trace-summary.json and the raw log")
    ap.add_argument("--label", default="run", help="the name of the variant, printed in the title")
    ap.add_argument("--raw-mb", type=int, default=50, help="how many MB of the raw log are kept (gzipped); 0 keeps none")
    ap.add_argument("--top-syscalls", type=int, default=20)
    ap.add_argument("--top-paths", type=int, default=30)
    ap.add_argument("--max-paths", type=int, default=1000000, help="distinct paths kept in memory")
    ap.add_argument("--selftest", action="store_true")
    args = ap.parse_args()
    if args.selftest:
        return selftest()
    os.makedirs(args.out, exist_ok=True)
    totals = Totals(args.max_paths)
    limit = args.raw_mb * 1024 * 1024
    raw = gzip.open(os.path.join(args.out, "trace-first-%dMB.log.gz" % args.raw_mb), "wb", compresslevel=6) if limit else None
    written = feed(sys.stdin.buffer, totals, raw, limit)
    if raw is not None:
        raw.close()
    text = tables(totals, args.label, args.top_syscalls, args.top_paths, written, limit)
    with open(os.path.join(args.out, "trace-summary.md"), "w") as f:
        f.write(text)
    with open(os.path.join(args.out, "trace-summary.json"), "w") as f:
        json.dump(as_json(totals, args.label), f, indent=1)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a") as f:
            f.write(text + "\n")
    sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
