//! The compiled and the functional languages: C, C++, Rust, OCaml, Zig, Go, Pascal, Fortran,
//! Haskell, D and Crystal.
//!
//! Each one reports a failed call in its own way: a tagged result in C, a result wrapper in C++,
//! `Result` in Rust and OCaml, an error union in Zig, a second return value in Go, `Either` in
//! Haskell, an exception in D and Crystal. The printers keep to the idiom of the language and show
//! how the handle or the result is released where the language needs it.

use super::text::{camel, dq, esc, groups, pascal, snake, split_call, Code};
use super::{LIBRARY, LIBRARY_PASCAL};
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
    // The pieces of the format string: the text up to a `%`, then the `PRIu64` that follows it.
    let mut pieces: Vec<String> = Vec::new();
    let mut text = String::new();
    let mut args: Vec<String> = Vec::new();
    let flush = |c: &mut Code, pieces: &mut Vec<String>, text: &mut String, args: &mut Vec<String>| {
        if !text.is_empty() || !pieces.is_empty() {
            if !text.is_empty() {
                pieces.push(format!("\"{text}\""));
            }
            c.format_call("printf(", pieces, args, ");", true, false);
            pieces.clear();
            text.clear();
            args.clear();
        }
    };
    for p in parts {
        match p {
            Part::Lit(t) => text.push_str(&esc(&t.replace('%', "%%"))),
            Part::Str { var, field } => {
                flush(c, &mut pieces, &mut text, &mut args);
                c.line(&format!("put_string(&{});", c_access(st, var, field)));
            }
            Part::Int { var, field } => {
                pieces.push(format!("\"{text}%\" PRIu64"));
                text.clear();
                args.push(c_access(st, var, field));
            }
        }
    }
    text.push_str("\\n");
    flush(c, &mut pieces, &mut text, &mut args);
}

fn c_steps(st: &mut CState, c: &mut Code, steps: &[Stmt], results: &mut Vec<(String, String)>) {
    for s in steps {
        match s {
            Stmt::Let { var, call } if call.fallible => {
                let ok = ret_class(&call.ret);
                let res = format!("AzResult{ok}SyncError");
                c.assign(&format!("{res} {var}_r ="), &format!("{};", c_call(st, call)));
                c.line(&format!("const Az{ok}* {var};"));
                c.line(&format!("AZ_LET_OK({res}, &{var}_r, {var}, return 1);"));
                st.ptrs.insert(var.clone());
                results.push((res, format!("{var}_r")));
            }
            Stmt::Let { var, call } => {
                let ty = ret_class(&call.ret);
                c.assign(&format!("Az{ty} {var} ="), &format!("{};", c_call(st, call)));
                // A list the call returns on its own is freed at the end like a result.
                if let Ret::List(elem) = &call.ret {
                    results.push((format!("Az{elem}Vec"), var.clone()));
                }
            }
            Stmt::Do { call } if !call.fallible => c.line(&format!("{};", c_call(st, call))),
            Stmt::Do { call } => {
                st.counter += 1;
                let r = format!("r{}", st.counter);
                let res = "AzResultVoidSyncError";
                c.assign(&format!("{res} {r} ="), &format!("{};", c_call(st, call)));
                c.line(&format!("if ({r}.Err.tag == {res}_Tag_Err)"));
                c.indent();
                c.line("return 1;");
                c.dedent();
                c.line(&format!("{res}_delete(&{r});"));
            }
            Stmt::Each { item, list, elem, body } => {
                let arrow = if st.ptrs.contains(list) { "->" } else { "." };
                c.line(&format!("for (size_t i = 0; i < {list}{arrow}len; i++) {{"));
                c.indent();
                c.assign(
                    &format!("const Az{elem}* {item} ="),
                    &format!("&{list}{arrow}ptr[i];"),
                );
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
    let mut c = Code::new("    ").aligning();
    c.line(&format!("#include \"{LIBRARY}.h\""));
    c.line("#include <inttypes.h>");
    c.line("#include <stdio.h>");
    c.blank();
    if has_str_part(&case.steps) {
        c.line("static void put_string(const AzString* s) {");
        c.indent();
        c.line("AzU8Vec text = AzString_toCStr(s);");
        c.line("fputs((const char*)text.ptr, stdout);");
        c.line("AzU8Vec_delete(&text);");
        c.dedent();
        c.line("}");
        c.blank();
    }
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
        Arg::Str(s) if std == Std::Cpp03 => format!("String({})", dq(s)),
        Arg::Str(s) => dq(s),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("{ty}::{variant}"),
    }
}

fn cpp_call(std: Std, call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(|a| cpp_arg(std, a)).collect();
    let name = &call.method;
    let text = match &call.recv {
        Recv::Static(t) => format!("{t}::{name}({})", args.join(", ")),
        Recv::Var(v) => format!("{v}.{name}({})", args.join(", ")),
    };
    if call.fallible {
        format!("{text}.unwrap()")
    } else {
        text
    }
}

/// The text of a field of a value. The items of a list are plain C structs, so a string field
/// goes through `String::str`; the values the calls return are wrapper classes with getters.
fn cpp_field(raw: &BTreeSet<String>, var: &str, field: &str, is_str: bool) -> String {
    match (raw.contains(var), is_str) {
        (true, true) => format!("String::str({var}.{field})"),
        (true, false) => format!("{var}.{field}"),
        (false, true) => format!("{var}.get_{field}().c_str()"),
        (false, false) => format!("{var}.get_{field}()"),
    }
}

fn cpp_say(c: &mut Code, parts: &[Part], raw: &BTreeSet<String>) {
    let mut items = Vec::new();
    for p in parts {
        items.push(match p {
            Part::Lit(t) => dq(t),
            Part::Str { var, field } => cpp_field(raw, var, field, true),
            Part::Int { var, field } => cpp_field(raw, var, field, false),
        });
    }
    match (parts.last(), items.last_mut()) {
        (Some(Part::Lit(_)), Some(last)) => {
            last.pop();
            last.push_str("\\n\"");
        }
        _ => items.push("\"\\n\"".to_string()),
    }
    c.chain("std::cout << ", &items, " << ", true, ";");
}

fn cpp_steps(std: Std, c: &mut Code, steps: &[Stmt], raw: &mut BTreeSet<String>) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => {
                let text = cpp_call(std, call);
                if std == Std::Cpp03 {
                    c.assign(&format!("{} {var} =", ret_class(&call.ret)), &format!("{text};"));
                } else {
                    c.assign(&format!("auto {var} ="), &format!("{text};"));
                }
            }
            Stmt::Do { call } => c.line(&format!("{};", cpp_call(std, call))),
            Stmt::Each { item, list, elem, body } => {
                if std == Std::Cpp03 {
                    c.line(&format!("for (const Az{elem}* it = {list}.begin();"));
                    c.line(&format!("     it != {list}.end(); ++it) {{"));
                    c.indent();
                    c.line(&format!("const Az{elem}& {item} = *it;"));
                } else {
                    c.line(&format!("for (const auto& {item} : {list}) {{"));
                    c.indent();
                }
                raw.insert(item.clone());
                cpp_steps(std, c, body, raw);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => cpp_say(c, parts, raw),
        }
    }
}

fn cpp_program(std: Std, case: &Case) -> String {
    let mut c = Code::new("    ").hugging();
    c.line(&format!("#include \"{LIBRARY}{}.hpp\"", std.number()));
    c.line("#include <iostream>");
    c.blank();
    c.line(&format!("using namespace {LIBRARY};"));
    c.blank();
    c.line("int main() {");
    c.indent();
    let mut raw = BTreeSet::new();
    cpp_steps(std, &mut c, &case.steps, &mut raw);
    c.dedent();
    c.line("}");
    c.finish()
}

/// C++03: no `auto`; a failed call stops the program through `unwrap()`.
pub fn cpp03(_api: &Api, case: &Case) -> String {
    cpp_program(Std::Cpp03, case)
}

/// C++11: `auto`, and a string literal converts to the SDK string.
pub fn cpp11(_api: &Api, case: &Case) -> String {
    cpp_program(Std::Cpp11, case)
}

/// C++14: as C++11.
pub fn cpp14(_api: &Api, case: &Case) -> String {
    cpp_program(Std::Cpp14, case)
}

/// C++17: as C++11.
pub fn cpp17(_api: &Api, case: &Case) -> String {
    cpp_program(Std::Cpp17, case)
}

/// C++20: as C++11.
pub fn cpp20(_api: &Api, case: &Case) -> String {
    cpp_program(Std::Cpp20, case)
}

/// C++23: as C++11.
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

/// One call with its text before it (`let x =`, or nothing) in the style of rustfmt: on one line
/// when it fits, else the arguments one to a line, and a `.into_result()?` on a line of its own.
fn rs_call(c: &mut Code, lhs: &str, call: &Call) {
    let args: Vec<String> = call.args.iter().map(rs_arg).collect();
    let name = &call.method;
    let suffix = if call.fallible { ".into_result()?" } else { "" };
    let lead = if lhs.is_empty() { String::new() } else { format!("{lhs} ") };
    let (recv, path) = match &call.recv {
        Recv::Static(t) => (None, format!("{t}::{name}")),
        Recv::Var(v) => (Some(v.as_str()), format!(".{name}")),
    };
    let flat = |path: &str| format!("{path}({})", args.join(", "));
    let one = match recv {
        Some(v) => format!("{lead}{v}{}{suffix};", flat(&path)),
        None => format!("{lead}{}{suffix};", flat(&path)),
    };
    if c.fits(&one) {
        c.line(&one);
        return;
    }
    let vertical = |c: &mut Code| {
        for a in &args {
            c.line(&format!("{a},"));
        }
    };
    match recv {
        Some(v) if suffix.is_empty() => {
            c.line(&format!("{lead}{v}{path}("));
            c.indent();
            vertical(c);
            c.dedent();
            c.line(");");
        }
        Some(v) => {
            c.line(&format!("{lead}{v}"));
            c.indent();
            if c.fits(&flat(&path)) {
                c.line(&flat(&path));
            } else {
                c.line(&format!("{path}("));
                c.indent();
                vertical(c);
                c.dedent();
                c.line(")");
            }
            c.line(&format!("{suffix};"));
            c.dedent();
        }
        None => {
            c.line(&format!("{lead}{path}("));
            c.indent();
            vertical(c);
            c.dedent();
            if suffix.is_empty() {
                c.line(");");
            } else {
                c.line(")");
                c.line(&format!("{suffix};"));
            }
        }
    }
}

fn rs_say(c: &mut Code, parts: &[Part]) {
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
    c.format_call("println!(", &[format!("\"{fmt}\"")], &args, ");", false, false);
}

fn rs_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => rs_call(c, &format!("let {var} ="), call),
            Stmt::Do { call } => rs_call(c, "", call),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("for {item} in {list}.iter() {{"));
                c.indent();
                rs_steps(c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => rs_say(c, parts),
        }
    }
}

/// Rust: a result converts with `into_result()`, and `?` hands the error to `main`.
pub fn rust(_api: &Api, case: &Case) -> String {
    let mut c = Code::new("    ").vertical();
    c.line(&format!("use {LIBRARY}::prelude::*;"));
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

/// An argument. OCaml wants an `Unsigned.UInt64.t` where the API takes an unsigned 64 bit number.
fn ml_arg(a: &Arg, param: Option<&Param>) -> String {
    match a {
        Arg::Str(s) => dq(s),
        Arg::Int(n) if param.is_some_and(|p| p.ty == Ty::U64) => {
            format!("(Unsigned.UInt64.of_int {n})")
        }
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("{ty}.{variant}"),
    }
}

fn ml_call(call: &Call) -> String {
    let mut parts = Vec::new();
    match &call.recv {
        Recv::Static(t) => parts.push(format!("{t}.{}", call.method)),
        Recv::Var(v) => {
            parts.push(format!("{}.{}", call.class, call.method));
            parts.push(v.clone());
        }
    }
    parts.extend(call.args.iter().enumerate().map(|(i, a)| ml_arg(a, call.params.get(i))));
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

/// How OCaml reads a whole number field, as the conversion and the getter it applies to: the
/// binding hands out a `Unsigned` value for an unsigned field and an `int64` for `i64`.
fn ml_number(api: &Api, class: &str, field: &str, getter: &str) -> (String, String) {
    let conv = match api.field(class, field).map(|f| &f.ty) {
        Some(Ty::Other(t)) if t == "i64" => "Int64.to_int",
        Some(Ty::Other(t)) if t == "u32" => "Unsigned.UInt32.to_int",
        _ => "Unsigned.UInt64.to_int",
    };
    (conv.to_string(), getter.to_string())
}

fn ml_say_typed(api: &Api, c: &mut Code, parts: &[Part], types: &[(String, String)]) {
    let class_of = |var: &str| {
        types
            .iter()
            .find(|(v, _)| v == var)
            .map(|(_, c)| c.clone())
            .unwrap_or_default()
    };
    let mut fmt = String::new();
    // Each argument as the lines it takes: a number conversion that is too wide breaks after its
    // function.
    let mut args: Vec<Vec<String>> = Vec::new();
    for p in parts {
        match p {
            Part::Lit(t) => fmt.push_str(&esc(t).replace('%', "%%")),
            Part::Str { var, field } => {
                fmt.push_str("%s");
                args.push(vec![format!("({}.get_{field} {var})", class_of(var))]);
            }
            Part::Int { var, field } => {
                fmt.push_str("%d");
                let class = class_of(var);
                let getter = format!("{class}.get_{field} {var}");
                let (conv, getter) = ml_number(api, &class, field, &getter);
                let one = format!("({conv} ({getter}))");
                if c.fits_with(2, &one) {
                    args.push(vec![one]);
                } else {
                    args.push(vec![format!("({conv}"), format!("  ({getter}))")]);
                }
            }
        }
    }
    let flat: Vec<String> = args.iter().map(|a| a.join(" ")).collect();
    let line = format!("Printf.printf \"{fmt}\\n\" {};", flat.join(" "));
    if c.fits(&line) {
        c.line(&line);
        return;
    }
    c.line(&format!("Printf.printf \"{fmt}\\n\""));
    c.indent();
    for (i, lines) in args.iter().enumerate() {
        for (j, l) in lines.iter().enumerate() {
            let end = if i + 1 == args.len() && j + 1 == lines.len() { ";" } else { "" };
            c.line(&format!("{l}{end}"));
        }
    }
    c.dedent();
}

/// The words of an OCaml application: split at the blanks outside of brackets and strings.
fn ml_words(expr: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut depth = 0usize;
    let mut quoted = false;
    for ch in expr.chars() {
        match ch {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth = depth.saturating_sub(1),
            _ => {}
        }
        if ch == ' ' && depth == 0 && !quoted {
            words.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    words.push(cur);
    words
}

/// The words of an application filled into lines of the width of the page. The lines after the
/// first one stand one level deeper.
fn fill_words(c: &Code, words: &[String], first_extra: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for w in words {
        let joined = if cur.is_empty() { w.clone() } else { format!("{cur} {w}") };
        let extra = if lines.is_empty() { first_extra } else { first_extra + 2 };
        if cur.is_empty() || c.fits_with(extra, &joined) {
            cur = joined;
        } else {
            lines.push(std::mem::replace(&mut cur, w.clone()));
        }
    }
    lines.push(cur);
    lines
}

/// `head = expr in`. A line that is too wide becomes `head =`, the application below it with its
/// arguments filled line by line, and `in` on a line of its own. A call that can fail is piped
/// into `Result.get_ok`, which ends the program with the error.
fn ml_bind(c: &mut Code, head: &str, expr: &str, fallible: bool) {
    let pipe = if fallible { " |> Result.get_ok" } else { "" };
    let one = format!("{head} = {expr}{pipe} in");
    if c.fits(&one) {
        c.line(&one);
        return;
    }
    c.line(&format!("{head} ="));
    c.indent();
    let below = format!("{expr}{pipe}");
    if c.fits(&below) {
        c.line(&below);
    } else {
        let lines = fill_words(c, &ml_words(expr), 0);
        for (i, l) in lines.iter().enumerate() {
            if i == 1 {
                c.indent();
            }
            c.line(l);
        }
        if lines.len() > 1 {
            c.dedent();
        }
        if fallible {
            c.line("|> Result.get_ok");
        }
    }
    c.dedent();
    c.line("in");
}

fn ml_steps(api: &Api, c: &mut Code, steps: &[Stmt], types: &[(String, String)]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => {
                ml_bind(c, &format!("let {var}"), &ml_call(call), call.fallible);
            }
            Stmt::Do { call } if call.fallible => ml_bind(c, "let ()", &ml_call(call), true),
            Stmt::Do { call } => c.line(&format!("{};", ml_call(call))),
            Stmt::Each { item, list, elem, body } => {
                // `to_list` clones the items out of the Vec as raw structures; the record of each
                // is what the getters take.
                let make = format!("make_{}", snake(elem));
                let items = format!("List.map {make} ({elem}Vec.to_list {list})");
                ml_bind(c, &format!("let {list}"), &items, false);
                c.line(&format!("List.iter (fun {item} ->"));
                c.indent();
                ml_steps(api, c, body, types);
                c.line("()");
                c.dedent();
                c.line(&format!(") {list};"));
            }
            Stmt::Say { parts } => ml_say_typed(api, c, parts, types),
        }
    }
}

/// OCaml: a failing call returns a `result`; `Result.get_ok` ends the program with the error.
pub fn ocaml(api: &Api, case: &Case) -> String {
    let types = ml_getters(&case.steps);
    let mut c = Code::new("  ");
    c.line(&format!("open {}", super::capitalise(LIBRARY)));
    c.blank();
    c.line("let () =");
    c.indent();
    ml_steps(api, &mut c, &case.steps, &types);
    // A binding needs an expression after its `in`. A sequence ends without a `;`.
    let ends_in_binding = match case.steps.last() {
        Some(Stmt::Let { .. }) => true,
        Some(Stmt::Do { call }) => call.fallible,
        _ => false,
    };
    if ends_in_binding {
        c.line("()");
    }
    let text = c.finish();
    match text.trim_end().strip_suffix(';') {
        Some(body) => format!("{body}\n"),
        None => text,
    }
}

// ---------------------------------------------------------------------------------------------
// Zig

fn zig_ident(name: &str) -> String {
    const KEYWORDS: &[&str] = &[
        "addrspace", "align", "allowzero", "and", "anyframe", "anytype", "asm", "async", "await",
        "break", "callconv", "catch", "comptime", "const", "continue", "defer", "else", "enum",
        "errdefer", "error", "export", "extern", "fn", "for", "if", "inline", "linksection",
        "noalias", "noinline", "nosuspend", "opaque", "or", "orelse", "packed", "pub", "resume",
        "return", "struct", "suspend", "switch", "test", "threadlocal", "try", "type", "union",
        "unreachable", "usingnamespace", "var", "volatile", "while",
    ];
    if KEYWORDS.contains(&name) {
        format!("@\"{name}\"")
    } else {
        name.to_string()
    }
}

fn zig_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => dq(s),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("sync.{}.{}", zig_ident(ty), zig_ident(variant)),
    }
}

fn zig_call(call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(zig_arg).collect();
    let name = zig_ident(&camel(&call.method));
    let text = match &call.recv {
        Recv::Static(t) => format!("sync.{}.{name}({})", zig_ident(t), args.join(", ")),
        Recv::Var(v) => format!("{}.{name}({})", zig_ident(v), args.join(", ")),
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
                c.assign(
                    &format!("const {local} ="),
                    &format!("try {var}.get{}(alloc);", pascal(field)),
                );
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
    let fmt = format!("\"{fmt}\\n\"");
    let tuple = format!(".{{ {} }}", args.join(", "));
    let one = format!("std.debug.print({fmt}, {tuple});");
    if c.fits(&one) {
        c.line(&one);
        return;
    }
    c.line("std.debug.print(");
    c.indent();
    c.line(&format!("{fmt},"));
    if c.fits(&format!("{tuple},")) {
        c.line(&format!("{tuple},"));
    } else {
        c.line(".{");
        c.indent();
        for a in &args {
            c.line(&format!("{a},"));
        }
        c.dedent();
        c.line("},");
    }
    c.dedent();
    c.line(");");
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

/// Zig: a failing call returns an error union, so every such call is written with `try`. An
/// error that `main` returns ends the program with its name.
pub fn zig(api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let mut c = Code::new("    ").vertical();
    c.line("const std = @import(\"std\");");
    c.line(&format!("const sync = @import(\"{LIBRARY}\");"));
    c.blank();
    c.line("pub fn main() !void {");
    c.indent();
    if has_str_part(&case.steps) {
        c.line("const alloc = std.heap.page_allocator;");
    }
    zig_steps(api, &mut c, &case.steps);
    c.dedent();
    c.line("}");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// Go

fn go_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => format!("{LIBRARY}.Str({})", dq(s)),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("{LIBRARY}.{ty}_{variant}"),
    }
}

fn go_call(call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(go_arg).collect();
    match &call.recv {
        Recv::Static(t) => format!(
            "{LIBRARY}.{t}{}({})",
            pascal(&call.method),
            args.join(", ")
        ),
        Recv::Var(v) => format!("{v}.{}({})", pascal(&call.method), args.join(", ")),
    }
}

fn go_say(c: &mut Code, parts: &[Part]) {
    let mut fmt = String::new();
    let mut args = Vec::new();
    for p in parts {
        match p {
            Part::Lit(t) => fmt.push_str(&esc(t).replace('%', "%%")),
            Part::Str { var, field } => {
                fmt.push_str("%s");
                args.push(format!("{var}.{}()", pascal(field)));
            }
            Part::Int { var, field } => {
                fmt.push_str("%d");
                args.push(format!("{var}.{}()", pascal(field)));
            }
        }
    }
    c.format_call("fmt.Printf(", &[format!("\"{fmt}\\n\"")], &args, ")", false, true);
}

fn go_panic_on_error(c: &mut Code, cond: &str) {
    c.line(&format!("if {cond} {{"));
    c.indent();
    c.line("panic(err)");
    c.dedent();
    c.line("}");
}

fn go_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } if call.fallible => {
                c.line(&format!("{var}, err := {}", go_call(call)));
                go_panic_on_error(c, "err != nil");
            }
            Stmt::Let { var, call } => c.line(&format!("{var} := {}", go_call(call))),
            Stmt::Do { call } if call.fallible => {
                c.line(&format!("err = {}", go_call(call)));
                go_panic_on_error(c, "err != nil");
            }
            Stmt::Do { call } => c.line(&go_call(call)),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("for i := uintptr(0); i < {list}.Len(); i++ {{"));
                c.indent();
                c.line(&format!("{item}, _ := {list}.CGet(i)"));
                go_steps(c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => go_say(c, parts),
        }
    }
}

/// Go: a failing call gives the value and an error. The example hands the error to `panic`.
pub fn go(_api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let mut c = Code::new("\t").vertical();
    let says = case.steps.iter().any(has_say);
    c.line("package main");
    c.blank();
    if says {
        c.line("import (");
        c.indent();
        c.line("\"fmt\"");
        c.blank();
        c.line(&format!("\"azlin.io/{LIBRARY}\""));
        c.dedent();
        c.line(")");
    } else {
        c.line(&format!("import \"azlin.io/{LIBRARY}\""));
    }
    c.blank();
    c.line("func main() {");
    c.indent();
    c.line(&format!("err := {LIBRARY}.LoadLibrary(\"\")"));
    go_panic_on_error(&mut c, "err != nil");
    go_steps(&mut c, &case.steps);
    c.dedent();
    c.line("}");
    c.finish()
}

fn has_say(s: &Stmt) -> bool {
    match s {
        Stmt::Say { .. } => true,
        Stmt::Each { body, .. } => body.iter().any(has_say),
        _ => false,
    }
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
            Stmt::Do { call } if call.fallible => {
                *counter += 1;
                out.push((format!("R{counter}"), "TAzResultVoidSyncError".to_string()));
                out.push(("Err".to_string(), "TAzSyncError".to_string()));
            }
            Stmt::Do { .. } => {}
            Stmt::Each { item, elem, body, .. } => {
                out.push(("I".to_string(), "Integer".to_string()));
                out.push((pascal(item), format!("TAz{elem}")));
                pas_decls(body, out, counter);
            }
            Stmt::Say { .. } => {}
        }
    }
}

/// `if <cond> then` and, one level deeper, `raise Exception.Create(...)`: the exception ends the
/// program with its text.
fn pas_raise(c: &mut Code, cond: &str, what: &str) {
    c.line(&format!("if {cond} then"));
    c.indent();
    c.line(&format!("raise Exception.Create({});", pas_str(&format!("{what} failed"))));
    c.dedent();
}

fn pas_steps(c: &mut Code, steps: &[Stmt], counter: &mut usize, results: &mut Vec<(String, String)>) {
    for s in steps {
        match s {
            Stmt::Let { var, call } if call.fallible => {
                let name = pascal(var);
                let ok = ret_class(&call.ret);
                c.assign(&format!("{name}R :="), &format!("{};", pas_call(call)));
                pas_raise(c, &format!("not AzTryGetOk({name}R, {name})"), &call.method);
                results.push((format!("AzResult{ok}SyncError"), format!("{name}R")));
            }
            Stmt::Let { var, call } => {
                c.assign(&format!("{} :=", pascal(var)), &format!("{};", pas_call(call)));
                // A list the call returns on its own is freed at the end like a result.
                if let Ret::List(elem) = &call.ret {
                    results.push((format!("Az{elem}Vec"), pascal(var)));
                }
            }
            Stmt::Do { call } if !call.fallible => c.line(&format!("{};", pas_call(call))),
            Stmt::Do { call } => {
                *counter += 1;
                let r = format!("R{counter}");
                c.assign(&format!("{r} :="), &format!("{};", pas_call(call)));
                pas_raise(c, &format!("AzTryGetErr({r}, Err)"), &call.method);
                c.line(&format!("AzResultVoidSyncError_delete(@{r});"));
            }
            Stmt::Each { item, list, body, .. } => {
                let item = pascal(item);
                c.line(&format!("for I := 0 to Integer({}.len_) - 1 do", pascal(list)));
                c.line("begin");
                c.indent();
                c.line(&format!("{item} := {}.ptr_[I];", pascal(list)));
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
                c.chain("WriteLn(", &items, ", ", false, ");");
            }
        }
    }
}

/// Pascal: a result splits with `AzTryGetOk`; a failure raises an exception that ends the
/// program with its text.
pub fn object_pascal(_api: &Api, case: &Case) -> String {
    let mut decls = Vec::new();
    let mut counter = 0;
    pas_decls(&case.steps, &mut decls, &mut counter);
    // one declaration per name, in the order of first use
    let mut seen = BTreeSet::new();
    decls.retain(|(n, _)| seen.insert(n.clone()));
    let mut c = Code::new("  ").hugging();
    c.line("program Example;");
    c.blank();
    c.line("{$mode delphi}");
    c.line("{$POINTERMATH ON}");
    c.blank();
    c.line(&format!("uses SysUtils, {LIBRARY};"));
    c.blank();
    c.line("var");
    c.indent();
    for (n, t) in &decls {
        c.line(&format!("{n}: {t};"));
    }
    c.dedent();
    c.line("begin");
    c.indent();
    let mut counter = 0;
    let mut results = Vec::new();
    pas_steps(&mut c, &case.steps, &mut counter, &mut results);
    for (res, var) in results.iter().rev() {
        c.line(&format!("{res}_delete(@{var});"));
    }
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

/// A call: a method is type-bound to its value, a function of a class is a procedure of the module.
/// A call that gives nothing back is a subroutine.
fn f_call(call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(f_arg).collect();
    let name = match &call.recv {
        Recv::Static(_) => format!("{}_{}", snake(&call.class), call.method),
        Recv::Var(v) => format!("{v}%{}", call.method),
    };
    format!("{name}({})", args.join(", "))
}

/// The wrapper type of a class: `sync_client_t`.
fn f_type(class: &str) -> String {
    format!("type({}_t)", snake(class))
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
                out.push((var.clone(), f_type(&ok)));
            }
            Stmt::Do { call } if call.fallible => {
                *counter += 1;
                out.push((
                    format!("r{counter}"),
                    "type(AzResultVoidSyncError), target".to_string(),
                ));
                out.push(("err".to_string(), "type(AzSyncError)".to_string()));
            }
            Stmt::Do { .. } => {}
            Stmt::Each { item, elem, body, .. } => {
                out.push(("i".to_string(), "integer".to_string()));
                out.push((
                    "view(:)".to_string(),
                    format!("type(Az{elem}), pointer"),
                ));
                out.push((item.clone(), f_type(elem)));
                f_decls(body, out, counter);
            }
            Stmt::Say { .. } => {}
        }
    }
}

/// One statement. Fortran continues a line with `&`, so a line that is too wide is cut after a
/// comma of the last call, and the rest stands one level deeper.
fn f_line(c: &mut Code, text: &str) {
    if c.fits(text) {
        c.line(text);
        return;
    }
    let Some((head, args, tail)) = split_call(text) else {
        c.line(text);
        return;
    };
    let mut lines: Vec<String> = Vec::new();
    let mut cur = head;
    for (i, a) in args.iter().enumerate() {
        let sep = if i == 0 { "" } else { ", " };
        let end = if i + 1 == args.len() { tail.as_str() } else { ", &" };
        let extra = if lines.is_empty() { 0 } else { 2 };
        let cand = format!("{cur}{sep}{a}");
        if i == 0 || c.fits_with(extra, &format!("{cand}{end}")) {
            cur = cand;
        } else {
            lines.push(format!("{cur}, &"));
            cur = a.clone();
        }
    }
    cur.push_str(&tail);
    lines.push(cur);
    for (i, l) in lines.iter().enumerate() {
        if i == 1 {
            c.indent();
        }
        c.line(l);
    }
    if lines.len() > 1 {
        c.dedent();
    }
}

/// `if (check(a, b)) then`: on two lines when it is too wide for one, and with a line break
/// inside the call when the condition alone is too wide.
fn f_if(c: &mut Code, check: &str, a: &str, b: &str, then: &str) {
    let cond = format!("{check}({a}, {b})");
    let one = format!("if ({cond}) {then}");
    if c.fits(&one) {
        c.line(&one);
        return;
    }
    let two = format!("if ({cond}) &");
    if c.fits(&two) {
        c.line(&two);
        c.indent();
        c.line(then);
        c.dedent();
        return;
    }
    c.line(&format!("if ({check}({a}, &"));
    c.indent();
    c.line(&format!("{b})) &"));
    c.line(then);
    c.dedent();
}

fn f_steps(c: &mut Code, steps: &[Stmt], counter: &mut usize) {
    for s in steps {
        match s {
            Stmt::Let { var, call } if call.fallible => {
                f_line(c, &format!("{var}_r = {}", f_call(call)));
                f_if(
                    c,
                    ".not. azul_try_get_ok",
                    &format!("{var}_r"),
                    &format!("{var}%raw"),
                    &format!("error stop {}", f_str(&format!("{} failed", call.method))),
                );
            }
            Stmt::Let { var, call } => f_line(c, &format!("{var} = {}", f_call(call))),
            Stmt::Do { call } if call.fallible => {
                *counter += 1;
                let r = format!("r{counter}");
                f_line(c, &format!("{r} = {}", f_call(call)));
                f_if(
                    c,
                    "azul_try_get_err",
                    &r,
                    "err",
                    &format!("error stop {}", f_str(&format!("{} failed", call.method))),
                );
            }
            Stmt::Do { call } => f_line(c, &format!("call {}", f_call(call))),
            Stmt::Each { item, list, body, .. } => {
                f_line(
                    c,
                    &format!("call c_f_pointer({list}%raw%ptr, view, [int({list}%raw%len_)])"),
                );
                c.line("do i = 1, size(view)");
                c.indent();
                c.line(&format!("{item}%raw = view(i)"));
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
                            args.push(format!("{var}%get_{field}()"));
                        }
                        Part::Int { var, field } => {
                            fmt.push("I0".to_string());
                            args.push(format!("{var}%get_{field}()"));
                        }
                    }
                }
                let format = format!("print '({})', &", fmt.join(","));
                if c.fits(&format) {
                    c.line(&format);
                } else {
                    c.line("print &");
                    c.indent();
                    c.line(&format!("'({})', &", fmt.join(",")));
                    c.dedent();
                }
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

/// Fortran: a result splits with `azul_try_get_ok`; a failure stops the program with a message.
pub fn fortran(_api: &Api, case: &Case) -> String {
    let mut decls = Vec::new();
    let mut counter = 0;
    f_decls(&case.steps, &mut decls, &mut counter);
    let mut seen = BTreeSet::new();
    decls.retain(|(n, _)| seen.insert(n.clone()));
    let mut c = Code::new("  ");
    c.line("program example");
    c.indent();
    c.line(&format!("use {LIBRARY}"));
    c.line("implicit none");
    c.blank();
    for (n, t) in &decls {
        let one = format!("{t} :: {n}");
        if c.fits(&one) {
            c.line(&one);
        } else {
            c.line(&format!("{t} &"));
            c.indent();
            c.line(&format!(":: {n}"));
            c.dedent();
        }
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

/// A call. The receiver is the last argument, so that calls chain with `>>=`.
fn hs_call(call: &Call) -> String {
    let mut parts = vec![format!("{}.{}", call.class, camel(&call.method))];
    parts.extend(call.args.iter().map(hs_arg));
    if let Recv::Var(v) = &call.recv {
        parts.push(v.clone());
    }
    parts.join(" ")
}

/// `lhs <- wrapper (expr)`. When it is too wide the expression moves below, behind `$`, and its
/// words are filled line by line.
fn hs_bind(c: &mut Code, lhs: &str, wrapper: &str, expr: &str) {
    let arrow = if lhs.is_empty() { String::new() } else { format!("{lhs} <- ") };
    let one = if wrapper.is_empty() {
        format!("{arrow}{expr}")
    } else {
        format!("{arrow}{wrapper} ({expr})")
    };
    if c.fits(&one) {
        c.line(&one);
        return;
    }
    if wrapper.is_empty() {
        c.line(arrow.trim_end());
    } else {
        c.line(&format!("{arrow}{wrapper} $"));
    }
    c.indent();
    let lines = fill_words(c, &ml_words(expr), 0);
    for (i, l) in lines.iter().enumerate() {
        if i == 1 {
            c.indent();
        }
        c.line(l);
    }
    if lines.len() > 1 {
        c.dedent();
    }
    c.dedent();
}

fn hs_steps(c: &mut Code, steps: &[Stmt], in_except: bool, types: &[(String, String)]) {
    let wrapper = |fallible: bool| match (in_except, fallible) {
        (true, true) => "ExceptT",
        (true, false) => "liftIO",
        (false, _) => "",
    };
    for s in steps {
        match s {
            Stmt::Let { var, call } => hs_bind(c, var, wrapper(call.fallible), &hs_call(call)),
            Stmt::Do { call } if in_except && call.fallible => {
                hs_bind(c, "", "ExceptT", &hs_call(call));
            }
            Stmt::Do { call } => hs_bind(c, "", wrapper(false), &hs_call(call)),
            Stmt::Each { item, list, elem, body } => {
                let list_name = format!("{list}List");
                hs_bind(
                    c,
                    &list_name,
                    wrapper(false),
                    &format!("{elem}Vec.toList {list}"),
                );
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
                            let get = format!("{}.get{} {var}", class_of(var), pascal(field));
                            hs_bind(c, &local, wrapper(false), &get);
                            items.push(local);
                        }
                        Part::Int { var, field } => {
                            let local = format!("{var}{}", pascal(field));
                            let get = format!("{}.get{} {var}", class_of(var), pascal(field));
                            hs_bind(c, &local, wrapper(false), &get);
                            items.push(format!("show {local}"));
                        }
                    }
                }
                let (head, tail) = if in_except {
                    ("liftIO (putStrLn (", "))")
                } else {
                    ("putStrLn (", ")")
                };
                c.chain(head, &items, " ++ ", false, tail);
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
                out.insert(format!("{elem}Vec"));
                hs_modules(body, out);
            }
            Stmt::Say { .. } => {}
        }
    }
}

/// Haskell: a failing call returns an `Either`; `ExceptT` chains them, and `main` ends the
/// program with an error when the chain fails.
pub fn haskell(_api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let types = ml_getters(&case.steps);
    let mut mods = BTreeSet::new();
    hs_modules(&case.steps, &mut mods);
    let uses_each = case.steps.iter().any(|s| matches!(s, Stmt::Each { .. }));
    let module = LIBRARY_PASCAL;
    let mut c = Code::new("  ");
    c.line("module Main where");
    c.blank();
    c.line(&format!("import {module}"));
    for m in &mods {
        let one = format!("import qualified {module}.{m} as {m}");
        if c.fits(&one) {
            c.line(&one);
        } else {
            c.line(&format!("import qualified {module}.{m}"));
            c.indent();
            c.line(&format!("as {m}"));
            c.dedent();
        }
    }
    c.line("import Control.Monad.IO.Class (liftIO)");
    c.line("import Control.Monad.Trans.Except");
    c.indent();
    c.line("(ExceptT (..), runExceptT)");
    c.dedent();
    if uses_each {
        c.line("import Control.Monad (forM_)");
    }
    c.blank();
    c.line("main :: IO ()");
    c.line("main = runExceptT program");
    c.indent();
    c.line(">>= either (const (error \"sync error\")) pure");
    c.dedent();
    c.blank();
    c.line("program :: ExceptT SyncError IO ()");
    c.line("program = do");
    c.indent();
    hs_steps(&mut c, &case.steps, true, &types);
    c.line("pure ()");
    c.dedent();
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

fn d_say(c: &mut Code, parts: &[Part]) {
    let items: Vec<String> = parts
        .iter()
        .map(|p| match p {
            Part::Lit(t) => dq(t),
            Part::Str { var, field } | Part::Int { var, field } => {
                format!("{var}.{}", camel(field))
            }
        })
        .collect();
    c.chain("writeln(", &items, ", ", false, ");");
}

fn d_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => {
                c.assign(&format!("auto {var} ="), &format!("{};", d_call(call)));
            }
            Stmt::Do { call } => c.line(&format!("{};", d_call(call))),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("foreach ({item}; {list})"));
                c.line("{");
                c.indent();
                d_steps(c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => d_say(c, parts),
        }
    }
}

/// D: a failing call throws `ResultException`; the program ends with it.
pub fn d(_api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let mut c = Code::new("    ").hugging();
    c.line(&format!("import {LIBRARY};"));
    c.line("import std.stdio : writeln;");
    c.blank();
    c.line("void main()");
    c.line("{");
    c.indent();
    d_steps(&mut c, &case.steps);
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
        Arg::Enum { ty, variant } => format!("{ty}::{variant}"),
    }
}

fn cr_call(call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(cr_arg).collect();
    format!("{}.{}({})", recv_name(call), call.method, args.join(", "))
}

fn cr_say(c: &mut Code, parts: &[Part]) {
    let atoms = groups(
        parts,
        &|t| esc(t).replace('#', "\\#"),
        &|var, field, _| format!("#{{{var}.{field}}}"),
        "",
    );
    c.text_call("puts ", &atoms, "", &|t| format!("\"{t}\""), " +", "");
}

fn cr_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => {
                c.assign(&format!("{var} ="), &cr_call(call));
            }
            Stmt::Do { call } => c.line(&cr_call(call)),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("{list}.each do |{item}|"));
                c.indent();
                cr_steps(c, body);
                c.dedent();
                c.line("end");
            }
            Stmt::Say { parts } => cr_say(c, parts),
        }
    }
}

/// Crystal: a failing call raises; the program ends with the error.
pub fn crystal(_api: &Api, case: &Case) -> String {
    let mut c = Code::new("  ").wrapping(false);
    c.line(&format!("require \"{LIBRARY}\""));
    c.line(&format!("include {LIBRARY_PASCAL}"));
    c.blank();
    cr_steps(&mut c, &case.steps);
    c.finish()
}
