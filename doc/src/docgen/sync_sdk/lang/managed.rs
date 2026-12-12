//! The languages with a managed runtime: C#, Java, Kotlin, Scala and Swift.
//!
//! A failed call throws. The example shows the steps that work and leaves the error to the
//! language: an uncaught error ends the program with its message. A handle (a class with methods)
//! releases its resource when the garbage collector reaches it, or in C# at the end of the file
//! with `using var`. Swift releases a value when the last reference goes.

use super::text::{camel, dq, esc, groups, pascal, Code};
use crate::docgen::sync_sdk::model::*;

/// True for a class with methods: a handle that is closed after use.
fn is_handle(api: &Api, class: &str) -> bool {
    api.class(class).is_some_and(|c| !c.methods.is_empty())
}

// ---------------------------------------------------------------------------------------------
// Java

fn java_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => dq(s),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("{ty}.{variant}.value"),
    }
}

fn java_call(call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(java_arg).collect();
    let recv = match &call.recv {
        Recv::Static(t) => t.clone(),
        Recv::Var(v) => v.clone(),
    };
    format!("{recv}.{}({})", camel(&call.method), args.join(", "))
}

fn java_say(c: &mut Code, parts: &[Part]) {
    let items: Vec<String> = parts
        .iter()
        .map(|p| match p {
            Part::Lit(t) => dq(t),
            Part::Str { var, field } | Part::Int { var, field } => {
                format!("{var}.get{}()", pascal(field))
            }
        })
        .collect();
    c.chain("System.out.println(", &items, " + ", true, ");");
}

fn java_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => c.line(&format!("var {var} = {};", java_call(call))),
            Stmt::Do { call } => c.line(&format!("{};", java_call(call))),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("for (var {item} : {list}) {{"));
                c.indent();
                java_steps(c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => java_say(c, parts),
        }
    }
}

/// Java: a failed call throws a `RuntimeException`; the program ends with it.
pub fn java(_api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let mut c = Code::new("    ").hugging();
    c.line("import com.azlin.sync.*;");
    c.blank();
    c.line("public class Example {");
    c.indent();
    c.line("public static void main(String[] args) {");
    c.indent();
    java_steps(&mut c, &case.steps);
    c.dedent();
    c.line("}");
    c.dedent();
    c.line("}");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// Kotlin

fn kt_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => format!("\"{}\"", esc(s).replace('$', "\\$")),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("{ty}.{variant}.value"),
    }
}

fn kt_call(call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(kt_arg).collect();
    let recv = match &call.recv {
        Recv::Static(t) => t.clone(),
        Recv::Var(v) => v.clone(),
    };
    format!("{recv}.{}({})", camel(&call.method), args.join(", "))
}

fn kt_say(c: &mut Code, parts: &[Part]) {
    let atoms = groups(
        parts,
        &|t| esc(t).replace('$', "\\$"),
        &|var, field, _| format!("${{{var}.{}}}", camel(field)),
        "",
    );
    c.text_call("println(", &atoms, "", &|t| format!("\"{t}\""), " +", ")");
}

fn kt_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => c.line(&format!("val {var} = {}", kt_call(call))),
            Stmt::Do { call } => c.line(&kt_call(call)),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("for ({item} in {list}) {{"));
                c.indent();
                kt_steps(c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => kt_say(c, parts),
        }
    }
}

/// Kotlin: a failed call throws; the program ends with it.
pub fn kotlin(_api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let mut c = Code::new("    ").hugging();
    c.line("import com.azlin.sync.*");
    c.blank();
    c.line("fun main() {");
    c.indent();
    kt_steps(&mut c, &case.steps);
    c.dedent();
    c.line("}");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// Scala

fn scala_say(c: &mut Code, parts: &[Part]) {
    let atoms = groups(
        parts,
        &|t| esc(t).replace('$', "$$"),
        &|var, field, _| format!("${{{var}.get{}}}", pascal(field)),
        "",
    );
    let quote = |t: &str| {
        if t.contains("${") || t.contains("$$") {
            format!("s\"{t}\"")
        } else {
            format!("\"{t}\"")
        }
    };
    c.text_call("println(", &atoms, "", &quote, " +", ")");
}

fn scala_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => dq(s),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("{ty}.{variant}.value"),
    }
}

fn scala_call(call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(scala_arg).collect();
    let recv = match &call.recv {
        Recv::Static(t) => t.clone(),
        Recv::Var(v) => v.clone(),
    };
    format!("{recv}.{}({})", camel(&call.method), args.join(", "))
}

fn scala_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => c.line(&format!("val {var} = {}", scala_call(call))),
            Stmt::Do { call } => c.line(&scala_call(call)),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("{list}.forEach {{ {item} =>"));
                c.indent();
                scala_steps(c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => scala_say(c, parts),
        }
    }
}

/// Scala: the Java classes; a failed call throws; the program ends with it.
pub fn scala(_api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let mut c = Code::new("  ").hugging();
    c.line("import com.azlin.sync._");
    c.blank();
    c.line("object Example {");
    c.indent();
    c.line("def main(args: Array[String]): Unit = {");
    c.indent();
    scala_steps(&mut c, &case.steps);
    c.dedent();
    c.line("}");
    c.dedent();
    c.line("}");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// C#

fn cs_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => dq(s),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { ty, variant } => format!("{ty}.{variant}"),
    }
}

fn cs_call(call: &Call) -> String {
    let args: Vec<String> = call.args.iter().map(cs_arg).collect();
    let recv = match &call.recv {
        Recv::Static(t) => t.clone(),
        Recv::Var(v) => v.clone(),
    };
    format!("{recv}.{}({})", pascal(&call.method), args.join(", "))
}

fn cs_say(c: &mut Code, parts: &[Part]) {
    let atoms = groups(
        parts,
        &|t| esc(t).replace('{', "{{").replace('}', "}}"),
        &|var, field, _| format!("{{{var}.{}}}", pascal(field)),
        "",
    );
    c.text_call("Console.WriteLine(", &atoms, "", &|t| format!("$\"{t}\""), " +", ");");
}

fn cs_steps(api: &Api, c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => {
                let using = matches!(&call.ret, Ret::Class(k) if is_handle(api, k));
                c.line(&format!(
                    "{}var {var} = {};",
                    if using { "using " } else { "" },
                    cs_call(call)
                ));
            }
            Stmt::Do { call } => c.line(&format!("{};", cs_call(call))),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("foreach (var {item} in {list})"));
                c.line("{");
                c.indent();
                cs_steps(api, c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => cs_say(c, parts),
        }
    }
}

/// C#: a failed call throws; the program ends with it. `using var` closes the handles.
pub fn csharp(api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let mut c = Code::new("    ").hugging();
    c.line("using System;");
    c.line("using AzlinSync;");
    c.blank();
    cs_steps(api, &mut c, &case.steps);
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// Swift

fn swift_arg(a: &Arg) -> String {
    match a {
        Arg::Str(s) => dq(s).replace('\\', "\\"),
        Arg::Int(n) => n.to_string(),
        Arg::Enum { variant, .. } => {
            let mut chars = variant.chars();
            let first = chars.next().map(|c| c.to_ascii_lowercase()).unwrap_or('x');
            format!(".{first}{}", chars.as_str())
        }
    }
}

/// The first argument has no label, the others carry the name of their parameter.
fn swift_call(call: &Call) -> String {
    let args: Vec<String> = call
        .args
        .iter()
        .zip(&call.params)
        .enumerate()
        .map(|(i, (a, p))| {
            if i == 0 {
                swift_arg(a)
            } else {
                format!("{}: {}", camel(&p.name), swift_arg(a))
            }
        })
        .collect();
    let recv = match &call.recv {
        Recv::Static(t) => t.clone(),
        Recv::Var(v) => v.clone(),
    };
    let try_ = if call.fallible { "try " } else { "" };
    format!("{try_}{recv}.{}({})", camel(&call.method), args.join(", "))
}

fn swift_say(c: &mut Code, parts: &[Part]) {
    let atoms = groups(
        parts,
        &esc,
        &|var, field, _| format!("\\({var}.{})", camel(field)),
        "",
    );
    c.text_call("print(", &atoms, "", &|t| format!("\"{t}\""), " +", ")");
}

fn swift_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => c.line(&format!("let {var} = {}", swift_call(call))),
            Stmt::Do { call } => c.line(&swift_call(call)),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("for {item} in {list} {{"));
                c.indent();
                swift_steps(c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => swift_say(c, parts),
        }
    }
}

/// Swift: a failed call throws, so every call that can fail is written with `try`. The program
/// ends with the error.
pub fn swift(_api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let mut c = Code::new("    ").wrapping(false);
    c.line("import AzlinSync");
    c.blank();
    swift_steps(&mut c, &case.steps);
    c.finish()
}
