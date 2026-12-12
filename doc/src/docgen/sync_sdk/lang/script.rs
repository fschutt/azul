//! The scripting languages: Python, Ruby, Lua and JavaScript.
//!
//! In all four a failed call raises or throws. The example shows the steps that work and leaves
//! the error to the language: an error ends the script with its message.

use super::text::{camel, dq, esc, groups, sq, Code};
use super::{used_names, LIBRARY, LIBRARY_PASCAL};
use crate::docgen::sync_sdk::model::*;

/// The text of an argument as a literal in a language with `"` strings and `Enum.Variant` values.
fn arg_dotted(a: &Arg, quote: fn(&str) -> String, enum_prefix: &str) -> String {
    match a {
        Arg::Str(s) => quote(s),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("{enum_prefix}{ty}.{variant}"),
    }
}

// ---------------------------------------------------------------------------------------------
// Python

fn py_text(s: &str) -> String {
    dq(s)
}

fn py_call(call: &Call) -> String {
    let args: Vec<String> = call
        .args
        .iter()
        .map(|a| arg_dotted(a, py_text, ""))
        .collect();
    let recv = match &call.recv {
        Recv::Static(t) => t.clone(),
        Recv::Var(v) => v.clone(),
    };
    format!("{recv}.{}({})", call.method, args.join(", "))
}

fn py_say(c: &mut Code, parts: &[Part]) {
    let atoms = groups(
        parts,
        &|t| esc(t).replace('{', "{{").replace('}', "}}"),
        &|var, field, _| format!("{{{var}.{field}}}"),
        "",
    );
    let quote = |t: &str| {
        if t.contains('{') {
            format!("f\"{t}\"")
        } else {
            format!("\"{t}\"")
        }
    };
    c.text_call("print(", &atoms, "", &quote, "", ")");
}

fn py_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => c.line(&format!("{var} = {}", py_call(call))),
            Stmt::Do { call } => c.line(&py_call(call)),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("for {item} in {list}:"));
                c.indent();
                py_steps(c, body);
                c.dedent();
            }
            Stmt::Say { parts } => py_say(c, parts),
        }
    }
}

/// Python: a failed call raises `SyncErrorException`; the script ends with it.
pub fn python(_api: &Api, case: &Case) -> String {
    let mut c = Code::new("    ").wrapping(true);
    let names = used_names(&case.steps);
    let one = format!("from {LIBRARY} import {}", names.join(", "));
    if c.fits(&one) {
        c.line(&one);
    } else {
        c.line(&format!("from {LIBRARY} import ("));
        c.indent();
        for n in &names {
            c.line(&format!("{n},"));
        }
        c.dedent();
        c.line(")");
    }
    c.blank();
    py_steps(&mut c, &case.steps);
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// Ruby

fn rb_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => sq(s),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("{ty}::{variant}"),
    }
}

fn rb_call(call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(rb_arg).collect();
    let recv = match &call.recv {
        Recv::Static(t) => t.clone(),
        Recv::Var(v) => v.clone(),
    };
    if args.is_empty() {
        format!("{recv}.{}", call.method)
    } else {
        format!("{recv}.{}({})", call.method, args.join(", "))
    }
}

fn rb_say(c: &mut Code, parts: &[Part]) {
    let atoms = groups(
        parts,
        &|t| esc(t).replace('#', "\\#"),
        &|var, field, _| format!("#{{{var}.{field}}}"),
        "",
    );
    c.text_call("puts ", &atoms, "", &|t| format!("\"{t}\""), " +", "");
}

fn rb_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => c.line(&format!("{var} = {}", rb_call(call))),
            Stmt::Do { call } => c.line(&rb_call(call)),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("{list}.each do |{item}|"));
                c.indent();
                rb_steps(c, body);
                c.dedent();
                c.line("end");
            }
            Stmt::Say { parts } => rb_say(c, parts),
        }
    }
}

/// Ruby: a failed call raises; the script ends with the error.
pub fn ruby(_api: &Api, case: &Case) -> String {
    let mut c = Code::new("  ").wrapping(false);
    c.line(&format!("require '{LIBRARY}'"));
    c.line(&format!("include {LIBRARY_PASCAL}"));
    c.blank();
    rb_steps(&mut c, &case.steps);
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// Lua

fn lua_call(call: &Call) -> String {
    let args: Vec<String> = call
        .args
        .iter()
        .map(|a| arg_dotted(a, sq, "sync."))
        .collect();
    match &call.recv {
        Recv::Static(t) => format!("sync.{t}.{}({})", call.method, args.join(", ")),
        Recv::Var(v) => format!("{v}:{}({})", call.method, args.join(", ")),
    }
}

fn lua_say(c: &mut Code, parts: &[Part]) {
    let atoms = groups(
        parts,
        &sq,
        &|var, field, text| {
            if text {
                format!("{var}:get_{field}()")
            } else {
                format!("tonumber({var}:get_{field}())")
            }
        },
        " .. ",
    );
    c.text_call("print(", &atoms, " .. ", &|t| t.to_string(), " ..", ")");
}

fn lua_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => c.line(&format!("local {var} = {}", lua_call(call))),
            Stmt::Do { call } => c.line(&lua_call(call)),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("for _, {item} in ipairs({list}:to_lua_array()) do"));
                c.indent();
                lua_steps(c, body);
                c.dedent();
                c.line("end");
            }
            Stmt::Say { parts } => lua_say(c, parts),
        }
    }
}

/// Lua: a failed call raises an error; the script ends with it.
pub fn lua(_api: &Api, case: &Case) -> String {
    let mut c = Code::new("  ").wrapping(false);
    c.line(&format!("local sync = require('{LIBRARY}')"));
    c.blank();
    lua_steps(&mut c, &case.steps);
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// JavaScript

fn js_call(call: &Call) -> String {
    let args: Vec<String> = call
        .args
        .iter()
        .map(|a| arg_dotted(a, sq, ""))
        .collect();
    match &call.recv {
        Recv::Static(t) => format!("{t}.{}({})", camel(&call.method), args.join(", ")),
        Recv::Var(v) => format!("{v}.{}({})", camel(&call.method), args.join(", ")),
    }
}

fn js_say(c: &mut Code, parts: &[Part]) {
    let atoms = groups(
        parts,
        &|t| esc(t).replace('`', "\\`").replace("${", "\\${"),
        &|var, field, _| format!("${{{var}.{}}}", camel(field)),
        "",
    );
    c.text_call("console.log(", &atoms, "", &|t| format!("`{t}`"), " +", ");");
}

fn js_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => c.line(&format!("const {var} = {};", js_call(call))),
            Stmt::Do { call } => c.line(&format!("{};", js_call(call))),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("for (const {item} of {list}) {{"));
                c.indent();
                js_steps(c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => js_say(c, parts),
        }
    }
}

/// JavaScript: a failed call throws; the script ends with the error.
pub fn node(_api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let mut c = Code::new("  ").vertical();
    let names = used_names(&case.steps);
    let one = format!("const {{ {} }} = require('{LIBRARY}');", names.join(", "));
    if c.fits(&one) {
        c.line(&one);
    } else {
        c.line("const {");
        c.indent();
        for n in &names {
            c.line(&format!("{n},"));
        }
        c.dedent();
        c.line(&format!("}} = require('{LIBRARY}');"));
    }
    c.blank();
    js_steps(&mut c, &case.steps);
    c.finish()
}
