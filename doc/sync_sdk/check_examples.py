#!/usr/bin/env python3
"""Checks the examples of the Sync SDK page against the real compilers and parsers.

    SYNC_SDK_DUMP=examples-out cargo test -p azul-doc the_examples_can_be_written_to_a_folder
    python3 doc/sync_sdk/check_examples.py examples-out [language ...]

The Rust test `the_examples_parse_where_a_parser_is_installed` runs the parsers that need nothing
but the example itself. This script goes further. It builds a stub of the planned SDK from
`api.txt` for every language that has no parse-only mode, and type-checks the examples against
it. A language whose tool is not installed is reported as skipped. Environment: CC, CXX,
JAVA_HOME, KOTLINC, SCALAC, DOTNET and so on override the tools that are found in PATH.
"""
import os, re, shutil, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
API = open(os.path.join(HERE, "api.txt")).read()

# The types an example can write and the stubs can type: a string, whole numbers, the enums, the
# classes and a list of a class. api.txt lists more (bool, bytes, strings, an optional, a class that
# only a call with options takes). A call or a field with such a type has no stub: no example can
# use it, because the printers cannot write it. A whole number of any width is a u64 here: the
# stubs check the shape of a call, and the literal of an example fits.
WHOLE = ("u64", "i64", "u32", "u16")

def parse():
    enums, classes, cur = {}, {}, None
    for line in API.splitlines():
        line = line.strip()
        if not line or line.startswith("#"): continue
        if line.startswith("enum "):
            w = line.split(); enums[w[1]] = w[2:]
        elif line.startswith("class "):
            cur = line.split()[1]; classes[cur] = {"fields": [], "methods": []}
        elif line.startswith("field "):
            _, n, t = line.split(None, 2); classes[cur]["fields"].append((n, t.strip()))
        else:
            kind, rest = line.split(" ", 1)
            m = re.match(r"(\w+)\((.*?)\)\s*->\s*(.*)", rest)
            name, params, ret = m.group(1), m.group(2), m.group(3).strip()
            fall = ret.endswith("!"); ret = ret.rstrip("!").strip()
            ps = [tuple(p.strip().split(":")) for p in params.split(",") if p.strip()]
            ps = [(a.strip(), b.strip()) for a, b in ps]
            classes[cur]["methods"].append(dict(name=name, static=(kind == "static"), params=ps, ret=ret, fallible=fall))
    def whole(t): return "u64" if t in WHOLE else t
    def known(t): return t in ("string", "u64") or t in enums
    def known_ret(t):
        t = t[5:] if t.startswith("list ") else t
        return t == "unit" or t in classes
    for info in classes.values():
        info["fields"] = [(n, whole(t)) for n, t in info["fields"] if known(whole(t))]
        kept = []
        for m in info["methods"]:
            m["params"] = [(n, whole(t)) for n, t in m["params"]]
            if all(known(t) for _, t in m["params"]) and known_ret(m["ret"]):
                kept.append(m)
        info["methods"] = kept
    # A class with nothing left to stub is not stubbed (an empty struct is no C), except the error.
    classes = {c: i for c, i in classes.items() if i["fields"] or i["methods"] or c == "SyncError"}
    return enums, classes

def camel(s):
    parts = s.split("_"); return parts[0] + "".join(p.capitalize() for p in parts[1:])
def pas(s):
    c = camel(s); return c[0].upper() + c[1:]

def java_ty(t, classes):
    if t == "string": return "String"
    if t == "u64": return "long"
    if t == "unit": return "void"
    if t.startswith("list "): return t[5:] + "Vec"
    return t

def gen_java(outdir):
    enums, classes = parse()
    d = os.path.join(outdir, "com", "azlin", "sync"); os.makedirs(d, exist_ok=True)
    for e, vs in enums.items():
        open(os.path.join(d, e + ".java"), "w").write(f"package com.azlin.sync;\npublic enum {e} {{ {', '.join(vs)} }}\n")
    for c, info in classes.items():
        handle = bool(info["methods"])
        body = []
        for n, t in info["fields"]:
            body.append(f"  public {java_ty(t, classes)} get{pas(n)}() {{ throw new UnsupportedOperationException(); }}")
        for m in info["methods"]:
            ps = ", ".join(f"{java_ty(t, classes)} {camel(n)}" for n, t in m["params"])
            st = "static " if m["static"] else ""
            body.append(f"  public {st}{java_ty(m['ret'], classes)} {camel(m['name'])}({ps}) {{ throw new UnsupportedOperationException(); }}")
        ext = " extends RuntimeException" if c == "SyncError" else ""
        impl = " implements AutoCloseable" if handle else ""
        if handle: body.append("  public void close() {}")
        open(os.path.join(d, c + ".java"), "w").write(f"package com.azlin.sync;\npublic class {c}{ext}{impl} {{\n" + "\n".join(body) + "\n}\n")
        # list classes
    for c in classes:
        for m in classes[c]["methods"]:
            if m["ret"].startswith("list "):
                el = m["ret"][5:]
                open(os.path.join(d, el + "Vec.java"), "w").write(
                    f"package com.azlin.sync;\npublic class {el}Vec implements Iterable<{el}> {{\n  public java.util.Iterator<{el}> iterator() {{ throw new UnsupportedOperationException(); }}\n}}\n")



def c_ty(t):
    return {"string": "AzString", "u64": "uint64_t"}.get(t, "Az" + t)

def ok_name(ret):
    if ret == "unit": return "Void"
    if ret.startswith("list "): return ret[5:] + "Vec"
    return ret

def gen_c(outdir):
    enums, classes = parse()
    os.makedirs(outdir, exist_ok=True)
    o = ["#pragma once", "#include <stdint.h>", "#include <stddef.h>", "#include <string.h>", "#include <stdbool.h>",
         "typedef struct { uint8_t* ptr; size_t len; size_t cap; } AzU8Vec;",
         "typedef struct { AzU8Vec vec; } AzString;",
         "AzString AzString_copyFromBytes(const uint8_t* ptr, size_t start, size_t len);",
         "AzU8Vec AzString_toCStr(const AzString* s);",
         "void AzU8Vec_delete(AzU8Vec* v);",
         "typedef struct { uint8_t unused; } AzVoid;",
         "#define AZ_STR(s) AzString_copyFromBytes((const uint8_t*)(s), 0, strlen(s))",
         "#define AZ_LET_OK(ResT, res_ptr, out, otherwise) if (!ResT##_matchRefOk((res_ptr), &(out))) { otherwise; } else ((void)0)"]
    for e, vs in enums.items():
        o.append("typedef enum { " + ", ".join(f"Az{e}_{v}" for v in vs) + f" }} Az{e};")
    for c, info in classes.items():
        if info["methods"]:
            o.append(f"typedef struct {{ void* ptr; }} Az{c};")
        else:
            fs = " ".join(f"{c_ty(t)} {n};" for n, t in info["fields"])
            o.append(f"typedef struct {{ {fs} }} Az{c};")
    vecs = set()
    results = set()
    for c, info in classes.items():
        for m in info["methods"]:
            if m["ret"].startswith("list "):
                vecs.add(m["ret"][5:])
            if m["fallible"]:
                results.add(ok_name(m["ret"]))
    for e in sorted(vecs):
        o.append(f"typedef struct {{ Az{e}* ptr; size_t len; size_t cap; }} Az{e}Vec;")
        o.append(f"void Az{e}Vec_delete(Az{e}Vec* v);")
    for r in sorted(results):
        n = f"AzResult{r}SyncError"
        o.append(f"typedef enum {{ {n}_Tag_Ok, {n}_Tag_Err }} {n}_Tag;")
        o.append(f"typedef union {{ struct {{ {n}_Tag tag; Az{r} payload; }} Ok; struct {{ {n}_Tag tag; AzSyncError payload; }} Err; }} {n};")
        o.append(f"bool {n}_matchRefOk(const {n}* r, const Az{r}** out);")
        o.append(f"void {n}_delete({n}* r);")
    for c, info in classes.items():
        for m in info["methods"]:
            ps = [] if m["static"] else [f"const Az{c}* self"]
            ps += [f"{c_ty(t)} {n}" for n, t in m["params"]]
            if m["fallible"]: ret = f"AzResult{ok_name(m['ret'])}SyncError"
            elif m["ret"] == "unit": ret = "void"
            else: ret = "Az" + ok_name(m["ret"])
            o.append(f"{ret} Az{c}_{camel(m['name'])}({', '.join(ps) or 'void'});")
    open(os.path.join(outdir, "azlin_sync.h"), "w").write("\n".join(o) + "\n")

def cpp_param(t):
    if t == "string": return "String"
    if t == "u64": return "uint64_t"
    return f"ffi::Az{t}"

def gen_cpp(outdir):
    enums, classes = parse()
    os.makedirs(outdir, exist_ok=True)
    vecs = sorted({m["ret"][5:] for info in classes.values() for m in info["methods"] if m["ret"].startswith("list ")})
    results = sorted({ok_name(m["ret"]) for info in classes.values() for m in info["methods"] if m["fallible"]})
    for std in ["03", "11", "14", "17", "20", "23"]:
        n = int(std)
        o = ["#pragma once", "#include <stdint.h>", "#include <stddef.h>"]
        if n >= 17: o.append("#include <string_view>")
        if n >= 20: o.append("#include <span>")
        if n >= 23: o.append("#include <expected>")
        o.append("namespace azlin_sync {")
        o.append("namespace ffi {")
        for e, vs in enums.items():
            o.append("enum Az" + e + " { " + ", ".join(f"Az{e}_{v}" for v in vs) + " };")
        o.append("}")
        for e, vs in enums.items():
            o.append(f"namespace {e} {{ " + " ".join(f"const ffi::Az{e} {v} = ffi::Az{e}_{v};" for v in vs) + " }")
        o.append("class String { public: String(const char*); " + ("String(std::string_view); " if n >= 17 else "") + "const char* c_str() const; };")
        okt = "Ok unwrap()" + (" &&" if n >= 11 else "")
        o.append("template <class Ok, class Err> class Result { public: bool isOk() const; bool isErr() const; "
                 + ("explicit operator bool() const; " if n >= 11 else "") + okt + "; "
                 + ("std::expected<Ok, Err> toStdExpected() &&; " if n >= 23 else "") + "};")
        o.append("class Void { };")
        for c in classes: o.append(f"class {c};")
        for e in vecs: o.append(f"class {e}Vec;")
        for r in results: o.append(f"typedef Result<{r}, SyncError> Result{r}SyncError;")
        for c, info in classes.items():
            body = []
            for fn, ft in info["fields"]:
                ct = "String" if ft == "string" else (f"ffi::Az{ft}" if ft in enums else "uint64_t")
                body.append(f"{ct} get_{fn}() const;")
            for m in info["methods"]:
                ps = ", ".join(f"{cpp_param(t)} {nm}" for nm, t in m["params"])
                st = "static " if m["static"] else ""
                if m["fallible"]: rt = f"Result{ok_name(m['ret'])}SyncError"
                elif m["ret"] == "unit": rt = "void"
                else: rt = ok_name(m["ret"])
                # `delete` is a C++ keyword. The stub has it as `delete_`: no example writes it.
                nm = m["name"] + "_" if m["name"] in ("delete", "new", "default") else m["name"]
                body.append(f"{st}{rt} {nm}({ps}){'' if m['static'] else ' const'};")
            o.append(f"class {c} {{ public: " + " ".join(body) + " };")
        for e in vecs:
            o.append(f"class {e}Vec {{ public: size_t len() const; const {e}& at(size_t i) const; " + (f"std::span<const {e}> toSpan() const; " if n >= 20 else "") + "};")
        o.append("}")
        open(os.path.join(outdir, f"azlin_sync{std}.hpp"), "w").write("\n".join(o) + "\n")


def lower_first(s): return s[0].lower() + s[1:]

def gen_d(outdir):
    enums, classes = parse()
    os.makedirs(outdir, exist_ok=True)
    def ty(t):
        if t == "string": return "string"
        if t == "u64": return "ulong"
        if t == "unit": return "void"
        if t.startswith("list "): return t[5:] + "[]"
        return t
    o = ["module azlin_sync;", "class ResultException(E) : Exception { E error; this(E e) { super(\"error\"); error = e; } }"]
    for e, vs in enums.items():
        o.append(f"enum {e} {{ " + ", ".join(lower_first(v) for v in vs) + " }")
    for c, info in classes.items():
        body = []
        for n, t in info["fields"]:
            body.append(f"  {ty(t)} {camel(n)};")
        for m in info["methods"]:
            ps = ", ".join(f"{ty(t)} {camel(n)}" for n, t in m["params"])
            st = "static " if m["static"] else ""
            r = ty(m["ret"])
            body.append(f"  {st}{r} {camel(m['name'])}({ps}){'' if m['static'] else ' const'} {{ throw new Exception(\"stub\"); }}")
        kind = "class" if (info["methods"] or c == "SyncError") else "struct"
        ext = " : Exception" if c == "SyncError" else ""
        extra = "  this() { super(\"x\"); }\n" if c == "SyncError" else ""
        o.append(f"{kind} {c}{ext} {{\n{extra}" + "\n".join(body) + "\n}")
    open(os.path.join(outdir, "azlin_sync.d"), "w").write("\n".join(o) + "\n")

def gen_crystal(outdir):
    enums, classes = parse()
    os.makedirs(outdir, exist_ok=True)
    def ty(t):
        if t == "string": return "String"
        if t == "u64": return "UInt64"
        if t == "unit": return "Nil"
        if t.startswith("list "): return f"Array(AzlinSync::{t[5:]})"
        return f"AzlinSync::{t}"
    o = ["module AzlinSync", "  class ResultError(E) < Exception", "  end"]
    for e, vs in enums.items():
        o.append(f"  enum {e}\n    " + "\n    ".join(vs) + "\n  end")
    for c, info in classes.items():
        body = []
        for n, t in info["fields"]:
            body.append(f"    getter {n} : {ty(t)}\n    def initialize(@{n} : {ty(t)}); end" if False else f"    def {n} : {ty(t)}; raise \"stub\"; end")
        for m in info["methods"]:
            ps = ", ".join(f"{n} : {ty(t)}" for n, t in m["params"])
            st = "self." if m["static"] else ""
            body.append(f"    def {st}{m['name']}({ps}) : {ty(m['ret'])}; raise \"stub\"; end")
        o.append(f"  class {c}\n" + "\n".join(body) + "\n  end")
    o.append("end")
    open(os.path.join(outdir, "azlin_sync.cr"), "w").write("\n".join(o) + "\n")

def gen_haskell(outdir):
    enums, classes = parse()
    os.makedirs(os.path.join(outdir, "AzlinSync"), exist_ok=True)
    def ty(t):
        if t == "string": return "String"
        if t == "u64": return "Int"
        if t == "unit": return "()"
        if t.startswith("list "): return f"{t[5:]}Vec"
        return t
    top = ["module AzlinSync where", "import Control.Monad.Trans.Except"]
    for e, vs in enums.items():
        top.append(f"data {e} = " + " | ".join(f"{e}_{v}" for v in vs))
    top.append("data SyncError = SyncError")
    for c, info in classes.items():
        if c == "SyncError": continue
        top.append(f"data {c} = {c}")
    vecs = {m["ret"][5:] for i in classes.values() for m in i["methods"] if m["ret"].startswith("list ")}
    for v in sorted(vecs):
        top.append(f"data {v}Vec = {v}Vec")
    open(os.path.join(outdir, "AzlinSync.hs"), "w").write("\n".join(top) + "\n")
    for v in sorted(vecs):
        o = [f"module AzlinSync.{v}Vec where", "import AzlinSync",
             f"toList :: {v}Vec -> IO [{v}]", "toList _ = pure []"]
        open(os.path.join(outdir, "AzlinSync", v + "Vec.hs"), "w").write("\n".join(o) + "\n")
    for c, info in classes.items():
        if not info["methods"] and not info["fields"]: continue
        o = [f"module AzlinSync.{c} where", "import AzlinSync"]
        for n, t in info["fields"]:
            o.append(f"get{pas(n)} :: {c} -> IO {ty(t)}")
            o.append(f"get{pas(n)} _ = undefined")
        for m in info["methods"]:
            args = ([] if m["static"] else [c]) + [ty(t) for _, t in m["params"]]
            r = ty(m["ret"])
            if m["fallible"]: r = f"IO (Either SyncError {r})"
            else: r = f"IO {r}"
            o.append(f"{camel(m['name'])} :: {' -> '.join(args + [r])}")
            o.append(f"{camel(m['name'])} {' '.join('_' for _ in args)} = undefined")
        open(os.path.join(outdir, "AzlinSync", c + ".hs"), "w").write("\n".join(o) + "\n")

PASCAL_WORDS = {"to", "type", "file", "set", "in", "of", "end", "label", "unit", "var", "out", "array", "record", "on"}

def gen_pascal(outdir):
    enums, classes = parse()
    os.makedirs(outdir, exist_ok=True)
    def ty(t):
        if t == "string": return "TAzString"
        if t == "u64": return "UInt64"
        if t == "unit": return "TAzVoid"
        if t.startswith("list "): return f"TAz{t[5:]}Vec"
        return "TAz" + t
    def arg(n):
        return n + "_" if n.lower() in PASCAL_WORDS else n
    o = ["unit azlin_sync;", "{$mode delphi}", "{$POINTERMATH ON}", "interface", "type",
         "  TAzString = record x: Integer; end;"]
    # An enum value is written az<Variant>. Two enums that share a variant (Conflict, Error) cannot
    # both have it in one unit: the later one gets its enum name in between. No example writes one.
    seen = set()
    for e, vs in enums.items():
        names = []
        for v in vs:
            names.append(("az" + e + v) if v in seen else ("az" + v))
            seen.add(v)
        o.append(f"  TAz{e} = ({', '.join(names)});")
    ords = []
    for c, info in classes.items():
        fs = " ".join(f"{n}: {ty(t)};" for n, t in info["fields"]) or "p: Pointer;"
        o.append(f"  TAz{c} = record {fs} end;")
    vecs = sorted({m["ret"][5:] for i in classes.values() for m in i["methods"] if m["ret"].startswith("list ")})
    for v in vecs:
        o.append(f"  PAz{v} = ^TAz{v};")
        o.append(f"  TAz{v}Vec = record ptr: PAz{v}; len: NativeInt; end;")
    results = sorted({(("Void" if m["ret"] == "unit" else ("%sVec" % m["ret"][5:] if m["ret"].startswith("list ") else m["ret"]))) for i in classes.values() for m in i["methods"] if m["fallible"]})
    o.append("  TAzVoid = record p: Pointer; end;")
    for r in results:
        o.append(f"  TAzResult{r}SyncError = record Tag: Integer; end;")
    o.append("function azul_string_from(const S: string): TAzString;")
    o.append("function azul_string_to(const S: TAzString): string;")
    for v in vecs:
        o.append(f"procedure Az{v}Vec_delete(V: Pointer);")
    for r in results:
        o.append(f"function AzTryGetOk(const R: TAzResult{r}SyncError; out V: TAz{r}): Boolean; overload;")
        o.append(f"procedure AzResult{r}SyncError_delete(R: Pointer); overload;")
    o.append("function AzTryGetErr(const R: TAzResultVoidSyncError; out E: TAzSyncError): Boolean; overload;")
    for c, info in classes.items():
        for m in info["methods"]:
            ps = [] if m["static"] else ["Self: Pointer"]
            ps += [f"{arg(n)}: {ty(t)}" for n, t in m["params"]]
            if m["fallible"]:
                rr = "Void" if m["ret"] == "unit" else ("%sVec" % m["ret"][5:] if m["ret"].startswith("list ") else m["ret"])
                rt = f"TAzResult{rr}SyncError"
            else:
                rt = ty(m["ret"])
            o.append(f"function Az{c}_{camel(m['name'])}({'; '.join(ps)}): {rt};")
    o.append("implementation")
    o.append("function azul_string_from(const S: string): TAzString; begin end;")
    o.append("function azul_string_to(const S: TAzString): string; begin end;")
    for v in vecs:
        o.append(f"procedure Az{v}Vec_delete(V: Pointer); begin end;")
    for r in results:
        o.append(f"function AzTryGetOk(const R: TAzResult{r}SyncError; out V: TAz{r}): Boolean; begin Result := False; end;")
        o.append(f"procedure AzResult{r}SyncError_delete(R: Pointer); begin end;")
    o.append("function AzTryGetErr(const R: TAzResultVoidSyncError; out E: TAzSyncError): Boolean; begin Result := False; end;")
    for c, info in classes.items():
        for m in info["methods"]:
            ps = [] if m["static"] else ["Self: Pointer"]
            ps += [f"{arg(n)}: {ty(t)}" for n, t in m["params"]]
            if m["fallible"]:
                rr = "Void" if m["ret"] == "unit" else ("%sVec" % m["ret"][5:] if m["ret"].startswith("list ") else m["ret"])
                rt = f"TAzResult{rr}SyncError"
            else:
                rt = ty(m["ret"])
            o.append(f"function Az{c}_{camel(m['name'])}({'; '.join(ps)}): {rt}; begin end;")
    o.append("end.")
    open(os.path.join(outdir, "azlin_sync.pas"), "w").write("\n".join(o) + "\n")


def gen_fortran(outdir):
    enums, classes = parse()
    os.makedirs(outdir, exist_ok=True)
    def ty(t):
        if t == "string": return "type(AzString)"
        if t == "u64": return "integer(8)"
        if t == "unit": return "type(AzVoid)"
        if t in enums: return "integer"
        if t.startswith("list "): return f"type(Az{t[5:]}Vec)"
        return f"type(Az{t})"
    o = ["module azlin_sync", "  implicit none", "  type :: AzString", "    integer :: x", "  end type"]
    for e, vs in enums.items():
        o.append("  integer, parameter :: " + ", ".join(f"{e}_{v} = {i}" for i, v in enumerate(vs)))
    o.append("  type :: AzVoid\n    integer :: p\n  end type")
    for c, info in classes.items():
        fs = "\n".join(f"    {ty(t)} :: {n}" for n, t in info["fields"]) or "    integer :: p"
        o.append(f"  type :: Az{c}\n{fs}\n  end type")
    vecs = sorted({m["ret"][5:] for i in classes.values() for m in i["methods"] if m["ret"].startswith("list ")})
    for v in vecs:
        o.append(f"  type :: Az{v}Vec\n    integer :: p\n  end type")
    results = sorted({(("Void" if m["ret"] == "unit" else ("%sVec" % m["ret"][5:] if m["ret"].startswith("list ") else m["ret"]))) for i in classes.values() for m in i["methods"] if m["fallible"]})
    for r in results:
        o.append(f"  type :: AzResult{r}SyncError\n    integer :: p\n  end type")
    o.append("  interface azul_try_get_ok")
    for r in results:
        o.append(f"    module procedure ok_{r}")
    o.append("  end interface")
    o.append("  interface azul_try_get_err\n    module procedure err_void\n  end interface")
    o.append("  interface azul_vec_len")
    for v in vecs: o.append(f"    module procedure len_{v}")
    o.append("  end interface")
    o.append("  interface azul_vec_get")
    for v in vecs: o.append(f"    module procedure get_{v}")
    o.append("  end interface")
    o.append("contains")
    o.append("  function azul_string_value(s) result(r)\n    type(AzString), intent(in) :: s\n    character(len=:), allocatable :: r\n    r = ''\n  end function")
    for r in results:
        o.append(f"  function ok_{r}(res, v) result(b)\n    type(AzResult{r}SyncError), intent(in) :: res\n    type(Az{r}), intent(out) :: v\n    logical :: b\n    b = .false.\n  end function")
    o.append("  function err_void(res, e) result(b)\n    type(AzResultVoidSyncError), intent(in) :: res\n    type(AzSyncError), intent(out) :: e\n    logical :: b\n    b = .false.\n  end function")
    for v in vecs:
        o.append(f"  function len_{v}(x) result(n)\n    type(Az{v}Vec), intent(in) :: x\n    integer :: n\n    n = 0\n  end function")
        o.append(f"  function get_{v}(x, i) result(e)\n    type(Az{v}Vec), intent(in) :: x\n    integer, intent(in) :: i\n    type(Az{v}) :: e\n  end function")
    for c, info in classes.items():
        for m in info["methods"]:
            ps = [] if m["static"] else [f"type(Az{c}), intent(in) :: self"]
            names = [] if m["static"] else ["self"]
            for n, t in m["params"]:
                if t == "string": ps.append(f"character(len=*), intent(in) :: {n}")
                elif t == "u64": ps.append(f"integer, intent(in) :: {n}")
                else: ps.append(f"integer, intent(in) :: {n}")
                names.append(n)
            if m["fallible"]:
                rr = "Void" if m["ret"] == "unit" else ("%sVec" % m["ret"][5:] if m["ret"].startswith("list ") else m["ret"])
                rt = f"type(AzResult{rr}SyncError)"
            else:
                rt = ty(m["ret"])
            fname = f"{snake_(c)}_{m['name']}"
            o.append(f"  function {fname}({', '.join(names)}) result(r)\n" + "\n".join("    " + p for p in ps) + f"\n    {rt} :: r\n  end function")
    o.append("end module")
    open(os.path.join(outdir, "azlin_sync.f90"), "w").write("\n".join(o) + "\n")

def snake_(p):
    return re.sub(r"(?<!^)(?=[A-Z])", "_", p).lower()


def gen_csharp(outdir):
    enums, classes = parse()
    os.makedirs(outdir, exist_ok=True)
    def ty(t):
        if t == "string": return "string"
        if t == "u64": return "ulong"
        if t == "unit": return "void"
        if t.startswith("list "): return f"System.Collections.Generic.List<{t[5:]}>"
        return t
    o = ["namespace AzlinSync {"]
    for e, vs in enums.items():
        o.append(f"  public enum {e} {{ {', '.join(vs)} }}")
    for c, info in classes.items():
        body = []
        for n, t in info["fields"]:
            body.append(f"    public {ty(t)} {pas(n)} {{ get; set; }}")
        for m in info["methods"]:
            ps = ", ".join(f"{ty(t)} {camel(n)}" for n, t in m["params"])
            st = "static " if m["static"] else ""
            r = ty(m["ret"])
            body.append(f"    public {st}{r} {pas(m['name'])}({ps}) => throw new System.Exception();")
        ext = " : System.Exception" if c == "SyncError" else (" : System.IDisposable" if info["methods"] else "")
        if info["methods"]: body.append("    public void Dispose() {}")
        o.append(f"  public class {c}{ext} {{\n" + "\n".join(body) + "\n  }")
    o.append("}")
    open(os.path.join(outdir, "AzlinSync.cs"), "w").write("\n".join(o) + "\n")


# ---------------------------------------------------------------------------------------------
# The checks. Each takes the folder of one language and returns a list of (file, problem).

def sh(cmd, cwd=None, env=None, timeout=300):
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, cwd=cwd, env=env, timeout=timeout)
    except FileNotFoundError:
        return None, "tool missing: " + cmd[0]
    except subprocess.TimeoutExpired:
        return 124, "timeout"
    return p.returncode, p.stdout + p.stderr

def files(folder, ext):
    return sorted(os.path.join(folder, f) for f in os.listdir(folder) if f.endswith("." + ext))

class Skip(Exception):
    pass

def need(*names):
    for n in names:
        found = os.environ.get(n.upper()) or shutil.which(n)
        if found:
            return found
    raise Skip("not installed: " + "/".join(names))

def strict(cmd, probe_text, ext):
    """A parse-only tool. A tiny valid program proves the tool works before it judges the examples."""
    def check(folder, work):
        exe = need(cmd[0])
        full = [exe] + cmd[1:]
        probe = os.path.join(work, "probe." + ext)
        open(probe, "w").write(probe_text)
        rc, out = sh(full + [probe])
        if rc != 0:
            raise Skip("the tool does not run: " + out.strip()[:80])
        bad = []
        for f in files(folder, ext):
            rc, out = sh(full + [f])
            if rc != 0:
                bad.append((os.path.basename(f), out.strip()[:300]))
        return bad
    return check

def compile_each(folder, ext, build, work, rename=None):
    """Runs build(path) on a copy of every example and collects the output of a failing build."""
    bad = []
    for f in files(folder, ext):
        target = os.path.join(work, rename or os.path.basename(f))
        shutil.copy(f, target)
        rc, out = build(target)
        if rc != 0 or (rc is not None and out.strip() and "error" in out.lower()):
            bad.append((os.path.basename(f), out.strip()[:300]))
        elif rc is None:
            raise Skip(out)
    return bad

def check_c(folder, work):
    cc = need("cc", "clang", "gcc")
    gen_c(os.path.join(work, "stub"))
    return compile_each(folder, "c", lambda p: sh([cc, "-std=c11", "-fsyntax-only", "-Wall", "-I", os.path.join(work, "stub"), p]), work)

def check_cpp(std):
    flag = {"03": "98", "11": "11", "14": "14", "17": "17", "20": "20", "23": "2b"}[std]
    def check(folder, work):
        cxx = need("cxx", "clang++", "g++")
        probe = os.path.join(work, "probe.cpp")
        uses = {
            "17": "#include <string_view>\nstd::string_view v;",
            "20": "#include <span>\nstd::span<int> v;",
            "23": "#include <expected>\nstd::expected<int, int> v(1);",
        }.get(std, "")
        open(probe, "w").write("#include <iostream>\n" + uses + "\nint main() { return 0; }\n")
        rc, out = sh([cxx, "-std=c++" + flag, "-fsyntax-only", probe])
        if rc != 0:
            raise Skip("no C++ standard library for c++" + flag)
        gen_cpp(os.path.join(work, "stub"))
        return compile_each(folder, "cpp", lambda p: sh([cxx, "-std=c++" + flag, "-fsyntax-only", "-Wall", "-I", os.path.join(work, "stub"), p]), work)
    return check

def java_env():
    env = dict(os.environ)
    home = os.environ.get("JAVA_HOME")
    if home:
        env["PATH"] = os.path.join(home, "bin") + os.pathsep + env["PATH"]
    return env

def check_java(folder, work):
    env = java_env()
    javac = shutil.which("javac", path=env["PATH"])
    if not javac:
        raise Skip("not installed: javac")
    stubs = os.path.join(work, "stub")
    gen_java(stubs)
    classes = os.path.join(work, "classes")
    os.makedirs(classes)
    srcs = [os.path.join(d, f) for d, _, fs in os.walk(stubs) for f in fs]
    rc, out = sh([javac, "-d", classes] + srcs, env=env)
    if rc != 0:
        raise Skip("javac does not run: " + out.strip()[:80])
    build = lambda p: sh([javac, "-cp", classes, "-d", work, p], env=env)
    check_java.classes = classes
    return compile_each(folder, "java", build, work, rename="Example.java")

def jvm_stub_classes(work):
    classes = getattr(check_java, "classes", None)
    if classes and os.path.isdir(classes):
        return classes
    env = java_env()
    javac = shutil.which("javac", path=env["PATH"])
    if not javac:
        raise Skip("not installed: javac")
    stubs = os.path.join(work, "stub")
    gen_java(stubs)
    classes = os.path.join(work, "classes")
    os.makedirs(classes, exist_ok=True)
    srcs = [os.path.join(d, f) for d, _, fs in os.walk(stubs) for f in fs]
    rc, out = sh([javac, "-d", classes] + srcs, env=env)
    if rc != 0:
        raise Skip("javac does not run: " + out.strip()[:80])
    return classes

def check_kotlin(folder, work):
    kotlinc = need("kotlinc")
    classes = jvm_stub_classes(work)
    env = java_env()
    out_dir = os.path.join(work, "kt")
    os.makedirs(out_dir, exist_ok=True)
    bad = []
    for f in files(folder, "kt"):
        rc, out = sh([kotlinc, "-cp", classes, "-d", out_dir, f], env=env, timeout=600)
        out = "\n".join(l for l in out.splitlines() if not l.startswith("warning"))
        if rc != 0 or out.strip():
            bad.append((os.path.basename(f), out.strip()[:300]))
    return bad

def check_scala(folder, work):
    scalac = need("scalac")
    classes = jvm_stub_classes(work)
    env = java_env()
    out_dir = os.path.join(work, "sc")
    os.makedirs(out_dir, exist_ok=True)
    bad = []
    for f in files(folder, "scala"):
        rc, out = sh([scalac, "-cp", classes, "-d", out_dir, f], env=env, timeout=900)
        if rc != 0 or out.strip():
            bad.append((os.path.basename(f), out.strip()[:300]))
    return bad

def check_csharp(folder, work):
    dotnet = need("dotnet")
    gen_csharp(os.path.join(work, "stub"))
    proj = os.path.join(work, "proj")
    os.makedirs(proj)
    shutil.copy(os.path.join(work, "stub", "AzlinSync.cs"), proj)
    open(os.path.join(proj, "t.csproj"), "w").write(
        '<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><OutputType>Exe</OutputType>'
        '<TargetFramework>' + os.environ.get("DOTNET_FRAMEWORK", "net8.0") + '</TargetFramework><Nullable>disable</Nullable>'
        '<EnableDefaultCompileItems>false</EnableDefaultCompileItems></PropertyGroup>'
        '<ItemGroup><Compile Include="AzlinSync.cs" /><Compile Include="Program.cs" /></ItemGroup></Project>')
    bad = []
    for f in files(folder, "cs"):
        shutil.copy(f, os.path.join(proj, "Program.cs"))
        cmd = [dotnet, "build", "-nologo", "-v", "q"]
        rc, out = sh(cmd, cwd=proj)
        errors = [l for l in out.splitlines() if " error " in l]
        if rc != 0 or errors:
            bad.append((os.path.basename(f), "\n".join(sorted(set(errors))[:3]) or out.strip()[:300]))
    return bad

def check_d(folder, work):
    ldc = need("ldc2", "dmd")
    gen_d(os.path.join(work, "stub"))
    flags = ["-o-", "-c"] if "ldc" in ldc else ["-o-", "-c"]
    return compile_each(folder, "d", lambda p: sh([ldc] + flags + ["-I" + os.path.join(work, "stub"), p]), work)

def check_crystal(folder, work):
    crystal = need("crystal")
    gen_crystal(os.path.join(work, "stub"))
    rc, out = sh([crystal, "env", "CRYSTAL_PATH"])
    env = dict(os.environ, CRYSTAL_PATH=os.path.join(work, "stub") + os.pathsep + out.strip())
    bad = []
    for f in files(folder, "cr"):
        rc, out = sh([crystal, "build", "--no-codegen", f], env=env)
        if rc != 0:
            bad.append((os.path.basename(f), out.strip()[:300]))
    return bad

def check_haskell(folder, work):
    ghc = need("ghc")
    gen_haskell(os.path.join(work, "stub"))
    bad = []
    for f in files(folder, "hs"):
        rc, out = sh([ghc, "-fno-code", "-i" + os.path.join(work, "stub"), "-outputdir", os.path.join(work, "o"), f])
        if rc != 0:
            bad.append((os.path.basename(f), out.strip()[:300]))
    return bad

def check_pascal(folder, work):
    fpc = need("fpc")
    gen_pascal(os.path.join(work, "stub"))
    out_dir = os.path.join(work, "o")
    os.makedirs(out_dir)
    rc, out = sh([fpc, "-Fu" + out_dir, "-FU" + out_dir, "-Cn", os.path.join(work, "stub", "azlin_sync.pas")], cwd=work)
    if rc != 0:
        raise Skip("fpc does not build the stub: " + out.strip()[-80:])
    bad = []
    for f in files(folder, "pas"):
        target = os.path.join(out_dir, "example.pas")
        shutil.copy(f, target)
        rc, out = sh([fpc, "-Fu" + out_dir, "-FU" + out_dir, "-Fe" + out_dir, "-Cn", target], cwd=work)
        errors = [l for l in out.splitlines() if "Error" in l or "Fatal" in l]
        if errors:
            bad.append((os.path.basename(f), "\n".join(errors[:4])))
    return bad

def check_fortran(folder, work):
    gfortran = need("gfortran")
    gen_fortran(os.path.join(work, "stub"))
    build = os.path.join(work, "o")
    os.makedirs(build)
    rc, out = sh([gfortran, "-ffree-line-length-none", "-c", os.path.join(work, "stub", "azlin_sync.f90")], cwd=build)
    if rc != 0:
        raise Skip("gfortran does not build the stub: " + out.strip()[-80:])
    bad = []
    for f in files(folder, "f90"):
        rc, out = sh([gfortran, "-fsyntax-only", "-Wall", "-I" + build, f])
        if rc != 0 or out.strip():
            bad.append((os.path.basename(f), out.strip()[:300]))
    return bad

CHECKS = {
    "python": strict(["python3", "-c", "import sys; compile(open(sys.argv[1]).read(), sys.argv[1], 'exec')"], "x = 1\n", "py"),
    "node": strict(["node", "--check"], "const x = 1;\n", "js"),
    "ruby": strict(["ruby", "-c"], "x = 1\n", "rb"),
    "lua": strict(["luac", "-p"], "local x = 1\n", "lua"),
    "rust": strict(["rustfmt", "--edition", "2021", "--emit", "stdout"], "fn main() {}\n", "rs"),
    "go": strict(["gofmt", "-e"], "package main\n", "go"),
    "zig": strict(["zig", "ast-check"], "const x = 1;\n", "zig"),
    "swift": strict(["swiftc", "-parse"], "let x = 1\n", "swift"),
    "ocaml": strict(["ocamlfind", "ocamlc", "-stop-after", "parsing", "-c"], "let x = 1\n", "ml"),
    "c": check_c,
    "cpp03": check_cpp("03"), "cpp11": check_cpp("11"), "cpp14": check_cpp("14"),
    "cpp17": check_cpp("17"), "cpp20": check_cpp("20"), "cpp23": check_cpp("23"),
    "java": check_java, "kotlin": check_kotlin, "scala": check_scala, "csharp": check_csharp,
    "d": check_d, "crystal": check_crystal, "haskell": check_haskell,
    "pascal": check_pascal, "fortran": check_fortran,
}

def main():
    if len(sys.argv) < 2:
        print(__doc__)
        return 2
    root = sys.argv[1]
    wanted = sys.argv[2:]
    failures = 0
    for lang in CHECKS:
        if wanted and lang not in wanted:
            continue
        folder = os.path.join(root, lang)
        if not os.path.isdir(folder):
            print(f"{lang:8} missing  no folder {folder}")
            failures += 1
            continue
        with tempfile.TemporaryDirectory(prefix="sync-sdk-") as work:
            try:
                bad = CHECKS[lang](folder, work)
            except Skip as why:
                print(f"{lang:8} skipped  {why}")
                continue
        n = len([f for f in os.listdir(folder) if os.path.isfile(os.path.join(folder, f))])
        if bad:
            failures += len(bad)
            print(f"{lang:8} FAIL     {n - len(bad)}/{n}")
            for name, msg in bad:
                print(f"    {name}: {msg}")
        else:
            print(f"{lang:8} ok       {n}/{n}")
    return 1 if failures else 0

if __name__ == "__main__":
    sys.exit(main())
