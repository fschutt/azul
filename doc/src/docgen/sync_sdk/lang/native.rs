//! The compiled and the functional languages: C, C++, Rust, OCaml, Zig, Go, Pascal, Fortran,
//! Haskell, D and Crystal.
//!
//! Each one reports a failed call in its own way: a tagged result in C, a result wrapper in C++,
//! `Result` in Rust and OCaml, an error union in Zig, a second return value in Go, `Either` in
//! Haskell, an exception in D and Crystal. The printers keep to the idiom of the language and show
//! how the handle or the result is released where the language needs it.

use super::text::{camel, dq, esc, pascal, snake, Code};
use crate::docgen::sync_sdk::model::*;
use std::collections::BTreeSet;

/// The class a `Ret` holds a value of, with `Vec` appended for a list.
fn ret_class(ret: &Ret) -> String {
    match ret {
        Ret::Class(c) => c.clone(),
        Ret::List(c) => format!("{c}Vec"),
        Ret::Unit => "Void".to_string(),
        Ret::Other(t) => t.clone(),
    }
}

fn recv_name(call: &Call) -> &str {
    match &call.recv {
        Recv::Static(t) => t,
        Recv::Var(v) => v,
    }
}

/// True for a class that owns heap data or handles, so that Zig frees it.
fn is_owned(api: &Api, class: &str) -> bool {
    api.class(class).is_some_and(|c| {
        !c.methods.is_empty() || c.fields.iter().any(|f| f.ty == Ty::Str)
    })
}

// ---------------------------------------------------------------------------------------------
// C

fn c_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => format!("AZ_STR({})", dq(s)),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("Az{ty}_{variant}"),
    }
}

fn c_func(call: &Call) -> String {
    format!("Az{}_{}", call.class, camel(&call.method))
}

/// What the C printer knows about the variables made so far.
struct CState {
    /// Variables that are pointers into a result (`const AzX* x`).
    ptrs: BTreeSet<String>,
    counter: usize,
}

fn c_self(st: &CState, call: &Call) -> Option<String> {
    match &call.recv {
        Recv::Static(_) => None,
        Recv::Var(v) => Some(if st.ptrs.contains(v) {
            v.clone()
        } else {
            format!("&{v}")
        }),
    }
}

fn c_call(st: &CState, call: &Call) -> String {
    let mut args: Vec<String> = Vec::new();
    if let Some(s) = c_self(st, call) {
        args.push(s);
    }
    args.extend(call.args.iter().map(c_arg));
    format!("{}({})", c_func(call), args.join(", "))
}

fn c_access(st: &CState, var: &str, field: &str) -> String {
    if st.ptrs.contains(var) {
        format!("{var}->{field}")
    } else {
        format!("{var}.{field}")
    }
}

fn c_say(st: &CState, c: &mut Code, parts: &[Part]) {
    // Text and numbers go through one printf; a string goes through put_string.
    let mut fmt = String::new();
    let mut args: Vec<String> = Vec::new();
    let flush = |c: &mut Code, fmt: &mut String, args: &mut Vec<String>| {
        if !fmt.is_empty() {
            let mut line = format!("printf({}", dq(fmt));
            for a in args.iter() {
                line.push_str(", ");
                line.push_str(a);
            }
            line.push_str(");");
            c.line(&line);
            fmt.clear();
            args.clear();
        }
    };
    for p in parts {
        match p {
            Part::Lit(t) => fmt.push_str(&t.replace('%', "%%")),
            Part::Str { var, field } => {
                flush(c, &mut fmt, &mut args);
                c.line(&format!("put_string(stdout, &{});", c_access(st, var, field)));
            }
            Part::Int { var, field } => {
                fmt.push_str("%llu");
                args.push(format!("(unsigned long long){}", c_access(st, var, field)));
            }
        }
    }
    fmt.push('\n');
    flush(c, &mut fmt, &mut args);
}

fn c_steps(st: &mut CState, c: &mut Code, steps: &[Stmt], results: &mut Vec<(String, String)>) {
    for s in steps {
        match s {
            Stmt::Let { var, call } if call.fallible => {
                let ok = ret_class(&call.ret);
                let res = format!("AzResult{ok}SyncError");
                c.line(&format!("{res} {var}_r = {};", c_call(st, call)));
                c.line(&format!("const Az{ok}* {var};"));
                c.line(&format!(
                    "AZ_LET_OK({res}, &{var}_r, {var}, return fail(&{var}_r.Err.payload.message));"
                ));
                st.ptrs.insert(var.clone());
                results.push((res, format!("{var}_r")));
            }
            Stmt::Let { var, call } => {
                c.line(&format!(
                    "Az{} {var} = {};",
                    ret_class(&call.ret),
                    c_call(st, call)
                ));
                // A list the call returns on its own is freed at the end like a result.
                if let Ret::List(elem) = &call.ret {
                    results.push((format!("Az{elem}Vec"), var.clone()));
                }
            }
            Stmt::Do { call } => {
                st.counter += 1;
                let r = format!("r{}", st.counter);
                let res = "AzResultVoidSyncError";
                c.line(&format!("{res} {r} = {};", c_call(st, call)));
                c.line(&format!(
                    "if ({r}.Err.tag == {res}_Tag_Err) return fail(&{r}.Err.payload.message);"
                ));
                c.line(&format!("{res}_delete(&{r});"));
            }
            Stmt::Each { item, list, elem, body } => {
                let arrow = if st.ptrs.contains(list) { "->" } else { "." };
                c.line(&format!("for (size_t i = 0; i < {list}{arrow}len; i++) {{"));
                c.indent();
                c.line(&format!("const Az{elem}* {item} = &{list}{arrow}ptr[i];"));
                st.ptrs.insert(item.clone());
                c_steps(st, c, body, results);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => c_say(st, c, parts),
        }
    }
}

/// C: a result is a tagged union; `AZ_LET_OK` binds its payload or returns.
pub fn c(_api: &Api, case: &Case) -> String {
    let mut c = Code::new("    ");
    c.line("#include \"azul.h\"");
    c.line("#include <stdio.h>");
    c.blank();
    c.line("static void put_string(FILE* out, const AzString* s) {");
    c.indent();
    c.line("AzU8Vec text = AzString_toCStr(s);");
    c.line("fputs((const char*)text.ptr, out);");
    c.line("AzU8Vec_delete(&text);");
    c.dedent();
    c.line("}");
    c.blank();
    c.line("static int fail(const AzString* message) {");
    c.indent();
    c.line("fputs(\"sync error: \", stderr);");
    c.line("put_string(stderr, message);");
    c.line("fputc('\\n', stderr);");
    c.line("return 1;");
    c.dedent();
    c.line("}");
    c.blank();
    c.line("int main(void) {");
    c.indent();
    let mut st = CState {
        ptrs: BTreeSet::new(),
        counter: 0,
    };
    let mut results = Vec::new();
    c_steps(&mut st, &mut c, &case.steps, &mut results);
    for (res, var) in results.iter().rev() {
        c.line(&format!("{res}_delete(&{var});"));
    }
    c.line("return 0;");
    c.dedent();
    c.line("}");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// C++

/// The C++ standards the page offers.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Std {
    Cpp03,
    Cpp11,
    Cpp14,
    Cpp17,
    Cpp20,
    Cpp23,
}

impl Std {
    fn number(self) -> &'static str {
        match self {
            Std::Cpp03 => "03",
            Std::Cpp11 => "11",
            Std::Cpp14 => "14",
            Std::Cpp17 => "17",
            Std::Cpp20 => "20",
            Std::Cpp23 => "23",
        }
    }
}

fn cpp_arg(std: Std, a: &Arg) -> String {
    match a {
        Arg::Str(s) if std >= Std::Cpp17 => format!("{}sv", dq(s)),
        Arg::Str(s) => format!("String({})", dq(s)),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("{ty}::{variant}"),
    }
}

fn cpp_call(std: Std, call: &Call, arrow: &BTreeSet<String>) -> String {
    let args: Vec<String> = call.args.iter().map(|a| cpp_arg(std, a)).collect();
    let name = &call.method;
    match &call.recv {
        Recv::Static(t) => format!("{t}::{name}({})", args.join(", ")),
        Recv::Var(v) => {
            let op = if arrow.contains(v) { "->" } else { "." };
            format!("{v}{op}{name}({})", args.join(", "))
        }
    }
}

fn cpp_say(std: Std, parts: &[Part], arrow: &BTreeSet<String>) -> String {
    let _ = std;
    let mut s = String::from("std::cout");
    for p in parts {
        match p {
            Part::Lit(t) => s.push_str(&format!(" << {}", dq(t))),
            Part::Str { var, field } => {
                let op = if arrow.contains(var) { "->" } else { "." };
                s.push_str(&format!(" << {var}{op}get_{field}().c_str()"));
            }
            Part::Int { var, field } => {
                let op = if arrow.contains(var) { "->" } else { "." };
                s.push_str(&format!(" << {var}{op}get_{field}()"));
            }
        }
    }
    s.push_str(" << \"\\n\";");
    s
}

fn cpp_steps(
    std: Std,
    c: &mut Code,
    steps: &[Stmt],
    arrow: &mut BTreeSet<String>,
    counter: &mut usize,
) {
    for s in steps {
        match s {
            Stmt::Let { var, call } if call.fallible => {
                let ty = ret_class(&call.ret);
                let text = cpp_call(std, call, arrow);
                if std == Std::Cpp23 {
                    c.line(&format!("auto {var} = {text}.toStdExpected();"));
                    c.line(&format!(
                        "if (!{var}) {{ std::cerr << \"sync error\\n\"; return 1; }}"
                    ));
                    arrow.insert(var.clone());
                } else if std == Std::Cpp03 {
                    c.line(&format!("Result{ty}SyncError {var}_r = {text};"));
                    c.line(&format!(
                        "if ({var}_r.isErr()) {{ std::cerr << \"sync error\\n\"; return 1; }}"
                    ));
                    c.line(&format!("{ty} {var} = {var}_r.unwrap();"));
                } else {
                    c.line(&format!("auto {var}_r = {text};"));
                    c.line(&format!(
                        "if (!{var}_r) {{ std::cerr << \"sync error\\n\"; return 1; }}"
                    ));
                    c.line(&format!("auto {var} = std::move({var}_r).unwrap();"));
                }
            }
            Stmt::Let { var, call } => {
                let ty = ret_class(&call.ret);
                let text = cpp_call(std, call, arrow);
                if std == Std::Cpp03 {
                    c.line(&format!("{ty} {var} = {text};"));
                } else {
                    c.line(&format!("auto {var} = {text};"));
                }
            }
            Stmt::Do { call } => {
                *counter += 1;
                let r = format!("r{counter}");
                let text = cpp_call(std, call, arrow);
                if std == Std::Cpp23 {
                    c.line(&format!("auto {r} = {text}.toStdExpected();"));
                    c.line(&format!(
                        "if (!{r}) {{ std::cerr << \"sync error\\n\"; return 1; }}"
                    ));
                } else if std == Std::Cpp03 {
                    c.line(&format!("ResultVoidSyncError {r} = {text};"));
                    c.line(&format!(
                        "if ({r}.isErr()) {{ std::cerr << \"sync error\\n\"; return 1; }}"
                    ));
                } else {
                    c.line(&format!("auto {r} = {text};"));
                    c.line(&format!(
                        "if (!{r}) {{ std::cerr << \"sync error\\n\"; return 1; }}"
                    ));
                }
            }
            Stmt::Each { item, list, elem, body } => {
                let op = if arrow.contains(list) { "->" } else { "." };
                if std >= Std::Cpp20 {
                    c.line(&format!("for (const auto& {item} : {list}{op}toSpan()) {{"));
                } else if std == Std::Cpp03 {
                    c.line(&format!(
                        "for (size_t i = 0; i < {list}{op}len(); ++i) {{"
                    ));
                } else {
                    c.line(&format!(
                        "for (size_t i = 0; i < {list}{op}len(); ++i) {{"
                    ));
                }
                c.indent();
                if std < Std::Cpp20 {
                    if std == Std::Cpp03 {
                        c.line(&format!("const {elem}& {item} = {list}{op}at(i);"));
                    } else {
                        c.line(&format!("const auto& {item} = {list}{op}at(i);"));
                    }
                }
                cpp_steps(std, c, body, arrow, counter);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => c.line(&cpp_say(std, parts, arrow)),
        }
    }
}

fn cpp_program(std: Std, case: &Case) -> String {
    let mut c = Code::new("    ");
    c.line(&format!("#include \"azul{}.hpp\"", std.number()));
    c.line("#include <iostream>");
    if std == Std::Cpp23 {
        c.line("#include <expected>");
    }
    c.blank();
    c.line("using namespace azul;");
    if std >= Std::Cpp17 {
        c.line("using namespace std::string_view_literals;");
    }
    c.blank();
    c.line("int main() {");
    c.indent();
    let mut arrow = BTreeSet::new();
    let mut counter = 0;
    cpp_steps(std, &mut c, &case.steps, &mut arrow, &mut counter);
    c.line("return 0;");
    c.dedent();
    c.line("}");
    c.finish()
}

/// C++03: no `auto`, no move; a result wrapper tests with `isErr()`.
pub fn cpp03(_api: &Api, case: &Case) -> String {
    cpp_program(Std::Cpp03, case)
}

/// C++11: `auto` and move semantics; a result wrapper tests with `!result`.
pub fn cpp11(_api: &Api, case: &Case) -> String {
    cpp_program(Std::Cpp11, case)
}

/// C++14: as C++11.
pub fn cpp14(_api: &Api, case: &Case) -> String {
    cpp_program(Std::Cpp14, case)
}

/// C++17: `std::string_view` arguments.
pub fn cpp17(_api: &Api, case: &Case) -> String {
    cpp_program(Std::Cpp17, case)
}

/// C++20: a list gives a `std::span`.
pub fn cpp20(_api: &Api, case: &Case) -> String {
    cpp_program(Std::Cpp20, case)
}

/// C++23: a result converts into a `std::expected`.
pub fn cpp23(_api: &Api, case: &Case) -> String {
    cpp_program(Std::Cpp23, case)
}

// ---------------------------------------------------------------------------------------------
// Rust

fn rs_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => dq(s),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("{ty}::{variant}"),
    }
}

fn rs_call(call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(rs_arg).collect();
    let name = &call.method;
    let text = match &call.recv {
        Recv::Static(t) => format!("{t}::{name}({})", args.join(", ")),
        Recv::Var(v) => format!("{v}.{name}({})", args.join(", ")),
    };
    if call.fallible {
        format!("{text}.into_result()?")
    } else {
        text
    }
}

fn rs_say(parts: &[Part]) -> String {
    let mut fmt = String::new();
    let mut args = Vec::new();
    for p in parts {
        match p {
            Part::Lit(t) => fmt.push_str(&esc(t).replace('{', "{{").replace('}', "}}")),
            Part::Str { var, field } => {
                fmt.push_str("{}");
                args.push(format!("{var}.{field}.as_str()"));
            }
            Part::Int { var, field } => {
                fmt.push_str("{}");
                args.push(format!("{var}.{field}"));
            }
        }
    }
    format!("println!(\"{fmt}\", {});", args.join(", "))
}

fn rs_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => c.line(&format!("let {var} = {};", rs_call(call))),
            Stmt::Do { call } => c.line(&format!("{};", rs_call(call))),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("for {item} in {list}.iter() {{"));
                c.indent();
                rs_steps(c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => c.line(&rs_say(parts)),
        }
    }
}

/// Rust: a result converts with `into_result()`, and `?` hands the error to `main`.
pub fn rust(_api: &Api, case: &Case) -> String {
    let mut c = Code::new("    ");
    c.line("use azul::prelude::*;");
    c.blank();
    c.line("fn main() -> Result<(), SyncError> {");
    c.indent();
    rs_steps(&mut c, &case.steps);
    c.line("Ok(())");
    c.dedent();
    c.line("}");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// OCaml

fn ml_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => dq(s),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("Azul.{ty}.{variant}"),
    }
}

fn ml_call(call: &Call) -> String {
    let mut parts = Vec::new();
    match &call.recv {
        Recv::Static(t) => parts.push(format!("Azul.{t}.{}", call.method)),
        Recv::Var(v) => {
            parts.push(format!("Azul.{}.{}", call.class, call.method));
            parts.push(v.clone());
        }
    }
    parts.extend(call.args.iter().map(ml_arg));
    parts.join(" ")
}

/// The module of the class a variable holds, for the getter of a field.
fn ml_getters(case_steps: &[Stmt]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    fn walk(steps: &[Stmt], out: &mut Vec<(String, String)>) {
        for s in steps {
            match s {
                Stmt::Let { var, call } => {
                    if let Ret::Class(c) = &call.ret {
                        out.push((var.clone(), c.clone()));
                    }
                }
                Stmt::Each { item, elem, body, .. } => {
                    out.push((item.clone(), elem.clone()));
                    walk(body, out);
                }
                _ => {}
            }
        }
    }
    walk(case_steps, &mut out);
    out
}

fn ml_say_typed(parts: &[Part], types: &[(String, String)]) -> String {
    let class_of = |var: &str| {
        types
            .iter()
            .find(|(v, _)| v == var)
            .map(|(_, c)| c.clone())
            .unwrap_or_default()
    };
    let mut fmt = String::new();
    let mut args = Vec::new();
    for p in parts {
        match p {
            Part::Lit(t) => fmt.push_str(&esc(t).replace('%', "%%")),
            Part::Str { var, field } => {
                fmt.push_str("%s");
                args.push(format!("(Azul.{}.get_{field} {var})", class_of(var)));
            }
            Part::Int { var, field } => {
                fmt.push_str("%d");
                args.push(format!("(Azul.{}.get_{field} {var})", class_of(var)));
            }
        }
    }
    format!("Printf.printf \"{fmt}\\n\" {}", args.join(" "))
}

fn ml_steps(c: &mut Code, steps: &[Stmt], types: &[(String, String)]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } if call.fallible => {
                c.line(&format!("let* {var} = {} in", ml_call(call)));
            }
            Stmt::Let { var, call } => c.line(&format!("let {var} = {} in", ml_call(call))),
            Stmt::Do { call } => c.line(&format!("let* () = {} in", ml_call(call))),
            Stmt::Each { item, list, elem, body } => {
                c.line(&format!("List.iter (fun {item} ->"));
                c.indent();
                ml_steps(c, body, types);
                c.line("()");
                c.dedent();
                c.line(&format!(") (Azul.{elem}Vec.to_list {list});"));
            }
            Stmt::Say { parts } => c.line(&format!("{};", ml_say_typed(parts, types))),
        }
    }
}

/// OCaml: a failing call returns a `result`; `let*` chains them.
pub fn ocaml(_api: &Api, case: &Case) -> String {
    let types = ml_getters(&case.steps);
    let mut c = Code::new("  ");
    c.line("let ( let* ) = Result.bind");
    c.blank();
    c.line("let run () =");
    c.indent();
    ml_steps(&mut c, &case.steps, &types);
    c.line("Ok ()");
    c.dedent();
    c.blank();
    c.line("let () =");
    c.indent();
    c.line("match run () with");
    c.line("| Ok () -> ()");
    c.line("| Error err ->");
    c.indent();
    c.line("prerr_endline (\"sync error: \" ^ Azul.SyncError.get_message err)");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// Zig

fn zig_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => dq(s),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("azul.{ty}.{variant}"),
    }
}

fn zig_call(call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(zig_arg).collect();
    let name = camel(&call.method);
    let text = match &call.recv {
        Recv::Static(t) => format!("azul.{t}.{name}({})", args.join(", ")),
        Recv::Var(v) => format!("{v}.{name}({})", args.join(", ")),
    };
    if call.fallible {
        format!("try {text}")
    } else {
        text
    }
}

fn zig_say(c: &mut Code, parts: &[Part]) {
    let mut fmt = String::new();
    let mut args = Vec::new();
    for p in parts {
        match p {
            Part::Lit(t) => fmt.push_str(&esc(t).replace('{', "{{").replace('}', "}}")),
            Part::Str { var, field } => {
                let local = format!("{var}_{field}");
                c.line(&format!(
                    "const {local} = try {var}.get{}(alloc);",
                    pascal(field)
                ));
                c.line(&format!("defer alloc.free({local});"));
                fmt.push_str("{s}");
                args.push(local);
            }
            Part::Int { var, field } => {
                fmt.push_str("{d}");
                args.push(format!("{var}.get{}()", pascal(field)));
            }
        }
    }
    c.line(&format!(
        "std.debug.print(\"{fmt}\\n\", .{{ {} }});",
        args.join(", ")
    ));
}

fn zig_steps(api: &Api, c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => {
                let owned = matches!(&call.ret, Ret::Class(k) if is_owned(api, k))
                    || matches!(&call.ret, Ret::List(_));
                c.line(&format!(
                    "{} {var} = {};",
                    if owned { "var" } else { "const" },
                    zig_call(call)
                ));
                if owned {
                    c.line(&format!("defer {var}.deinit();"));
                }
            }
            Stmt::Do { call } => c.line(&format!("{};", zig_call(call))),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("for ({list}.slice()) |{item}| {{"));
                c.indent();
                zig_steps(api, c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => zig_say(c, parts),
        }
    }
}

fn has_str_part(steps: &[Stmt]) -> bool {
    steps.iter().any(|s| match s {
        Stmt::Say { parts } => parts.iter().any(|p| matches!(p, Part::Str { .. })),
        Stmt::Each { body, .. } => has_str_part(body),
        _ => false,
    })
}

/// Zig: a failing call returns an error union, so every such call is written with `try`.
pub fn zig(api: &Api, case: &Case) -> String {
    let mut c = Code::new("    ");
    c.line("const std = @import(\"std\");");
    c.line("const azul = @import(\"azul.zig\");");
    c.blank();
    c.line("fn run() !void {");
    c.indent();
    if has_str_part(&case.steps) {
        c.line("const alloc = std.heap.page_allocator;");
    }
    zig_steps(api, &mut c, &case.steps);
    c.dedent();
    c.line("}");
    c.blank();
    c.line("pub fn main() void {");
    c.indent();
    c.line("run() catch |err| {");
    c.indent();
    c.line("std.debug.print(\"sync error: {s}\\n\", .{@errorName(err)});");
    c.line("std.process.exit(1);");
    c.dedent();
    c.line("};");
    c.dedent();
    c.line("}");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// Go

fn go_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => format!("azul.Str({})", dq(s)),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("azul.{ty}_{variant}"),
    }
}

fn go_call(call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(go_arg).collect();
    match &call.recv {
        Recv::Static(t) => format!(
            "azul.{t}{}({})",
            pascal(&call.method),
            args.join(", ")
        ),
        Recv::Var(v) => format!("{v}.{}({})", pascal(&call.method), args.join(", ")),
    }
}

fn go_say(parts: &[Part]) -> String {
    let mut fmt = String::new();
    let mut args = Vec::new();
    for p in parts {
        match p {
            Part::Lit(t) => fmt.push_str(&esc(t).replace('%', "%%")),
            Part::Str { var, field } => {
                fmt.push_str("%s");
                args.push(format!("{var}.Get{}()", pascal(field)));
            }
            Part::Int { var, field } => {
                fmt.push_str("%d");
                args.push(format!("{var}.Get{}()", pascal(field)));
            }
        }
    }
    format!("fmt.Printf(\"{fmt}\\n\", {})", args.join(", "))
}

fn go_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } if call.fallible => {
                c.line(&format!("{var}, err := {}", go_call(call)));
                c.line("if err != nil {");
                c.indent();
                c.line("return err");
                c.dedent();
                c.line("}");
            }
            Stmt::Let { var, call } => c.line(&format!("{var} := {}", go_call(call))),
            Stmt::Do { call } => {
                c.line(&format!("if err := {}; err != nil {{", go_call(call)));
                c.indent();
                c.line("return err");
                c.dedent();
                c.line("}");
            }
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("for _, {item} := range {list}.ToSlice() {{"));
                c.indent();
                go_steps(c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => c.line(&go_say(parts)),
        }
    }
}

/// Go: a failing call gives the value and an error, checked right after the call.
pub fn go(_api: &Api, case: &Case) -> String {
    let mut c = Code::new("\t");
    c.line("package main");
    c.blank();
    c.line("import (");
    c.indent();
    c.line("\"fmt\"");
    c.line("\"os\"");
    c.blank();
    c.line("azul \"azul.rs/ui/go\"");
    c.dedent();
    c.line(")");
    c.blank();
    c.line("func run() error {");
    c.indent();
    go_steps(&mut c, &case.steps);
    c.line("return nil");
    c.dedent();
    c.line("}");
    c.blank();
    c.line("func main() {");
    c.indent();
    c.line("if err := azul.LoadLibrary(\"\"); err != nil {");
    c.indent();
    c.line("panic(err)");
    c.dedent();
    c.line("}");
    c.line("if err := run(); err != nil {");
    c.indent();
    c.line("fmt.Fprintln(os.Stderr, \"sync error:\", err)");
    c.line("os.Exit(1)");
    c.dedent();
    c.line("}");
    c.dedent();
    c.line("}");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// Pascal

fn pas_str(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn pas_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => format!("azul_string_from({})", pas_str(s)),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("TAz{ty}_{variant}"),
    }
}

fn pas_call(call: &Call) -> String {
    let mut args: Vec<String> = Vec::new();
    if let Recv::Var(v) = &call.recv {
        args.push(format!("@{}", pascal(v)));
    }
    args.extend(call.args.iter().map(pas_arg));
    format!("Az{}_{}({})", call.class, camel(&call.method), args.join(", "))
}

/// The variables a Pascal program declares, as (name, type).
fn pas_decls(steps: &[Stmt], out: &mut Vec<(String, String)>, counter: &mut usize) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => {
                let name = pascal(var);
                let ok = ret_class(&call.ret);
                if call.fallible {
                    out.push((format!("{name}R"), format!("TAzResult{ok}SyncError")));
                }
                out.push((name, format!("TAz{ok}")));
            }
            Stmt::Do { .. } => {
                *counter += 1;
                out.push((format!("R{counter}"), "TAzResultVoidSyncError".to_string()));
                out.push(("Err".to_string(), "TAzSyncError".to_string()));
            }
            Stmt::Each { item, elem, body, .. } => {
                out.push(("I".to_string(), "Integer".to_string()));
                out.push((pascal(item), format!("TAz{elem}")));
                pas_decls(body, out, counter);
            }
            Stmt::Say { .. } => {}
        }
    }
}

fn pas_steps(c: &mut Code, steps: &[Stmt], counter: &mut usize, results: &mut Vec<(String, String)>) {
    for s in steps {
        match s {
            Stmt::Let { var, call } if call.fallible => {
                let name = pascal(var);
                let ok = ret_class(&call.ret);
                c.line(&format!("{name}R := {};", pas_call(call)));
                c.line(&format!(
                    "if not AzTryGetOk({name}R, {name}) then raise Exception.Create({});",
                    pas_str(&format!("{} failed", call.method))
                ));
                results.push((format!("AzResult{ok}SyncError"), format!("{name}R")));
            }
            Stmt::Let { var, call } => {
                c.line(&format!("{} := {};", pascal(var), pas_call(call)));
                // A list the call returns on its own is freed at the end like a result.
                if let Ret::List(elem) = &call.ret {
                    results.push((format!("Az{elem}Vec"), pascal(var)));
                }
            }
            Stmt::Do { call } => {
                *counter += 1;
                let r = format!("R{counter}");
                c.line(&format!("{r} := {};", pas_call(call)));
                c.line(&format!(
                    "if AzTryGetErr({r}, Err) then raise Exception.Create(azul_string_to(Err.message));"
                ));
                c.line(&format!("AzResultVoidSyncError_delete(@{r});"));
            }
            Stmt::Each { item, list, body, .. } => {
                let item = pascal(item);
                c.line(&format!("for I := 0 to {}.len - 1 do", pascal(list)));
                c.line("begin");
                c.indent();
                c.line(&format!("{item} := {}.ptr[I];", pascal(list)));
                pas_steps(c, body, counter, results);
                c.dedent();
                c.line("end;");
            }
            Stmt::Say { parts } => {
                let items: Vec<String> = parts
                    .iter()
                    .map(|p| match p {
                        Part::Lit(t) => pas_str(t),
                        Part::Str { var, field } => {
                            format!("azul_string_to({}.{field})", pascal(var))
                        }
                        Part::Int { var, field } => format!("{}.{field}", pascal(var)),
                    })
                    .collect();
                c.line(&format!("WriteLn({});", items.join(", ")));
            }
        }
    }
}

/// Pascal: a result splits with `AzTryGetOk`; a failure raises an exception.
pub fn object_pascal(_api: &Api, case: &Case) -> String {
    let mut decls = Vec::new();
    let mut counter = 0;
    pas_decls(&case.steps, &mut decls, &mut counter);
    // one declaration per name, in the order of first use
    let mut seen = BTreeSet::new();
    decls.retain(|(n, _)| seen.insert(n.clone()));
    let mut c = Code::new("  ");
    c.line("program Example;");
    c.blank();
    c.line("{$mode delphi}");
    c.line("{$POINTERMATH ON}");
    c.blank();
    c.line("uses");
    c.indent();
    c.line("SysUtils, Azul;");
    c.dedent();
    c.blank();
    c.line("var");
    c.indent();
    for (n, t) in &decls {
        c.line(&format!("{n}: {t};"));
    }
    c.dedent();
    c.line("begin");
    c.indent();
    c.line("try");
    c.indent();
    let mut counter = 0;
    let mut results = Vec::new();
    pas_steps(&mut c, &case.steps, &mut counter, &mut results);
    for (res, var) in results.iter().rev() {
        c.line(&format!("{res}_delete(@{var});"));
    }
    c.dedent();
    c.line("except");
    c.indent();
    c.line("on E: Exception do");
    c.indent();
    c.line("WriteLn(ErrOutput, 'sync error: ', E.Message);");
    c.dedent();
    c.dedent();
    c.line("end;");
    c.dedent();
    c.line("end.");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// Fortran

fn f_str(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn f_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => f_str(s),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("{ty}_{variant}"),
    }
}

fn f_call(call: &Call) -> String {
    let mut args: Vec<String> = Vec::new();
    if let Recv::Var(v) = &call.recv {
        args.push(v.clone());
    }
    args.extend(call.args.iter().map(f_arg));
    format!("{}_{}({})", snake(&call.class), call.method, args.join(", "))
}

fn f_decls(steps: &[Stmt], out: &mut Vec<(String, String)>, counter: &mut usize) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => {
                let ok = ret_class(&call.ret);
                if call.fallible {
                    out.push((
                        format!("{var}_r"),
                        format!("type(AzResult{ok}SyncError), target"),
                    ));
                }
                out.push((var.clone(), format!("type(Az{ok})")));
            }
            Stmt::Do { .. } => {
                *counter += 1;
                out.push((
                    format!("r{counter}"),
                    "type(AzResultVoidSyncError), target".to_string(),
                ));
                out.push(("err".to_string(), "type(AzSyncError)".to_string()));
            }
            Stmt::Each { item, elem, body, .. } => {
                out.push(("i".to_string(), "integer".to_string()));
                out.push((item.clone(), format!("type(Az{elem})")));
                f_decls(body, out, counter);
            }
            Stmt::Say { .. } => {}
        }
    }
}

fn f_steps(c: &mut Code, steps: &[Stmt], counter: &mut usize) {
    for s in steps {
        match s {
            Stmt::Let { var, call } if call.fallible => {
                c.line(&format!("{var}_r = {}", f_call(call)));
                c.line(&format!(
                    "if (.not. azul_try_get_ok({var}_r, {var})) error stop {}",
                    f_str(&format!("{} failed", call.method))
                ));
            }
            Stmt::Let { var, call } => c.line(&format!("{var} = {}", f_call(call))),
            Stmt::Do { call } => {
                *counter += 1;
                let r = format!("r{counter}");
                c.line(&format!("{r} = {}", f_call(call)));
                c.line(&format!(
                    "if (azul_try_get_err({r}, err)) error stop {}",
                    f_str(&format!("{} failed", call.method))
                ));
            }
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("do i = 0, azul_vec_len({list}) - 1"));
                c.indent();
                c.line(&format!("{item} = azul_vec_get({list}, i)"));
                f_steps(c, body, counter);
                c.dedent();
                c.line("end do");
            }
            Stmt::Say { parts } => {
                let mut fmt = Vec::new();
                let mut args = Vec::new();
                for p in parts {
                    match p {
                        Part::Lit(t) => {
                            fmt.push("A".to_string());
                            args.push(f_str(t));
                        }
                        Part::Str { var, field } => {
                            fmt.push("A".to_string());
                            args.push(format!("azul_string_value({var}%{field})"));
                        }
                        Part::Int { var, field } => {
                            fmt.push("I0".to_string());
                            args.push(format!("{var}%{field}"));
                        }
                    }
                }
                c.line(&format!("print '({})', &", fmt.join(",")));
                c.indent();
                let last = args.len().saturating_sub(1);
                for (i, a) in args.iter().enumerate() {
                    c.line(&format!("{a}{}", if i == last { "" } else { ", &" }));
                }
                c.dedent();
            }
        }
    }
}

/// Fortran: a result splits with `azul_try_get_ok`; a failure stops the program.
pub fn fortran(_api: &Api, case: &Case) -> String {
    let mut decls = Vec::new();
    let mut counter = 0;
    f_decls(&case.steps, &mut decls, &mut counter);
    let mut seen = BTreeSet::new();
    decls.retain(|(n, _)| seen.insert(n.clone()));
    let mut c = Code::new("  ");
    c.line("program example");
    c.indent();
    c.line("use azul");
    c.line("implicit none");
    c.blank();
    for (n, t) in &decls {
        c.line(&format!("{t} :: {n}"));
    }
    c.blank();
    let mut counter = 0;
    f_steps(&mut c, &case.steps, &mut counter);
    c.dedent();
    c.line("end program example");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// Haskell

fn hs_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => dq(s),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("{ty}_{variant}"),
    }
}

fn hs_call(call: &Call) -> String {
    let mut parts = vec![format!("{}.{}", call.class, camel(&call.method))];
    if let Recv::Var(v) = &call.recv {
        parts.push(v.clone());
    }
    parts.extend(call.args.iter().map(hs_arg));
    parts.join(" ")
}

fn hs_steps(c: &mut Code, steps: &[Stmt], in_except: bool, types: &[(String, String)]) {
    let lift = |text: String| {
        if in_except {
            format!("liftIO ({text})")
        } else {
            text
        }
    };
    for s in steps {
        match s {
            Stmt::Let { var, call } if call.fallible && in_except => {
                c.line(&format!("{var} <- ExceptT ({})", hs_call(call)));
            }
            Stmt::Let { var, call } => c.line(&format!("{var} <- {}", lift(hs_call(call)))),
            Stmt::Do { call } if in_except => {
                c.line(&format!("ExceptT ({})", hs_call(call)));
            }
            Stmt::Do { call } => c.line(&hs_call(call)),
            Stmt::Each { item, list, elem, body } => {
                let list_name = format!("{list}List");
                c.line(&format!(
                    "{list_name} <- {}",
                    lift(format!("{}VecToList {list}", camel(&snake(elem))))
                ));
                let header = format!("forM_ {list_name} $ \\{item} -> do");
                c.line(&if in_except {
                    format!("liftIO $ {header}")
                } else {
                    header
                });
                c.indent();
                hs_steps(c, body, false, types);
                c.dedent();
            }
            Stmt::Say { parts } => {
                let class_of = |var: &str| {
                    types
                        .iter()
                        .find(|(v, _)| v == var)
                        .map(|(_, k)| k.clone())
                        .unwrap_or_default()
                };
                let mut items = Vec::new();
                for p in parts {
                    match p {
                        Part::Lit(t) => items.push(dq(t)),
                        Part::Str { var, field } => {
                            let local = format!("{var}{}", pascal(field));
                            c.line(&format!(
                                "{local} <- {}",
                                lift(format!("{}.get{} {var}", class_of(var), pascal(field)))
                            ));
                            items.push(local);
                        }
                        Part::Int { var, field } => {
                            let local = format!("{var}{}", pascal(field));
                            c.line(&format!(
                                "{local} <- {}",
                                lift(format!("{}.get{} {var}", class_of(var), pascal(field)))
                            ));
                            items.push(format!("show {local}"));
                        }
                    }
                }
                c.line(&lift(format!("putStrLn ({})", items.join(" ++ "))));
            }
        }
    }
}

fn hs_modules(steps: &[Stmt], out: &mut BTreeSet<String>) {
    for s in steps {
        match s {
            Stmt::Let { call, .. } | Stmt::Do { call } => {
                out.insert(call.class.clone());
                if let Ret::Class(c) = &call.ret {
                    out.insert(c.clone());
                }
            }
            Stmt::Each { elem, body, .. } => {
                out.insert(elem.clone());
                hs_modules(body, out);
            }
            Stmt::Say { .. } => {}
        }
    }
}

/// Haskell: a failing call returns an `Either`; `ExceptT` chains them.
pub fn haskell(_api: &Api, case: &Case) -> String {
    let types = ml_getters(&case.steps);
    let mut mods = BTreeSet::new();
    hs_modules(&case.steps, &mut mods);
    let uses_each = case.steps.iter().any(|s| matches!(s, Stmt::Each { .. }));
    let mut c = Code::new("  ");
    c.line("module Main where");
    c.blank();
    c.line("import Azul");
    for m in &mods {
        c.line(&format!("import qualified Azul.{m} as {m}"));
    }
    c.line("import Control.Monad.IO.Class (liftIO)");
    c.line("import Control.Monad.Trans.Except (ExceptT (..), runExceptT)");
    if uses_each {
        c.line("import Control.Monad (forM_)");
    }
    c.line("import System.IO (hPutStrLn, stderr)");
    c.blank();
    c.line("run :: IO (Either SyncError ())");
    c.line("run = runExceptT $ do");
    c.indent();
    hs_steps(&mut c, &case.steps, true, &types);
    c.line("pure ()");
    c.dedent();
    c.blank();
    c.line("main :: IO ()");
    c.line("main = run >>= either (\\_ -> hPutStrLn stderr \"sync error\") pure");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// D

fn d_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => dq(s),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => {
            let mut chars = variant.chars();
            let first = chars.next().map(|c| c.to_ascii_lowercase()).unwrap_or('x');
            format!("{ty}.{first}{}", chars.as_str())
        }
    }
}

fn d_call(call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(d_arg).collect();
    format!("{}.{}({})", recv_name(call), camel(&call.method), args.join(", "))
}

fn d_say(parts: &[Part]) -> String {
    let items: Vec<String> = parts
        .iter()
        .map(|p| match p {
            Part::Lit(t) => dq(t),
            Part::Str { var, field } | Part::Int { var, field } => {
                format!("{var}.{}", camel(field))
            }
        })
        .collect();
    format!("writeln({});", items.join(", "))
}

fn d_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => c.line(&format!("auto {var} = {};", d_call(call))),
            Stmt::Do { call } => c.line(&format!("{};", d_call(call))),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("foreach ({item}; {list})"));
                c.line("{");
                c.indent();
                d_steps(c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => c.line(&d_say(parts)),
        }
    }
}

/// D: a failing call throws `ResultException`.
pub fn d(_api: &Api, case: &Case) -> String {
    let mut c = Code::new("    ");
    c.line("import azul;");
    c.line("import std.stdio : stderr, writeln;");
    c.blank();
    c.line("void main()");
    c.line("{");
    c.indent();
    c.line("try");
    c.line("{");
    c.indent();
    d_steps(&mut c, &case.steps);
    c.dedent();
    c.line("}");
    c.line("catch (Exception err)");
    c.line("{");
    c.indent();
    c.line("stderr.writeln(\"sync error: \", err.msg);");
    c.dedent();
    c.line("}");
    c.dedent();
    c.line("}");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// Crystal

fn cr_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => format!("\"{}\"", esc(s).replace('#', "\\#")),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("Azul::{ty}::{variant}"),
    }
}

fn cr_call(call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(cr_arg).collect();
    let recv = match &call.recv {
        Recv::Static(t) => format!("Azul::{t}"),
        Recv::Var(v) => v.clone(),
    };
    format!("{recv}.{}({})", call.method, args.join(", "))
}

fn cr_say(parts: &[Part]) -> String {
    let mut s = String::from("puts \"");
    for p in parts {
        match p {
            Part::Lit(t) => s.push_str(&esc(t).replace('#', "\\#")),
            Part::Str { var, field } | Part::Int { var, field } => {
                s.push_str(&format!("#{{{var}.{field}}}"));
            }
        }
    }
    s.push('"');
    s
}

fn cr_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => c.line(&format!("{var} = {}", cr_call(call))),
            Stmt::Do { call } => c.line(&cr_call(call)),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("{list}.each do |{item}|"));
                c.indent();
                cr_steps(c, body);
                c.dedent();
                c.line("end");
            }
            Stmt::Say { parts } => c.line(&cr_say(parts)),
        }
    }
}

/// Crystal: a failing call raises `Azul::ResultError`.
pub fn crystal(_api: &Api, case: &Case) -> String {
    let mut c = Code::new("  ");
    c.line("require \"azul\"");
    c.blank();
    c.line("begin");
    c.indent();
    cr_steps(&mut c, &case.steps);
    c.dedent();
    c.line("rescue err : Azul::ResultError(Azul::SyncError)");
    c.indent();
    c.line("STDERR.puts \"sync error: #{err.message}\"");
    c.dedent();
    c.line("end");
    c.finish()
}
