#!/usr/bin/env python3
"""ffi.py <wasmer> <folder of libffi, configured> <folder with include and lib> <new folder>: libffi's own tests against ffi_wasix.c, each a program
of its own. Needs wasixcc and WASIXCC_*, as build.sh. Prints the tests that fail, and whether they fail to compile, to run or in what they print.
Exit 0: only those of KNOWN fail."""
import concurrent.futures as cf, os, pathlib, re, subprocess as sp, sys

RAW, VARIADIC = "the raw interface is not built, ctypes does not use it", "a closure with variadic arguments is refused, ctypes makes none"
KNOWN = {**{f"libffi.call/{n}.c": RAW for n in ("closure_raw", "closure_raw_struct", "generic_raw_wide_args", "raw_call")},
         **{f"libffi.closures/{n}.c": VARIADIC for n in ("cls_double_va", "cls_longdouble_va", "cls_struct_va1", "cls_uint_va", "cls_ulong_va", "rv_la_misc_cls_double_int_va")},
         "libffi.closures/closure_loc_fn0.c": "it compares the bytes at the address of the function, and a function of wasm is a number"}
wasmer, source, libs, work = (pathlib.Path(a).resolve() for a in sys.argv[1:5])
suite = source / "testsuite"
work.mkdir()
config = next(source.rglob("fficonfig.h")).parent
env = {**os.environ, "WASIXCC_WASM_EXCEPTIONS": "yes", "WASIXCC_PIC": "yes"}


def one(name, file, *flags):
    text = file.read_text(errors="replace")
    if re.search(r"dg-do run \{ target (?!.*wasm)", text) or "wasm*-*-*" in "".join(re.findall(r"dg-skip-if.*", text)):
        return name, "left out by its own first lines"
    program = work / (name.replace("/", "-") + ".wasm")
    r = sp.run(["wasix++" if file.suffix == ".cc" else "wasixcc", "-O2", "-w", "-sMODULE_KIND=dynamic-main", "-sINCLUDE_CPP_SYMBOLS=yes", *flags, "-I", libs / "include", "-I", config, "-I", source / "include",
                "-I", suite / "libffi.call", "-I", suite / "libffi.closures", "-I", file.parent, file, "-L", libs / "lib", "-lffi", "-lm", "-o", program], env=env, capture_output=True, text=True)
    if r.returncode:
        return name, "does not compile: " + next((l for l in r.stderr.splitlines() if "error" in l), r.stderr[-200:])[:200]
    try:
        r = sp.run([wasmer, "run", program], capture_output=True, text=True, errors="replace", timeout=120, stdin=sp.DEVNULL)
    except sp.TimeoutExpired:
        return name, "no end in 120 s"
    if r.returncode:
        return name, f"exit {r.returncode}: " + (r.stdout + r.stderr).strip().replace("\n", " | ")[-200:]
    wanted = [m.group(1) for m in re.finditer(r'\{ dg-output "((?:[^"\\]|\\.)*)"', text)]
    pattern = "".join(w.replace(r"\"", '"').replace("\\\\", "\\") for w in wanted)
    if wanted and not re.search(pattern, r.stdout):
        return name, "prints something else: " + r.stdout.replace("\n", " | ")[:200]
    return name, None


jobs = [(f"{d}/{f.name}", f) for d in ("libffi.call", "libffi.closures") for f in sorted((suite / d).iterdir()) if f.suffix in (".c", ".cc")]
jobs += [(f"bhaible/{kind}-{n}", suite / "libffi.bhaible" / f"test-{kind}.c", f"-DDGTEST={n}") for kind, most in (("call", 81), ("callback", 80)) for n in range(1, most + 1)]
bad, left = set(), 0
with cf.ThreadPoolExecutor(int(os.environ.get("AZCI_JOBS", "2"))) as pool:
    for name, why in pool.map(lambda j: one(*j), jobs):
        if why and why.startswith("left out"):
            left += 1
        elif why:
            bad.add(name)
            print(f"known {name}: {KNOWN[name]}" if name in KNOWN else f"BAD {name}: {why}", flush=True)
print(f"{len(jobs) - len(bad) - left} of {len(jobs)} pass, {len(bad & set(KNOWN))} known, {len(bad - set(KNOWN))} fail, {left} left out by their own first lines")
sys.exit(bool(bad - set(KNOWN)))
