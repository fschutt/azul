//! The languages with a managed runtime: C#, Java, Kotlin, Scala and Swift.
//!
//! A failed call throws. A handle (a class with methods) is released at the end of its block with
//! the language's own construct: `using`, try-with-resources, `use`, `Using.Manager`. Swift
//! releases a value when the last reference goes.

use super::text::{camel, dq, esc, pascal, Code};
use crate::docgen::sync_sdk::model::*;

/// True for a class with methods: a handle that is closed after use.
fn is_handle(api: &Api, class: &str) -> bool {
    api.class(class).is_some_and(|c| !c.methods.is_empty())
}

/// The declared type of a variable made from a call result.
fn type_name(ret: &Ret) -> String {
    match ret {
        Ret::Class(c) => c.clone(),
        Ret::List(c) => format!("{c}Vec"),
        Ret::Unit => "void".to_string(),
        Ret::Other(t) => t.clone(),
    }
}

/// How many steps at the start of the use case make a handle. Java, Kotlin and Scala open these
/// in one block.
fn leading_handles(api: &Api, steps: &[Stmt]) -> usize {
    steps
        .iter()
        .take_while(|s| matches!(s, Stmt::Let { call, .. }
            if matches!(&call.ret, Ret::Class(c) if is_handle(api, c))))
        .count()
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
    c.chain("System.out.println(", &items, " + ", false, ");");
}

fn java_steps(c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => {
                c.line(&format!("{} {var} = {};", type_name(&call.ret), java_call(call)))
            }
            Stmt::Do { call } => c.line(&format!("{};", java_call(call))),
            Stmt::Each { item, list, elem, body } => {
                c.line(&format!("for ({elem} {item} : {list}) {{"));
                c.indent();
                java_steps(c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => java_say(c, parts),
        }
    }
}

/// Java: a failed call throws a `RuntimeException`; try-with-resources closes the handles.
pub fn java(api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let mut c = Code::new("    ");
    c.line("import com.azul.*;");
    c.blank();
    c.line("public class Example {");
    c.indent();
    c.line("public static void main(String[] args) {");
    c.indent();
    let n = leading_handles(api, &case.steps);
    let resources: Vec<String> = case.steps[..n]
        .iter()
        .filter_map(|s| match s {
            Stmt::Let { var, call } => {
                Some(format!("{} {var} = {}", type_name(&call.ret), java_call(call)))
            }
            _ => None,
        })
        .collect();
    c.line(&format!("try ({}) {{", resources.join(";\n             ")));
    c.indent();
    java_steps(&mut c, &case.steps[n..]);
    c.dedent();
    c.line("} catch (RuntimeException err) {");
    c.indent();
    c.line("System.err.println(\"sync error: \" + err.getMessage());");
    c.dedent();
    c.line("}");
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

fn kt_say(parts: &[Part]) -> String {
    let mut s = String::from("println(\"");
    for p in parts {
        match p {
            Part::Lit(t) => s.push_str(&esc(t).replace('$', "\\$")),
            Part::Str { var, field } | Part::Int { var, field } => {
                s.push_str(&format!("${{{var}.{}}}", camel(field)));
            }
        }
    }
    s.push_str("\")");
    s
}

fn kt_steps(api: &Api, c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => c.line(&format!("val {var} = {}", kt_call(call))),
            Stmt::Do { call } => c.line(&kt_call(call)),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("for ({item} in {list}) {{"));
                c.indent();
                kt_steps(api, c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => c.line(&kt_say(parts)),
        }
    }
}

/// Kotlin: a failed call throws; `use` closes the handles.
pub fn kotlin(api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let mut c = Code::new("    ");
    c.line("import com.azul.*");
    c.blank();
    c.line("fun main() {");
    c.indent();
    c.line("try {");
    c.indent();
    let n = leading_handles(api, &case.steps);
    for s in &case.steps[..n] {
        if let Stmt::Let { var, call } = s {
            c.line(&format!("{}.use {{ {var} ->", kt_call(call)));
            c.indent();
        }
    }
    kt_steps(api, &mut c, &case.steps[n..]);
    for _ in 0..n {
        c.dedent();
        c.line("}");
    }
    c.dedent();
    c.line("} catch (err: RuntimeException) {");
    c.indent();
    c.line("System.err.println(\"sync error: ${err.message}\")");
    c.dedent();
    c.line("}");
    c.dedent();
    c.line("}");
    c.finish()
}

// ---------------------------------------------------------------------------------------------
// Scala

fn scala_say(parts: &[Part]) -> String {
    let mut s = String::from("println(s\"");
    for p in parts {
        match p {
            Part::Lit(t) => s.push_str(&esc(t).replace('$', "$$")),
            Part::Str { var, field } | Part::Int { var, field } => {
                s.push_str(&format!("${{{var}.get{}}}", pascal(field)));
            }
        }
    }
    s.push_str("\")");
    s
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

fn scala_steps(api: &Api, c: &mut Code, steps: &[Stmt]) {
    for s in steps {
        match s {
            Stmt::Let { var, call } => {
                if matches!(&call.ret, Ret::Class(k) if is_handle(api, k)) {
                    c.line(&format!("val {var} = use({})", scala_call(call)));
                } else {
                    c.line(&format!("val {var} = {}", scala_call(call)));
                }
            }
            Stmt::Do { call } => c.line(&scala_call(call)),
            Stmt::Each { item, list, body, .. } => {
                c.line(&format!("{list}.forEach {{ {item} =>"));
                c.indent();
                scala_steps(api, c, body);
                c.dedent();
                c.line("}");
            }
            Stmt::Say { parts } => c.line(&scala_say(parts)),
        }
    }
}

/// Scala: the Java classes; a failed call throws; `Using.Manager` closes the handles.
pub fn scala(api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let mut c = Code::new("  ");
    c.line("import com.azul._");
    c.line("import scala.util.Using");
    c.blank();
    c.line("object Example {");
    c.indent();
    c.line("def main(args: Array[String]): Unit =");
    c.indent();
    c.line("try {");
    c.indent();
    c.line("Using.Manager { use =>");
    c.indent();
    scala_steps(api, &mut c, &case.steps);
    c.dedent();
    c.line("}.get");
    c.dedent();
    c.line("} catch {");
    c.indent();
    c.line("case err: RuntimeException =>");
    c.indent();
    c.line("System.err.println(s\"sync error: ${err.getMessage}\")");
    c.dedent();
    c.dedent();
    c.line("}");
    c.dedent();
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

fn cs_say(parts: &[Part]) -> String {
    let mut s = String::from("Console.WriteLine($\"");
    for p in parts {
        match p {
            Part::Lit(t) => s.push_str(&esc(t).replace('{', "{{").replace('}', "}}")),
            Part::Str { var, field } | Part::Int { var, field } => {
                s.push_str(&format!("{{{var}.{}}}", pascal(field)));
            }
        }
    }
    s.push_str("\");");
    s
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
            Stmt::Say { parts } => c.line(&cs_say(parts)),
        }
    }
}

/// C#: a failed call throws; `using var` closes the handles.
pub fn csharp(api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let mut c = Code::new("    ");
    c.line("using System;");
    c.line("using Azul;");
    c.blank();
    c.line("try");
    c.line("{");
    c.indent();
    cs_steps(api, &mut c, &case.steps);
    c.dedent();
    c.line("}");
    c.line("catch (Exception err)");
    c.line("{");
    c.indent();
    c.line("Console.Error.WriteLine($\"sync error: {err.Message}\");");
    c.dedent();
    c.line("}");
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

fn swift_say(parts: &[Part]) -> String {
    let mut s = String::from("print(\"");
    for p in parts {
        match p {
            Part::Lit(t) => s.push_str(&esc(t)),
            Part::Str { var, field } | Part::Int { var, field } => {
                s.push_str(&format!("\\({var}.{})", camel(field)));
            }
        }
    }
    s.push_str("\")");
    s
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
            Stmt::Say { parts } => c.line(&swift_say(parts)),
        }
    }
}

/// Swift: a failed call throws, so every call that can fail is written with `try`.
pub fn swift(_api: &Api, case: &Case) -> String {
    let case = &case.renamed(&camel);
    let mut c = Code::new("    ");
    c.line("import Azul");
    c.blank();
    c.line("do {");
    c.indent();
    swift_steps(&mut c, &case.steps);
    c.dedent();
    c.line("} catch {");
    c.indent();
    c.line("print(\"sync error: \\(error)\")");
    c.dedent();
    c.line("}");
    c.finish()
}
