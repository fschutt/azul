//! D CSS and DOM code generator targeting `azul.d` (`doc/src/codegen/v2/lang_d`).
//!
//! Emits lowerCamel native API calls with trailing `_` on D keywords (`auto_`, `float_`),
//! positional `opCall` struct literals, and `~` string concatenation for DOM expressions.

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::fmt::Write;

use crate::codegen::{
    doc::{render, Doc},
    ir::{EnumShape, Ident, Item, Module, Prim},
    lang::{
        dom::{is_dom_item, one_line, registration_note},
        escape_quoted, expr_doc, is_droppable_vec, item_comments, item_doc, swift::swift_camel,
        unicode_u4, ConcatPart, ExprSyntax, MethodLayout,
    },
    CodegenBackend, GeneratedFile,
};

/// The D printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct D;

static KEYWORDS: &[&str] = &[
    "abstract", "alias", "align", "asm", "assert", "auto", "bool", "break", "byte", "case",
    "cast", "catch", "cdouble", "cent", "cfloat", "char", "class", "const", "continue", "creal",
    "dchar", "debug", "default", "delegate", "deprecated", "do", "double", "else", "enum",
    "export", "extern", "false", "final", "finally", "float", "for", "foreach",
    "foreach_reverse", "function", "goto", "idouble", "if", "ifloat", "immutable", "import",
    "in", "inout", "int", "interface", "invariant", "ireal", "is", "lazy", "long", "macro",
    "mixin", "module", "new", "nothrow", "null", "out", "override", "package", "pragma",
    "private", "protected", "public", "pure", "real", "ref", "return", "scope", "shared",
    "short", "static", "struct", "super", "switch", "synchronized", "template", "this", "throw",
    "true", "try", "typeid", "typeof", "ubyte", "ucent", "uint", "ulong", "union", "unittest",
    "ushort", "version", "void", "wchar", "while", "with",
];

/// Members every D aggregate already has (the wrappers suffix them too).
static RESERVED_MEMBERS: &[&str] = &[
    "init", "tag", "dup", "sizeof", "alignof", "mangleof", "stringof", "offsetof",
];

fn member(name: &str) -> String {
    let n = swift_camel(name);
    if KEYWORDS.contains(&n.as_str()) || RESERVED_MEMBERS.contains(&n.as_str()) {
        format!("{n}_")
    } else {
        n
    }
}

/// A parameter's D name: a keyword, or `string` (the parameter type), gets
/// a trailing `_`.
fn d_param(name: &Ident) -> String {
    let n = name.lower_camel();
    if KEYWORDS.contains(&n.as_str()) || n == "string" {
        format!("{n}_")
    } else {
        n
    }
}

/// A D string literal.
fn d_str(s: &str) -> String {
    format!("\"{}\"", escape_quoted(s, &[], &unicode_u4))
}

impl ExprSyntax for D {
    fn int(&self, value: i128, ty: Prim) -> String {
        match ty {
            Prim::Isize => format!("cast(ptrdiff_t) {value}"),
            Prim::Usize => format!("cast(size_t) {value}"),
            Prim::U32 => format!("{value}u"),
            Prim::U64 => format!("{value}UL"),
            Prim::I64 => format!("{value}L"),
            _ => value.to_string(),
        }
    }

    fn float(&self, text: &str, ty: Prim) -> String {
        let (t, suffix) = if ty == Prim::F64 { ("double", "") } else { ("float", "f") };
        match text {
            "nan" => format!("{t}.nan"),
            "inf" => format!("{t}.infinity"),
            "-inf" => format!("-{t}.infinity"),
            _ => format!("{text}{suffix}"),
        }
    }

    fn boolean(&self, b: bool) -> String {
        b.to_string()
    }

    fn string(&self, s: &str) -> Doc {
        Doc::text(format!("\"{}\"", escape_quoted(s, &[], &unicode_u4)))
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        if method == "create" {
            Doc::call(class.to_string(), args, broken)
        } else if let Some(rest) = method.strip_prefix("create_") {
            // A static `create_x` is `x` (`Dom.div()`); the CSS lowering
            // emits none of these.
            Doc::call(format!("{class}.{}", member(rest)), args, broken)
        } else {
            Doc::call(format!("{class}.{}", member(method)), args, broken)
        }
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc {
        // An optional text is the `Nullable!string` the constructors and methods of the binding take.
        if ty == "OptionString" && matches!(variant, "Some" | "None") {
            return args.into_iter().next().map_or_else(
                || Doc::text("Nullable!string.init"),
                |text| Doc::call("Nullable!string".to_string(), vec![text], false),
            );
        }
        match shape {
            EnumShape::CLike => Doc::text(format!("{ty}.{}", member(variant))),
            EnumShape::Tagged | EnumShape::TaggedShadowed | EnumShape::Generic { .. } => {
                Doc::call(format!("{ty}.{}", member(variant)), args, broken)
            }
        }
    }

    fn strukt(&self, ty: &str, fields: Vec<(String, Doc)>, broken: bool) -> Doc {
        Doc::call(ty.to_string(), fields.into_iter().map(|(_, v)| v).collect(), broken)
    }

    fn vec(&self, _ty: &str, _elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        Doc::list("[", items, ", ", "]", false, broken, true)
    }

    fn unsupported(&self, what: &str) -> Doc {
        Doc::text(format!("assert(0, {:?})", format!("not expressible: {what}")))
    }

    fn dom_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `.withChild(..)`: returns its receiver (`return this;`), chained.
    fn method(&self, recv: Doc, _class: &str, method: &str, args: Vec<Doc>, layout: MethodLayout) -> Doc {
        Doc::chained(recv, Doc::call(format!(".{}", member(method)), args, layout.args_tall))
    }

    fn param(&self, name: &Ident) -> Doc {
        Doc::text(d_param(name))
    }

    /// `"by " ~ author`.
    fn concat(&self, parts: &[ConcatPart<'_>]) -> Doc {
        Doc::text(
            parts
                .iter()
                .map(|p| match p {
                    ConcatPart::Lit(s) => d_str(s),
                    ConcatPart::Param(i) => d_param(i),
                })
                .collect::<Vec<_>>()
                .join(" ~ "),
        )
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `renderCard("Hi", title)`: another function of the module (D
    /// resolves module-level functions in any order; the `string`
    /// arguments are the default `native_string`).
    fn item_call(&self, item: &Ident, _params: &[Ident], args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(item.lower_camel(), args, broken)
    }
}

/// A DOM item: a function with `string` parameters that default to the
/// values the item was made with.
fn dom_item_fn(item: &Item) -> String {
    let mut out = String::new();
    for line in &item_comments(&D, item) {
        let _ = writeln!(out, "// {line}");
    }
    let name = item.name.lower_camel();
    let params = item
        .params
        .iter()
        .map(|p| {
            p.default.as_ref().map_or_else(
                || format!("string {}", d_param(&p.name)),
                |d| format!("string {} = {}", d_param(&p.name), expr_doc(&D, d).flat()),
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    match item_doc(&D, item) {
        Ok(doc) => { let _ = write!(
            out,
            "{} {name}({params})\n{{\n    return {};\n}}\n",
            item.ty,
            render(&doc, "    ", 1)
        ); },
        Err(reason) => { let _ = writeln!(out, "// not expressible with the D bindings: {reason}"); },
    }
    out
}

/// Why the D bindings cannot register a component library.
const NO_REGISTRATION: &str = "the D bindings cannot fill one: no wrapper hands out its raw value \
                               (`_take` and `_ptr` are `package` to the `azul` package), so an \
                               `extern (C)` render_fn cannot pass the Dom a render function \
                               builds to AzStyledDom_createFromDom";

/// The app's `source/main.d` around a DOM module (`m.app`) in module `ui`.
fn app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let root = format!("{}()", app.root.lower_camel());
    let body = if app.is_body {
        root
    } else {
        format!("Dom.body().withChild({root})")
    };
    format!(
        "// {} - generated by AzBuilder (azul-css codegen, D).\n// Copy target/codegen/d/ to \
         ./azul-d and libazul next to dub.json, then: dub run\nimport azul;\nimport ui;\n\n// The \
         app's data: the layout callback gets it back.\nfinal class AppData {{}}\n\nDom \
         layout(AppData data, LayoutCallbackInfo info)\n{{\n    return {body};\n}}\n\nvoid \
         main()\n{{\n    auto window = WindowCreateOptions(&layout);\n    \
         window.windowState.title = {};\n    auto app = App(new AppData, AppConfig());\n    \
         app.run(window);\n}}\n",
        one_line(&app.title),
        d_str(&app.title)
    )
}

/// The dub manifest of the app: an executable depending on the generated
/// D package (`target/codegen/d`, copied to `./azul-d`), linking the
/// libazul next to it.
const DUB_JSON: &str = r#"{
    "name": "azul-app",
    "description": "Generated by AzBuilder (azul-css codegen, D)",
    "targetType": "executable",
    "dependencies": {
        "azul": { "path": "azul-d" }
    },
    "lflags-posix": ["-L."]
}
"#;

fn item_fn(item: &Item) -> String {
    if is_dom_item(item) {
        return dom_item_fn(item);
    }
    let mut out = String::new();
    for line in &item_comments(&D, item) {
        let _ = writeln!(out, "// {line}");
    }
    let name = item.name.lower_camel();
    let ty = if is_droppable_vec(&item.ty) {
        "CssPropertyWithConditions[]".to_string()
    } else {
        item.ty.clone()
    };
    match item_doc(&D, item) {
        Ok(doc) => { let _ = write!(
            out,
            "{ty} {name}()\n{{\n    return {};\n}}\n",
            render(&doc, "    ", 1)
        ); },
        Err(reason) => { let _ = writeln!(out, "// not expressible with the D bindings: {reason}"); },
    }
    out
}

impl CodegenBackend for D {
    fn lang(&self) -> &'static str {
        "d"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["dlang"]
    }

    fn display_name(&self) -> &'static str {
        "D"
    }

    fn extension(&self) -> &'static str {
        "d"
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_module(&self, m: &Module) -> String {
        let module = if m.is_dom() { "ui" } else { "styles" };
        let mut out = format!(
            "// Generated by azul-css codegen (D). Do not edit by hand.\nmodule {module};\n\nimport \
             azul;\n"
        );
        for item in &m.items {
            out.push('\n');
            out.push_str(&item_fn(item));
        }
        if let Some(lib) = &m.library {
            out.push('\n');
            for line in registration_note(lib, NO_REGISTRATION) {
                let _ = writeln!(out, "// {line}");
            }
        }
        out
    }

    fn emit_project_files(&self, m: &Module) -> Vec<GeneratedFile> {
        if m.app.is_some() {
            return vec![
                GeneratedFile {
                    path: "dub.json".to_string(),
                    contents: DUB_JSON.to_string(),
                },
                GeneratedFile {
                    path: "source/ui.d".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "source/main.d".to_string(),
                    contents: app_main(m),
                },
            ];
        }
        let mut main = String::from(
            "// Copy target/codegen/azul.d and libazul next to this file, then:\n//   ldc2 main.d \
             styles.d azul.d -L-L. -L-lazul && ./main\nimport std.stdio;\nimport \
             styles;\n\nvoid main()\n{\n",
        );
        for item in &m.items {
            let name = item.name.lower_camel();
            let _ = write!(
                main,
                "    auto {name}Value = {name}();\n    writeln(\"{name}: \", {name}Value.length, \" \
                 properties\");\n"
            );
        }
        main.push_str("}\n");
        vec![
            GeneratedFile {
                path: "styles.d".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "main.d".to_string(),
                contents: main,
            },
        ]
    }
}
