//! The scripting languages: Python, Ruby, Lua and JavaScript.
//!
//! In all four a failed call raises or throws. The example wraps the steps in the language's own
//! handler and prints the error.

use super::text::{camel, dq, esc, sq, Code};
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

fn py_say(parts: &[Part]) -> String {
    let mut s = String::from("print(f\"");
    for p in parts {
        match p {
            Part::Lit(t) => s.push_str(&esc(t).replace('{', "{{").replace('}', "}}")),
            Part::Str { var, field } | Part::Int { var, field } => {
                s.push_str(&format!("{{{var}.{field}}}"));
            }
        }
    }
    s.push_str("\")");
    s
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
            Stmt::Say { parts } => c.line(&py_say(parts)),
        }
    }
}

/// Python: a failed call raises `SyncErrorException`, named after its error type.
pub fn python(_api: &Api, case: &Case) -> String {
    let mut c = Code::new("    ").wrapping(true);
    c.line("from azul import *");
    c.blank();
    c.line("try:");
    c.indent();
    py_steps(&mut c, &case.steps);
    c.dedent();
    c.line("except SyncErrorException as err:");
    c.indent();
    c.line("print(\"sync error:\", err)");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// Ruby

fn rb_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => sq(s),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("Azul::{ty}::{variant}"),
    }
}

fn rb_call(call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(rb_arg).collect();
    let recv = match &call.recv {
        Recv::Static(t) => format!("Azul::{t}"),
        Recv::Var(v) => v.clone(),
    };
    format!("{recv}.{}({})", call.method, args.join(", "))
}

fn rb_say(parts: &[Part]) -> String {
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
            Stmt::Say { parts } => c.line(&rb_say(parts)),
        }
    }
}

/// Ruby: a failed call raises.
pub fn ruby(_api: &Api, case: &Case) -> String {
    let mut c = Code::new("  ").wrapping(false);
    c.line("require 'azul'");
    c.blank();
    c.line("begin");
    c.indent();
    rb_steps(&mut c, &case.steps);
    c.dedent();
    c.line("rescue StandardError => err");
    c.indent();
    c.line("warn \"sync error: #{err.message}\"");
    c.dedent();
    c.line("end");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// Lua

fn lua_call(call: &Call) -> String {
    let args: Vec<String> = call
        .args
        .iter()
        .map(|a| arg_dotted(a, sq, "azul."))
        .collect();
    match &call.recv {
        Recv::Static(t) => format!("azul.{t}.{}({})", call.method, args.join(", ")),
        Recv::Var(v) => format!("{v}:{}({})", call.method, args.join(", ")),
    }
}

fn lua_say(c: &mut Code, parts: &[Part]) {
    let items: Vec<String> = parts
        .iter()
        .map(|p| match p {
            Part::Lit(t) => sq(t),
            Part::Str { var, field } => format!("{var}:get_{field}()"),
            Part::Int { var, field } => format!("tonumber({var}:get_{field}())"),
        })
        .collect();
    c.chain("print(", &items, " .. ", false, ")");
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

/// Lua: a failed call raises an error, which `pcall` catches.
pub fn lua(_api: &Api, case: &Case) -> String {
    let mut c = Code::new("    ").wrapping(false);
    c.line("local azul = require('azul')");
    c.blank();
    c.line("local ok, err = pcall(function()");
    c.indent();
    lua_steps(&mut c, &case.steps);
    c.dedent();
    c.line("end)");
    c.line("if not ok then");
    c.indent();
    c.line("io.stderr:write('sync error: ' .. tostring(err) .. '\\n')");
    c.dedent();
    c.line("end");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// JavaScript

fn js_call(call: &Call) -> String {
    let args: Vec<String> = call
        .args
        .iter()
        .map(|a| arg_dotted(a, sq, "azul."))
        .collect();
    match &call.recv {
        Recv::Static(t) => format!("azul.{t}.{}({})", camel(&call.method), args.join(", ")),
        Recv::Var(v) => format!("{v}.{}({})", camel(&call.method), args.join(", ")),
    }
}

fn js_say(parts: &[Part]) -> String {
    let mut s = String::from("console.log(`");
    for p in parts {
        match p {
            Part::Lit(t) => s.push_str(&esc(t).replace('`', "\\`").replace("${", "\\${")),
            Part::Str { var, field } | Part::Int { var, field } => {
                s.push_str(&format!("${{{var}.{}}}", camel(field)));
            }
        }
    }
    s.push_str("`);");
    s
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
            Stmt::Say { parts } => c.line(&js_say(parts)),
        }
    }
}

/// JavaScript: a failed call throws.
pub fn node(_api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let mut c = Code::new("    ").wrapping(true);
    c.line("'use strict';");
    c.blank();
    c.line("const azul = require('azul');");
    c.blank();
    c.line("try {");
    c.indent();
    js_steps(&mut c, &case.steps);
    c.dedent();
    c.line("} catch (err) {");
    c.indent();
    c.line("console.error('sync error:', err.message);");
    c.dedent();
    c.line("}");
    c.finish()
}
