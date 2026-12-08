//! Node.js koffi codegen printer for `azul` (`doc/src/codegen/v2/lang_node`).
//!
//! CSS values call the raw C exports on `azul.__lib` with plain JS objects for
//! structs/unions (wrapper classes consume arguments and cannot be nested) before
//! wrapping the result; DOM and app code use the fluent wrapper classes
//! (`lang_node/wrappers.rs`).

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
            is_dom_item, one_line, optional_or_unit_limitation, registration_note,
            wrapper_struct_limitation, WrapperDom, WrapperDomSyntax,
        },
        escape_quoted, expr_doc, item_comments, item_doc, unicode_braced, variant_ctor_method,
        ConcatPart, ExprSyntax, MethodLayout,
    },
    lower_types::union_tag,
    CodegenBackend, GeneratedFile,
};

/// The Node.js printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct Node;

/// `{ Variant: { tag: n, payload: x } }` for a union koffi builds from a
/// plain object (shared with the other koffi/luajit-style printers).
pub(crate) fn object_union(ty: &str, variant: &str, args: Vec<Doc>, broken: bool, kv: &str) -> Doc {
    let tag = union_tag(ty, variant).unwrap_or(0);
    let mut inner = vec![Doc::text(format!("tag{kv}{tag}"))];
    if let Some(payload) = args.into_iter().next() {
        inner.push(Doc::cat(vec![Doc::text(format!("payload{kv}")), payload]));
    }
    Doc::list(
        "{",
        vec![Doc::cat(vec![
            Doc::text(format!("{variant}{kv}")),
            Doc::list("{", inner, ", ", "}", true, broken, false),
        ])],
        ", ",
        "}",
        true,
        broken,
        false,
    )
}

impl ExprSyntax for Node {
    fn int(&self, value: i128, _ty: Prim) -> String {
        value.to_string()
    }

    fn float(&self, text: &str, _ty: Prim) -> String {
        match text {
            "nan" => "NaN".to_string(),
            "inf" => "Infinity".to_string(),
            "-inf" => "-Infinity".to_string(),
            _ => text.to_string(),
        }
    }

    fn boolean(&self, b: bool) -> String {
        b.to_string()
    }

    fn string(&self, s: &str) -> Doc {
        Doc::text(format!(
            "azul._azString(\"{}\")",
            escape_quoted(s, &[], &unicode_braced)
        ))
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(format!("lib.Az{class}_{}", snake_to_lower_camel(method)), args, broken)
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc {
        match shape {
            EnumShape::CLike => Doc::text(format!("azul.{ty}.{variant}")),
            EnumShape::Tagged => Doc::call(
                format!("lib.Az{ty}_{}", variant_ctor_method(variant)),
                args,
                broken,
            ),
            EnumShape::TaggedShadowed | EnumShape::Generic { .. } => {
                object_union(ty, variant, args, broken, ": ")
            }
        }
    }

    fn strukt(&self, _ty: &str, fields: Vec<(String, Doc)>, broken: bool) -> Doc {
        let fields = fields
            .into_iter()
            .map(|(k, v)| Doc::cat(vec![Doc::text(format!("{k}: ")), v]))
            .collect();
        Doc::list("{", fields, ", ", "}", true, broken, true)
    }

    fn vec(&self, ty: &str, _elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            return Doc::text(format!("lib.Az{ty}_create()"));
        }
        let n = items.len();
        Doc::cat(vec![
            Doc::text(format!("lib.Az{ty}_copyFromPtr(")),
            Doc::list("[", items, ", ", "]", false, broken, true),
            Doc::text(format!(", {n})")),
        ])
    }

    fn unsupported(&self, what: &str) -> Doc {
        Doc::text(format!("undefined /* not expressible: {} */", super::block_comment_safe(what)))
    }
}

/// JS reserved words (the list of `lang_node`'s `sanitize_js_identifier`),
/// the names strict mode forbids as parameters, and the names a parameter
/// must not shadow (`azul` is the bindings' module, `lib` its raw layer).
static RESERVED: &[&str] = &[
    "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do",
    "else", "enum", "export", "extends", "false", "finally", "for", "function", "if", "import",
    "in", "instanceof", "new", "null", "return", "super", "switch", "this", "throw", "true",
    "try", "typeof", "var", "void", "while", "with", "yield", "let", "static", "implements",
    "interface", "package", "private", "protected", "public", "await", "async", "eval",
    "arguments", "azul", "lib",
];

/// A parameter's JS name (a reserved one gets a `_`, like the bindings'
/// `withClass(class_)`).
fn js_param(name: &Ident) -> String {
    let n = name.lower_camel();
    if RESERVED.contains(&n.as_str()) {
        format!("{n}_")
    } else {
        n
    }
}

/// A double-quoted JS string literal.
fn js_str(s: &str) -> String {
    format!("\"{}\"", escape_quoted(s, &[], &unicode_braced))
}

/// The DOM through the wrapper classes (`azul.Dom`, `azul.SmallAriaInfo`).
#[derive(Debug, Copy, Clone, Default)]
struct NodeDom;

impl WrapperDomSyntax for NodeDom {
    fn base(&self) -> &dyn ExprSyntax {
        &Node
    }

    fn native_string(&self, s: &str) -> Doc {
        Doc::text(js_str(s))
    }

    fn factory(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(format!("azul.{class}.{}", snake_to_lower_camel(method)), args, broken)
    }

    fn method(&self, recv: Doc, _class: &str, method: &str, args: Vec<Doc>, layout: MethodLayout) -> Doc {
        Doc::chained(
            recv,
            Doc::call(format!(".{}", snake_to_lower_camel(method)), args, layout.args_tall),
        )
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, _broken: bool) -> Doc {
        match (shape, variant) {
            (EnumShape::CLike, _) => Doc::text(format!("azul.{ty}.{variant}")),
            (_, "Some") => args.into_iter().next().unwrap_or_else(|| Doc::text("null")),
            _ => Doc::text("null"),
        }
    }

    fn list(&self, ty: &str, _elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            return Doc::text(format!("azul.{ty}.create()"));
        }
        Doc::cat(vec![
            Doc::text(format!("azul.{ty}.fromList(")),
            Doc::list("[", items, ", ", "]", false, broken, true),
            Doc::text(")"),
        ])
    }

    fn limitation(&self, e: &Expr) -> Option<String> {
        optional_or_unit_limitation(e).or_else(|| wrapper_struct_limitation(e))
    }

    fn param(&self, name: &Ident) -> Doc {
        Doc::text(js_param(name))
    }

    fn concat(&self, parts: &[ConcatPart<'_>]) -> Doc {
        Doc::text(
            parts
                .iter()
                .map(|p| match p {
                    ConcatPart::Lit(s) => js_str(s),
                    ConcatPart::Param(i) => js_param(i),
                })
                .collect::<Vec<_>>()
                .join(" + "),
        )
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `renderCard("Hi", title)`: another function of the module (named
    /// like `dom_item_fn` names it).
    fn item_call(&self, item: &Ident, _params: &[Ident], args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(item.lower_camel(), args, broken)
    }
}

/// A DOM item: a function whose parameters (JS strings) default to the
/// values the item was made with.
fn dom_item_fn(item: &Item) -> String {
    let syntax = WrapperDom(NodeDom);
    let mut out = String::new();
    for line in &item_comments(&syntax, item) {
        let _ = writeln!(out, "// {line}");
    }
    let name = item.name.lower_camel();
    let params = item
        .params
        .iter()
        .map(|p| {
            p.default.as_ref().map_or_else(
                || js_param(&p.name),
                |d| format!("{} = {}", js_param(&p.name), expr_doc(&syntax, d).flat()),
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    match item_doc(&syntax, item) {
        Ok(doc) => { let _ = write!(
            out,
            "function {name}({params}) {{\n    return {};\n}}\n",
            render(&doc, "    ", 1)
        ); },
        Err(reason) => { let _ = write!(
            out,
            "// not expressible with the Node bindings: {reason}\nfunction {name}({params}) {{\n    \
             return undefined;\n}}\n"
        ); },
    }
    out
}

/// Why the Node bindings cannot register a component library.
const NO_REGISTRATION: &str = "the Node bindings build neither: ComponentDef and ComponentLibrary \
                               have no static factory, and AzComponentRenderFn and \
                               AzRegisterComponentLibraryFnType are opaque `void *` types in the \
                               koffi declarations that registerCallback does not cover";

/// The app's `main.js` around a DOM module (`m.app`).
fn app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let root = app.root.lower_camel();
    let body = if app.is_body {
        format!("{root}()")
    } else {
        format!("azul.Dom.createBody().withChild({root}())")
    };
    format!(
        "// {} - generated by AzBuilder (azul-css codegen, Node.js).\n'use strict';\nconst azul = \
         require('azul');\nconst {{ {root} }} = require('./ui');\n\n// The app's data: the layout \
         callback gets it back.\nconst appData = {{}};\n\nfunction layout(_data, _info) {{\n    \
         return {body};\n}}\n\nconst window = azul.WindowCreateOptions.create(layout).with({{\n    \
         windowState: {{ title: {} }},\n}});\n\nazul.App.create(appData, \
         azul.AppConfig.create()).run(window);\n",
        one_line(&app.title),
        js_str(&app.title)
    )
}

/// The `package.json` of a project named `name`.
fn package_json(name: &str) -> String {
    format!(
        "{{\n  \"name\": \"{name}\",\n  \"version\": \"0.1.0\",\n  \"private\": true,\n  \"main\": \
         \"main.js\",\n  \"dependencies\": {{\n    \"azul\": \"file:./azul-node\",\n    \"koffi\": \
         \"^2.16.3\"\n  }}\n}}\n"
    )
}

fn item_fn(item: &Item) -> String {
    let mut out = String::new();
    for line in &item_comments(&Node, item) {
        let _ = writeln!(out, "// {line}");
    }
    let name = item.name.lower_camel();
    match item_doc(&Node, item) {
        Ok(doc) => { let _ = write!(
            out,
            "function {name}() {{\n    return new azul.{}({});\n}}\n",
            item.ty,
            render(&doc, "    ", 1)
        ); },
        Err(reason) => { let _ = write!(
            out,
            "// not expressible with the Node bindings: {reason}\nfunction {name}() {{\n    return \
             undefined;\n}}\n"
        ); },
    }
    out
}

impl CodegenBackend for Node {
    fn lang(&self) -> &'static str {
        "node"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["js", "javascript", "nodejs"]
    }

    fn display_name(&self) -> &'static str {
        "Node.js"
    }

    fn extension(&self) -> &'static str {
        "js"
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_module(&self, m: &Module) -> String {
        // The raw layer (`lib`) serves CSS values only; a module without DOM
        // keeps its exact layout.
        let css = !m.is_dom() || m.items.iter().any(|i| !is_dom_item(i));
        let mut out = String::from(
            "// Generated by azul-css codegen (Node.js). Do not edit by hand.\n'use strict';\nconst \
             azul = require('azul');\n",
        );
        if css {
            out.push_str("const lib = azul.__lib;\n");
        }
        for item in &m.items {
            out.push('\n');
            if is_dom_item(item) {
                out.push_str(&dom_item_fn(item));
            } else {
                out.push_str(&item_fn(item));
            }
        }
        let names: Vec<String> = m.items.iter().map(|i| i.name.lower_camel()).collect();
        let _ = write!(out, "\nmodule.exports = {{ {} }};\n", names.join(", "));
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
                    path: "package.json".to_string(),
                    contents: package_json("azul-app"),
                },
                GeneratedFile {
                    path: "ui.js".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "main.js".to_string(),
                    contents: app_main(m),
                },
            ];
        }
        let names: Vec<String> = m.items.iter().map(|i| i.name.lower_camel()).collect();
        let mut main = format!(
            "'use strict';\nconst {{ {} }} = require('./styles');\n",
            names.join(", ")
        );
        for name in &names {
            let _ = write!(
                main,
                "\nconst {name}Value = {name}();\nconsole.log(`{name}: ${{{name}Value.raw.len}} properties`);\n"
            );
        }
        vec![
            GeneratedFile {
                path: "package.json".to_string(),
                contents: package_json("azul-styles"),
            },
            GeneratedFile {
                path: "styles.js".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "main.js".to_string(),
                contents: main,
            },
        ]
    }
}
