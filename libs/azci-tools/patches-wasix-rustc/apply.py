#!/usr/bin/env python3
"""Our own changes to the rust tree (the WASIX fork at the tag of the toolchain), written against upstream rust.
usage: python3 -I apply.py <rust tree>
Each change is a text replacement that must match exactly once; a second run finds nothing to do.
  1. rustc_session/src/output.rs: is_writeable. On WASI the permission bits say nothing, so a file that can be
     written is not refused because of them.
  2. libloading for wasi: two small crates (versions 0.8.9 and 0.9.0, the two that the compiler asks for) over
     dlopen and dlsym, put in with [patch.crates-io]. The proc-macro loader of rustc_metadata (creader.rs; host_dylib.rs
     in newer rust) and the enzyme loader of rustc_codegen_llvm then build for wasi without a change of their source.
  3. rustc_driver: crate type rlib instead of dylib. The wasm targets only produce cdylib, so a dylib is not made.
  4. bootstrap, LLVM for a wasi target: CMAKE_SYSTEM_NAME Linux (the libc of WASIX is musl based), not Generic, and no LLVM
     tools or utilities (only the libraries are used), and the shared LTO and Remarks libraries off (CMake cannot relink
     them for an install on a platform that is not ELF to it).
  5. rustc_metadata/src/locator.rs: a proc-macro library compiled for a JSON copy of the host target. rustc names a JSON
     target `<stem>-<hash of the contents>`, and the locator compares that name with the host tuple. The built-in spec of
     wasm32-wasmer-wasi-dl cannot make a proc-macro crate (only-cdylib), so the macros are built with a JSON copy
     (only-cdylib false). This accepts a macro whose tuple is the host tuple plus `-` and a hash.
  6. llvm-project, lib/Support/Unix/Path.inc: the libc of WASIX declares POSIX_MADV_DONTNEED but has no posix_madvise, so the
     advices that a mapping is not needed any more or will be needed are left out on wasi (they are only hints).
  7. compiler/: every `target_env = "p1"` gate also takes `target_env = "dl"` (the env of the WASIX host target), in rust files
     and Cargo.toml; the other wasi gates are listed in the log.
  8. bootstrap, LLVM: the cflags and cxxflags of config.toml are used for a wasi target only (the native LLVM of the build machine
     compiles with its own).
"""
import pathlib
import re
import shutil
import sys

tree = pathlib.Path(sys.argv[1])
here = pathlib.Path(__file__).resolve().parent


changed = []


def edit(rel, old, new, marker):
    p = tree / rel
    s = p.read_text()
    if marker in s:
        print(f"already applied: {rel}")
        return
    if s.count(old) != 1:
        sys.exit(f"DOES NOT APPLY: {rel}: {s.count(old)} matches")
    p.write_text(s.replace(old, new, 1))
    changed.append(rel)
    print(f"applied: {rel}")


# 1
edit(
    "compiler/rustc_session/src/output.rs",
    """fn is_writeable(p: &Path) -> bool {
    match p.metadata() {
        Err(..) => true,
        Ok(m) => !m.permissions().readonly(),
    }
}""",
    """fn is_writeable(p: &Path) -> bool {
    match p.metadata() {
        Err(..) => true,
        // WASI has no permission bits that mean anything: the host decides when the file is opened.
        #[cfg(target_os = "wasi")]
        Ok(_) => true,
        #[cfg(not(target_os = "wasi"))]
        Ok(m) => !m.permissions().readonly(),
    }
}""",
    "WASI has no permission bits",
)

# 2
dest = tree / "src/tools/wasix-libloading"
dest.mkdir(parents=True, exist_ok=True)
src = here / "wasix-libloading"
shutil.copy(src / "lib.rs", dest / "lib.rs")
for v in ("v08", "v09"):
    (dest / v).mkdir(exist_ok=True)
    shutil.copy(src / v / "Cargo.toml", dest / v / "Cargo.toml")
root = tree / "Cargo.toml"
s = root.read_text()
if "wasix-libloading" in s:
    print("already applied: Cargo.toml patch table")
else:
    table = (
        'libloading = { path = "src/tools/wasix-libloading/v09" }\n'
        'libloading-08 = { package = "libloading", path = "src/tools/wasix-libloading/v08" }\n'
    )
    if re.search(r"(?m)^\[patch\.crates-io\]\n", s):
        s = re.sub(r"(?m)^\[patch\.crates-io\]\n", lambda m: m.group(0) + table, s, count=1)
    else:
        s = s.rstrip("\n") + "\n\n[patch.crates-io]\n" + table
    root.write_text(s)
    changed.append("Cargo.toml")
    print("applied: Cargo.toml patch table")

# 3
edit("compiler/rustc_driver/Cargo.toml", 'crate-type = ["dylib"]', 'crate-type = ["rlib"]', 'crate-type = ["rlib"]')

# 4
edit(
    "src/bootstrap/src/core/build_steps/llvm.rs",
    """        } else if target.contains("none") {
            // "none" should be the last branch
            cfg.define("CMAKE_SYSTEM_NAME", "Generic");""",
    """        } else if target.contains("wasi") {
            // WASIX has a musl based libc with threads, sockets and dlopen: the configure of LLVM should take it for Linux.
            cfg.define("CMAKE_SYSTEM_NAME", "Linux");
            // Only the libraries are needed: rustc_llvm links them, and the llvm-config of the build machine describes them.
            // The tools would be dozens of programs of tens of MB, each linked by wasm-ld.
            cfg.define("LLVM_BUILD_TOOLS", "OFF");
            cfg.define("LLVM_BUILD_UTILS", "OFF");
            cfg.define("LLVM_INSTALL_UTILS", "OFF");
            // Ninja cannot relink the shared LTO and Remarks libraries for an install on a platform that is not ELF to CMake.
            cfg.define("CMAKE_BUILD_WITH_INSTALL_RPATH", "ON");
            cfg.define("LLVM_TOOL_LTO_BUILD", "OFF");
            cfg.define("LLVM_TOOL_REMARKS_SHLIB_BUILD", "OFF");
            cfg.define("LLVM_ENABLE_PLUGINS", "OFF");
        } else if target.contains("none") {
            // "none" should be the last branch
            cfg.define("CMAKE_SYSTEM_NAME", "Generic");""",
    'WASIX has a musl based libc',
)

# 5
edit(
    "compiler/rustc_metadata/src/locator.rs",
    """        if header.triple != self.tuple {
            info!("Rejecting via crate triple: expected {} got {}", self.tuple, header.triple);""",
    """        // A proc-macro library built for a JSON copy of the host target carries the host tuple and `-<hash>`.
        let json_copy_of_host = self.is_proc_macro
            && header.triple.tuple().strip_prefix(self.tuple.tuple()).is_some_and(|rest| {
                rest.strip_prefix('-').is_some_and(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_digit()))
            });
        if header.triple != self.tuple && !json_copy_of_host {
            info!("Rejecting via crate triple: expected {} got {}", self.tuple, header.triple);""",
    "json_copy_of_host",
)

# 6
edit(
    "src/llvm-project/llvm/lib/Support/Unix/Path.inc",
    """  ::posix_madvise(Mapping, Size, POSIX_MADV_DONTNEED);""",
    """#if !defined(__wasi__) // the libc of WASIX has no posix_madvise; the advice is only a hint
  ::posix_madvise(Mapping, Size, POSIX_MADV_DONTNEED);
#endif""",
    "the libc of WASIX has no posix_madvise",
)
edit(
    "src/llvm-project/llvm/lib/Support/Unix/Path.inc",
    """  ::posix_madvise(Mapping, Size, POSIX_MADV_WILLNEED);""",
    """#if !defined(__wasi__) // see above
  ::posix_madvise(Mapping, Size, POSIX_MADV_WILLNEED);
#endif""",
    "see above\n  ::posix_madvise(Mapping, Size, POSIX_MADV_WILLNEED);\n#endif",
)

# 7: the compiler crates gate their wasi code on `target_env = "p1"` (the compiler built for wasm32-wasip1). The WASIX host
# target has the env `dl` and the same libc calls, so every such gate takes both. Text replacement in compiler/ (rust files
# and Cargo.toml); a second run finds nothing, because the replaced text is skipped.
rx = re.compile(r'target_env = "p1"(?!, target_env = "dl")')
done = []
for p in sorted((tree / "compiler").rglob("*")):
    if p.suffix not in (".rs", ".toml") or not p.is_file():
        continue
    t = p.read_text(errors="surrogateescape")
    n = len(rx.findall(t))
    if n:
        p.write_text(rx.sub('any(target_env = "p1", target_env = "dl")', t), errors="surrogateescape")
        rel = str(p.relative_to(tree))
        changed.append(rel)
        done.append(f"{rel} ({n})")
print("applied: target_env p1 also takes dl in %d files of compiler/%s" % (len(done), "".join("\n  " + d for d in done)))
print("the other wasi gates of compiler/ (for the next round):")
for p in sorted((tree / "compiler").rglob("*.rs")):
    for i, line in enumerate(p.read_text(errors="surrogateescape").splitlines(), 1):
        if 'target_os = "wasi"' in line and 'target_env = "dl"' not in line:
            print(f"  {p.relative_to(tree)}:{i}: {line.strip()[:120]}")

# 8: bootstrap, LLVM: the cflags and cxxflags of config.toml (section [llvm]) are for the wasi host only. The LLVM of the build machine
# (the native one for llvm-tblgen) is compiled with the flags of that machine; the definitions that stand in for names the WASIX libc lacks
# (SS_ONSTACK and others) clash with the headers of glibc.
edit(
    "src/bootstrap/src/core/build_steps/llvm.rs",
    """    if let Some(ref s) = builder.config.llvm_cflags {
        cflags.push(" ");
        cflags.push(s);
    }""",
    """    if let Some(s) = builder.config.llvm_cflags.as_ref().filter(|_| target.contains("wasi")) {
        cflags.push(" ");
        cflags.push(s);
    }""",
    'builder.config.llvm_cflags.as_ref().filter(|_| target.contains("wasi"))',
)
edit(
    "src/bootstrap/src/core/build_steps/llvm.rs",
    """    if let Some(ref s) = builder.config.llvm_cxxflags {
        cxxflags.push(" ");
        cxxflags.push(s);
    }""",
    """    if let Some(s) = builder.config.llvm_cxxflags.as_ref().filter(|_| target.contains("wasi")) {
        cxxflags.push(" ");
        cxxflags.push(s);
    }""",
    'builder.config.llvm_cxxflags.as_ref().filter(|_| target.contains("wasi"))',
)

# the files this run changed, for the build script (it gives them a new file time only when the patches changed)
changed += [str(p.relative_to(tree)) for p in dest.rglob("*") if p.is_file()]
(tree / ".azci-patched").write_text("\n".join(changed) + "\n")
