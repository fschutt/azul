#!/usr/bin/env python3
"""engine-glibc.py FILE [GLIBC_LIMIT [GLIBCXX_LIMIT]]: the newest glibc and libstdc++ that an engine file needs, read from its ELF version table. The file is never run.
Defaults: glibc 2.35 (Ubuntu 22.04; Debian 12 has 2.36) and GLIBCXX 3.4.30 (GCC 12, the libstdc++ of both). One line:
  RESULT | glibc | <file> | <machine> | needs <libraries> | highest GLIBC_x.y | highest GLIBCXX_x.y.z | limit ... | pass or FAIL: <reason>
A version that the file marks as weak does not stop the load when the system lacks it, so it is listed and not counted. Exit status 1 above a limit, 2 for a file that
is not a 64-bit little endian ELF file. `engine-glibc.py --selftest` reads /bin/sh and a limit above and below it (on Linux; elsewhere it says it was skipped).
Only the standard library is used: the host needs no readelf."""
import struct
import subprocess
import sys


def read_elf(path):
    data = open(path, "rb").read()
    if data[:4] != b"\x7fELF" or data[4] != 2 or data[5] != 1:
        sys.exit(2)
    (e_type, e_machine, _v, _entry, _phoff, shoff, _flags, _ehsize, _phentsize, _phnum, shentsize, shnum, _shstrndx) = struct.unpack_from("<HHIQQQIHHHHHH", data, 16)
    sections = []
    for i in range(shnum):
        (_name, typ, _flags, _addr, off, size, link, info, _align, _entsize) = struct.unpack_from("<IIQQQQIIQQ", data, shoff + i * shentsize)
        sections.append({"type": typ, "off": off, "size": size, "link": link, "info": info})

    def cstr(index, off):
        s = sections[index]
        tab = data[s["off"]: s["off"] + s["size"]]
        return tab[off: tab.index(b"\0", off)].decode()

    out = {"machine": {62: "x86_64", 183: "aarch64"}.get(e_machine, str(e_machine)), "needed": [], "hard": [], "weak": []}
    for s in sections:
        if s["type"] == 6:  # SHT_DYNAMIC: DT_NEEDED entries
            for k in range(s["size"] // 16):
                tag, val = struct.unpack_from("<qQ", data, s["off"] + k * 16)
                if tag == 1:
                    out["needed"].append(cstr(s["link"], val))
        if s["type"] == 0x6FFFFFFE:  # SHT_GNU_verneed
            pos = s["off"]
            for _ in range(s["info"]):
                _ver, cnt, _file, aux, nxt = struct.unpack_from("<HHIII", data, pos)
                apos = pos + aux
                for _ in range(cnt):
                    _hash, flags, _other, name, anxt = struct.unpack_from("<IHHII", data, apos)
                    out["weak" if flags & 2 else "hard"].append(cstr(s["link"], name))
                    apos += anxt
                pos += nxt
    return out


def number(version):
    return tuple(int(x) for x in version.split("_", 1)[1].split("."))


def highest(names, prefix):
    found = sorted({n for n in names if n.startswith(prefix + "_")}, key=number)
    return found[-1] if found else None


def check(path, glibc_limit="2.35", glibcxx_limit="3.4.30"):
    r = read_elf(path)
    glibc, glibcxx = highest(r["hard"], "GLIBC"), highest(r["hard"], "GLIBCXX")
    weak = highest(r["weak"], "GLIBC")
    problems = []
    if glibc and number(glibc) > number("GLIBC_" + glibc_limit):
        problems.append(f"{glibc} is above {glibc_limit}")
    if glibcxx and number(glibcxx) > number("GLIBCXX_" + glibcxx_limit):
        problems.append(f"{glibcxx} is above {glibcxx_limit}")
    line = (f"RESULT | glibc | {path.rsplit('/', 1)[-1]} | {r['machine']} | needs {', '.join(r['needed']) or 'nothing'} | highest {glibc or 'none'} | "
            f"highest {glibcxx or 'none'} | weak up to {weak or 'none'} (not counted) | limit GLIBC_{glibc_limit}, GLIBCXX_{glibcxx_limit} | "
            + ("pass" if not problems else "FAIL: " + "; ".join(problems)))
    return line, not problems


def selftest():
    if not sys.platform.startswith("linux"):
        print("RESULT | engine-glibc selftest | skipped | not Linux")
        return 0
    shell = "/bin/sh"
    line, ok = check(shell, "99.0", "99.0.0")
    bad = 0 if ok and "highest GLIBC_2." in line else 1
    line2, ok2 = check(shell, "2.0", "3.4.0")
    bad += 0 if not ok2 and "FAIL: GLIBC_2." in line2 else 1
    refuse = subprocess.run([sys.executable, "-I", __file__, __file__], capture_output=True)  # a script is not an ELF file
    bad += 0 if refuse.returncode == 2 else 1
    print(line)
    print(f"RESULT | engine-glibc selftest | {'pass' if not bad else 'FAIL'} | {bad} failed")
    return 1 if bad else 0


if __name__ == "__main__":
    if sys.argv[1:] == ["--selftest"]:
        sys.exit(selftest())
    if not 2 <= len(sys.argv) <= 4:
        sys.exit("usage: engine-glibc.py FILE [GLIBC_LIMIT [GLIBCXX_LIMIT]] | --selftest")
    text, passed = check(*sys.argv[1:])
    print(text)
    sys.exit(0 if passed else 1)
