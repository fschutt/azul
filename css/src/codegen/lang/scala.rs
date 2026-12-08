//! Scala DOM code generator on the Java bindings (`doc/src/codegen/v2/lang_java`).
//!
//! Scala calls the Java wrapper classes of `package com.azul` directly (`Button.create(..)`,
//! `.withButtonType(..)`, `StringVec.of("a", "b")`), so the printer spells what the Java printer
//! spells, in Scala syntax: `def`, no semicolons, a chain with the dot at the start of a line.
//! CSS values go through the raw JNA layer of the Java binding, which has no Scala idiom yet:
//! the printer says so instead of printing them.

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::fmt::Write;

use crate::codegen::{
    doc::{render, Doc},
    ir::{snake_to_lower_camel, EnumShape, Expr, Ident, Item, Module, Prim},
    lang::{
        dom::{
            is_dom_item, optional_or_unit_limitation, registration_note,
            wrapper_struct_limitation, WrapperDom, WrapperDomSyntax,
        },
        escape_quoted, item_comments, item_doc, java::native_class, unicode_utf16, ConcatPart,
        ExprSyntax, MethodLayout,
    },
    CodegenBackend, GeneratedFile,
};

/// The Scala printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct Scala;

/// Scala keywords, in backticks when used as a name.
static KEYWORDS: &[&str] = &[
    "abstract", "case", "catch", "class", "def", "do", "else", "extends", "false", "final",
    "finally", "for", "forSome", "if", "implicit", "import", "lazy", "match", "new", "null",
    "object", "override", "package", "private", "protected", "return", "sealed", "super", "this",
    "throw", "trait", "try", "true", "type", "val", "var", "while", "with", "yield", "given",
    "enum", "export", "then", "using",
];

/// A name as Scala spells it (a keyword in backticks, the way the Java
/// bindings' `withClass(class_)` is called).
fn name(n: &str) -> String {
    if KEYWORDS.contains(&n) {
        format!("`{n}`")
    } else {
        n.to_string()
    }
}

/// A parameter's Scala name.
fn scala_param(p: &Ident) -> String {
    name(&p.lower_camel())
}

/// A Scala `String` literal (`$` is no escape: only an interpolated string reads it).
fn scala_str(s: &str) -> String {
    format!("\"{}\"", escape_quoted(s, &[], &unicode_utf16))
}

/// Numbers and booleans the way the Java wrapper methods take them (JNA maps a C `bool` to a
/// `byte`). Every other node never reaches this syntax: the DOM goes through [`ScalaDom`].
impl ExprSyntax for Scala {
    fn int(&self, value: i128, ty: Prim) -> String {
        match ty {
            Prim::U8 | Prim::I8 | Prim::Bool => format!("{value}.toByte"),
            Prim::U16 | Prim::I16 => format!("{value}.toShort"),
            Prim::U64 | Prim::I64 | Prim::Usize | Prim::Isize => format!("{value}L"),
            _ => value.to_string(),
        }
    }

    fn float(&self, text: &str, ty: Prim) -> String {
        let (t, suffix) = if ty == Prim::F64 { ("Double", "") } else { ("Float", "f") };
        match text {
            "nan" => format!("{t}.NaN"),
            "inf" => format!("{t}.PositiveInfinity"),
            "-inf" => format!("{t}.NegativeInfinity"),
            _ => format!("{text}{suffix}"),
        }
    }

    fn boolean(&self, b: bool) -> String {
        format!("{}.toByte", u8::from(b))
    }

    fn string(&self, s: &str) -> Doc {
        Doc::text(scala_str(s))
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(format!("{class}.{}", snake_to_lower_camel(method)), args, broken)
    }

    fn variant(&self, ty: &str, _shape: EnumShape, variant: &str, _args: Vec<Doc>, _broken: bool) -> Doc {
        Doc::text(format!("{ty}.{variant}.value"))
    }

    fn strukt(&self, ty: &str, _fields: Vec<(String, Doc)>, _broken: bool) -> Doc {
        self.unsupported(&format!("a raw {ty} struct literal"))
    }

    fn vec(&self, ty: &str, _elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(format!("{ty}.of"), items, broken)
    }

    fn unsupported(&self, what: &str) -> Doc {
        Doc::text(format!("???  /* not expressible: {} */", super::block_comment_safe(what)))
    }
}

/// The DOM through the Java wrapper classes (`Dom`, `Button`, `StringVec`, ..).
#[derive(Debug, Copy, Clone, Default)]
struct ScalaDom;

impl WrapperDomSyntax for ScalaDom {
    fn base(&self) -> &dyn ExprSyntax {
        &Scala
    }

    fn native_string(&self, s: &str) -> Doc {
        Doc::text(scala_str(s))
    }

    fn factory(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        if super::java::NO_WRAPPER_CLASSES.contains(&class) {
            // a plain struct without a wrapper class: the raw function returns the value its methods
            // take. A static method of the Java class is called on the class (Scala has no
            // `INSTANCE.method` shorthand for a static method).
            return Doc::call(
                format!("{}.Az{class}_{}", native_class(class), snake_to_lower_camel(method)),
                args,
                broken,
            );
        }
        Doc::call(format!("{class}.{}", snake_to_lower_camel(method)), args, broken)
    }

    /// A chain with the dot at the start of each line, which Scala continues.
    fn method(&self, recv: Doc, _class: &str, method: &str, args: Vec<Doc>, layout: MethodLayout) -> Doc {
        Doc::chained(
            recv,
            Doc::call(format!(".{}", name(&snake_to_lower_camel(method))), args, layout.args_tall),
        )
    }

    /// The Java enum's number (`ButtonType.Primary.value`), or an optional: the value, or `null`.
    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, _broken: bool) -> Doc {
        match (shape, variant) {
            (EnumShape::CLike, _) => Doc::text(format!("{ty}.{variant}.value")),
            (_, "Some") => args.into_iter().next().unwrap_or_else(|| Doc::text("null")),
            _ => Doc::text("null"),
        }
    }

    /// `StringVec.of("a", "b")`, the Java varargs constructor every Vec class has.
    fn list(&self, ty: &str, _elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            return Doc::text(format!("{ty}.create()"));
        }
        Doc::call(format!("{ty}.of"), items, broken)
    }

    fn limitation(&self, e: &Expr) -> Option<String> {
        optional_or_unit_limitation(e).or_else(|| wrapper_struct_limitation(e))
    }

    fn param(&self, name: &Ident) -> Doc {
        Doc::text(scala_param(name))
    }

    fn concat(&self, parts: &[ConcatPart<'_>]) -> Doc {
        Doc::text(
            parts
                .iter()
                .map(|p| match p {
                    ConcatPart::Lit(s) => scala_str(s),
                    ConcatPart::Param(i) => scala_param(i),
                })
                .collect::<Vec<_>>()
                .join(" + "),
        )
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `renderCard("Hi", title)`: another method of the same object.
    fn item_call(&self, item: &Ident, _params: &[Ident], args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(name(&item.lower_camel()), args, broken)
    }
}

/// A DOM item: a method taking its parameters as `String`s, with the values the item was made
/// with as defaults.
fn dom_item_def(item: &Item) -> String {
    let syntax = WrapperDom(ScalaDom);
    let mut out = String::new();
    for line in &item_comments(&syntax, item) {
        let _ = writeln!(out, "  // {line}");
    }
    let fname = name(&item.name.lower_camel());
    let params = item
        .params
        .iter()
        .map(|p| match &p.default {
            Some(Expr::Str(d)) => format!("{}: String = {}", scala_param(&p.name), scala_str(d)),
            _ => format!("{}: String", scala_param(&p.name)),
        })
        .collect::<Vec<_>>()
        .join(", ");
    match item_doc(&syntax, item) {
        Ok(doc) => {
            let _ = write!(
                out,
                "  def {fname}({params}): Dom =\n    {}\n",
                render(&doc, "  ", 2)
            );
        }
        Err(reason) => {
            let _ = write!(
                out,
                "  // not expressible with the Scala bindings: {reason}\n  def {fname}({params}): Dom = null\n"
            );
        }
    }
    out
}

/// A CSS item: the Java binding builds these values through its raw JNA layer, which Scala has
/// no idiom for yet.
fn css_item_def(item: &Item) -> String {
    format!(
        "  // not expressible with the Scala bindings: CSS values go through the raw JNA layer of \
         the Java binding, which the Scala printer does not spell\n  def {}(): AnyRef = null\n",
        name(&item.name.lower_camel())
    )
}

/// Why the Scala bindings cannot register a component library (they are the Java bindings).
const NO_REGISTRATION: &str = "the Scala code calls the Java bindings, which build neither: \
                               ComponentDef and ComponentLibrary have no public factory, and the \
                               host-invoker callbacks do not cover ComponentRenderFn, a raw \
                               function pointer that returns its ResultStyledDomRenderDomError \
                               by value";

impl CodegenBackend for Scala {
    fn lang(&self) -> &'static str {
        "scala"
    }

    fn display_name(&self) -> &'static str {
        "Scala"
    }

    fn extension(&self) -> &'static str {
        "scala"
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_module(&self, m: &Module) -> String {
        let object = if m.is_dom() { "AzulUi" } else { "AzulStyles" };
        let mut out = String::from(
            "// Generated by azul-css codegen (Scala). Do not edit by hand.\npackage com.azul\n",
        );
        let _ = write!(out, "\nobject {object} {{\n");
        for (i, item) in m.items.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            if is_dom_item(item) {
                out.push_str(&dom_item_def(item));
            } else {
                out.push_str(&css_item_def(item));
            }
        }
        out.push_str("}\n");
        if let Some(lib) = &m.library {
            out.push('\n');
            for line in registration_note(lib, NO_REGISTRATION) {
                let _ = writeln!(out, "// {line}");
            }
        }
        out
    }

    fn emit_project_files(&self, m: &Module) -> Vec<GeneratedFile> {
        let file = if m.is_dom() { "AzulUi.scala" } else { "AzulStyles.scala" };
        vec![
            GeneratedFile {
                path: "project.scala".to_string(),
                contents: format!(
                    "//> using dep rs.azul:azul:{}\n//> using repository https://azul.rs/ui/maven\n",
                    crate::codegen::AZUL_VERSION
                ),
            },
            GeneratedFile {
                path: file.to_string(),
                contents: self.emit_module(m),
            },
        ]
    }
}
