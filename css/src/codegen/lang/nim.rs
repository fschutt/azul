//! Nim code generator for `azul.nim` (`doc/src/codegen/v2/lang_nim`).
//!
//! Emits raw `Az*` C calls and `{.union.}`/`azVec`/`azStr` constructors alongside `AzDom`
//! wrapper method chains (trailing `.` continuation) and a `{.cdecl.}` layout entry point.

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
        dom::{chained_dot_at_line_end, is_dom_item, one_line, registration_note},
        escape_quoted, item_comments, item_doc, unicode_braced, variant_ctor_method, ConcatPart,
        ExprSyntax, MethodLayout,
    },
    lower_types::union_tag,
    CodegenBackend, GeneratedFile,
};

/// The Nim printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct Nim;

static KEYWORDS: &[&str] = &[
    "addr", "and", "as", "asm", "bind", "block", "break", "case", "cast", "concept", "const",
    "continue", "converter", "defer", "discard", "distinct", "div", "do", "elif", "else", "end",
    "enum", "except", "export", "finally", "for", "from", "func", "if", "import", "in",
    "include", "interface", "is", "isnot", "iterator", "let", "macro", "method", "mixin", "mod",
    "nil", "not", "notin", "object", "of", "or", "out", "proc", "ptr", "raise", "ref", "return",
    "shl", "shr", "static", "template", "try", "tuple", "type", "using", "var", "when", "while",
    "xor", "yield",
];

/// Nim keywords compare style-insensitively; quote a name that matches one.
fn ident(name: &str) -> String {
    if KEYWORDS.contains(&name.to_ascii_lowercase().as_str()) {
        format!("`{name}`")
    } else {
        name.to_string()
    }
}

/// The names a DOM function's body uses that a parameter must not shadow:
/// the string helper, the wrapper procs it chains, the parameter type and
/// the implicit `result`.
static SHADOWED: &[&str] = &[
    "azStr", "azVec", "withChild", "withCss", "withId", "withClass", "string", "result",
];

/// Nim's identifier equality: the first character exactly, the rest
/// case-insensitively and ignoring `_`.
fn nim_same(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let mut c = s.chars();
        c.next().map_or_else(String::new, |f| {
            let mut out = f.to_string();
            out.extend(c.filter(|&ch| ch != '_').map(|ch| ch.to_ascii_lowercase()));
            out
        })
    };
    norm(a) == norm(b)
}

/// A parameter's Nim name: a keyword is quoted, a name the body uses gets
/// an `Arg` suffix (Nim identifiers cannot end in `_`).
fn nim_param(name: &Ident) -> String {
    let n = name.lower_camel();
    if SHADOWED.iter().any(|s| nim_same(s, &n)) {
        format!("{n}Arg")
    } else {
        ident(&n)
    }
}

/// A Nim string literal.
fn nim_str(s: &str) -> String {
    format!("\"{}\"", escape_quoted(s, &[], &unicode_braced))
}

impl ExprSyntax for Nim {
    fn int(&self, value: i128, ty: Prim) -> String {
        let suffix = match ty {
            Prim::U8 => "'u8",
            Prim::U16 => "'u16",
            Prim::U32 => "'u32",
            Prim::U64 => "'u64",
            Prim::I8 => "'i8",
            Prim::I16 => "'i16",
            Prim::I32 => "'i32",
            Prim::I64 => "'i64",
            Prim::Usize => return format!("csize_t({value})"),
            Prim::Isize | Prim::F32 | Prim::F64 | Prim::Bool => "",
        };
        format!("{value}{suffix}")
    }

    fn float(&self, text: &str, _ty: Prim) -> String {
        match text {
            "nan" => "NaN".to_string(),
            "inf" => "Inf".to_string(),
            "-inf" => "NegInf".to_string(),
            _ => text.to_string(),
        }
    }

    fn boolean(&self, b: bool) -> String {
        b.to_string()
    }

    fn string(&self, s: &str) -> Doc {
        Doc::text(format!("azStr(\"{}\")", escape_quoted(s, &[], &unicode_braced)))
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(format!("Az{class}_{}", snake_to_lower_camel(method)), args, broken)
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc {
        match shape {
            EnumShape::CLike => Doc::text(format!("Az{ty}.{}", ident(variant))),
            EnumShape::Tagged => Doc::call(
                format!("Az{ty}_{}", variant_ctor_method(variant)),
                args,
                broken,
            ),
            EnumShape::TaggedShadowed | EnumShape::Generic { .. } => {
                let tag = union_tag(ty, variant).unwrap_or(0);
                let mut inner = vec![Doc::text(format!("tag: {tag}"))];
                if let Some(payload) = args.into_iter().next() {
                    inner.push(Doc::cat(vec![Doc::text("payload: "), payload]));
                }
                Doc::call(
                    format!("Az{ty}"),
                    vec![Doc::cat(vec![
                        Doc::text(format!("{}: ", ident(variant))),
                        Doc::call(format!("Az{ty}Variant_{variant}"), inner, broken),
                    ])],
                    broken,
                )
            }
        }
    }

    fn strukt(&self, ty: &str, fields: Vec<(String, Doc)>, broken: bool) -> Doc {
        let fields = fields
            .into_iter()
            .map(|(k, v)| Doc::cat(vec![Doc::text(format!("{}: ", ident(&k))), v]))
            .collect();
        Doc::call(format!("Az{ty}"), fields, broken)
    }

    fn vec(&self, ty: &str, _elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            return Doc::text(format!("Az{ty}_create()"));
        }
        Doc::cat(vec![
            Doc::text(format!("azVec(Az{ty}_copyFromPtr, ")),
            Doc::list("[", items, ", ", "]", false, broken, true),
            Doc::text(")"),
        ])
    }

    fn unsupported(&self, what: &str) -> Doc {
        Doc::text(format!("(raise newException(ValueError, {:?}))", format!("not expressible: {what}")))
    }

    fn dom_limitation(&self) -> Option<&'static str> {
        None
    }

    /// The wrapper proc of a by-value `self` method (`withChild*(self: AzDom,
    /// ..): AzDom`, lowerCamel like `lang_nim/wrappers.rs` names it), in
    /// method call syntax.
    fn method(&self, recv: Doc, _class: &str, method: &str, args: Vec<Doc>, layout: MethodLayout) -> Doc {
        chained_dot_at_line_end(recv, Doc::call(snake_to_lower_camel(method), args, layout.args_tall))
    }

    fn param(&self, name: &Ident) -> Doc {
        Doc::text(format!("azStr({})", nim_param(name)))
    }

    /// `azStr("by " & author)`.
    fn concat(&self, parts: &[ConcatPart<'_>]) -> Doc {
        Doc::text(format!("azStr({})", nim_joined(parts)))
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `renderCard("Hi", title)`: another proc of the module (the module
    /// lists callees first, so it is declared above its caller).
    fn item_call(&self, item: &Ident, _params: &[Ident], args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(item.lower_camel(), args, broken)
    }

    /// A Nim `string` argument: `"Hi"`, `title`, `"by " & author`.
    fn native_string(&self, parts: &[ConcatPart<'_>]) -> Doc {
        Doc::text(nim_joined(parts))
    }
}

/// A Nim `string` joined from `parts` (`"by " & author`).
fn nim_joined(parts: &[ConcatPart<'_>]) -> String {
    if parts.is_empty() {
        return nim_str("");
    }
    parts
        .iter()
        .map(|p| match p {
            ConcatPart::Lit(s) => nim_str(s),
            ConcatPart::Param(i) => nim_param(i),
        })
        .collect::<Vec<_>>()
        .join(" & ")
}

/// The Vec helper (CSS values only); [`STR_HELPER`] follows it.
const VEC_HELPER: &str = r"template azVec(copy, items: untyped): untyped =
  block:
    var arr = items
    copy(addr arr[0], csize_t(arr.len))

";

const STR_HELPER: &str = r"proc azStr(s: string): AzString =
  AzString_fromUtf8(cast[ptr uint8](s.cstring), csize_t(s.len))
";

/// A DOM item: a proc with `string` parameters that default to the values
/// the item was made with.
fn dom_item_fn(item: &Item) -> String {
    let mut out = String::new();
    for line in &item_comments(&Nim, item) {
        let _ = writeln!(out, "# {line}");
    }
    let name = item.name.lower_camel();
    let params = item
        .params
        .iter()
        .map(|p| match &p.default {
            Some(Expr::Str(d)) => format!("{}: string = {}", nim_param(&p.name), nim_str(d)),
            _ => format!("{}: string", nim_param(&p.name)),
        })
        .collect::<Vec<_>>()
        .join(", ");
    match item_doc(&Nim, item) {
        Ok(doc) => { let _ = write!(
            out,
            "proc {name}*({params}): Az{} =\n  {}\n",
            item.ty,
            render(&doc, "  ", 1)
        ); },
        Err(reason) => { let _ = writeln!(
            out,
            "# not expressible with the Nim bindings: {reason}"
        ); },
    }
    out
}

/// Why the Nim bindings cannot register a component library.
const NO_REGISTRATION: &str = "a Nim render_fn cannot read the data model it is handed: \
                               azul.nim declares no constants for the union tags (azul.h's \
                               `AzOptionComponentDefaultValue_Tag_Some`, \
                               `AzComponentDefaultValue_Tag_String`), so it cannot tell a \
                               field's String default from its other variants without \
                               hard-coding tag numbers";

/// The app's `main.nim` around a DOM module (`m.app`) in `ui.nim`: the
/// binding's hello world (`examples/nim/hello-world.nim`) with an empty
/// model.
fn app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let root = format!("{}()", app.root.lower_camel());
    let body = if app.is_body {
        root
    } else {
        format!("AzDom_createBody().withChild({root})")
    };
    format!(
        r#"# {title_line} - generated by AzBuilder (azul-css codegen, Nim).
# Copy target/codegen/azul.nim and libazul next to this file, then:
#   nim c -d:release -r main.nim
import azul
import ui

# The app's data: the layout callback gets it back.
type
  AppData = object
    unused: uint8

var appDataTypeToken: uint8 = 0
proc appDataTypeId(): uint64 = cast[uint64](addr appDataTypeToken)

proc appDataDestructor(p: pointer) {{.cdecl.}} = discard

proc azStr(s: string): AzString =
  AzString_fromUtf8(cast[ptr uint8](s.cstring), csize_t(s.len))

proc appDataUpcast(model: AppData): AzRefAny =
  var local = model
  let blob = AzGlVoidPtrConst(`ptr`: cast[pointer](addr local), run_destructor: false)
  AzRefAny_newC(
    blob,
    csize_t(sizeof(AppData)),
    csize_t(alignof(AppData)),
    appDataTypeId(),
    azStr("AppData"),
    appDataDestructor,
    csize_t(0),
    csize_t(0))

proc layout(data: AzRefAny, info: AzLayoutCallbackInfo): AzDom {{.cdecl.}} =
  {body}

proc main() =
  let data = appDataUpcast(AppData(unused: 0'u8))
  var window = AzWindowCreateOptions_create(layout)
  window.window_state.title = azStr({title})
  var app = AzApp_create(data, AzAppConfig_create())
  AzApp_run(addr app, window)
  AzApp_delete(addr app)

main()
"#,
        title_line = one_line(&app.title),
        title = nim_str(&app.title),
    )
}

fn item_fn(item: &Item) -> String {
    if is_dom_item(item) {
        return dom_item_fn(item);
    }
    let mut out = String::new();
    for line in &item_comments(&Nim, item) {
        let _ = writeln!(out, "# {line}");
    }
    let name = item.name.lower_camel();
    match item_doc(&Nim, item) {
        Ok(doc) => { let _ = write!(
            out,
            "proc {name}*(): Az{} =\n  {}\n",
            item.ty,
            render(&doc, "  ", 1)
        ); },
        Err(reason) => { let _ = writeln!(
            out,
            "# not expressible with the Nim bindings: {reason}"
        ); },
    }
    out
}

impl CodegenBackend for Nim {
    fn lang(&self) -> &'static str {
        "nim"
    }

    fn display_name(&self) -> &'static str {
        "Nim"
    }

    fn extension(&self) -> &'static str {
        "nim"
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_module(&self, m: &Module) -> String {
        let mut out =
            String::from("# Generated by azul-css codegen (Nim). Do not edit by hand.\nimport azul\n\n");
        // `azVec` serves CSS values only.
        if !m.is_dom() || m.items.iter().any(|i| !is_dom_item(i)) {
            out.push_str(VEC_HELPER);
        }
        out.push_str(STR_HELPER);
        for item in &m.items {
            out.push('\n');
            out.push_str(&item_fn(item));
        }
        if let Some(lib) = &m.library {
            out.push('\n');
            for line in registration_note(lib, NO_REGISTRATION) {
                let _ = writeln!(out, "# {line}");
            }
        }
        out
    }

    fn emit_project_files(&self, m: &Module) -> Vec<GeneratedFile> {
        if m.app.is_some() {
            return vec![
                GeneratedFile {
                    path: "ui.nim".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "main.nim".to_string(),
                    contents: app_main(m),
                },
            ];
        }
        let mut main = String::from(
            "# Copy target/codegen/azul.nim and libazul next to this file, then:\n#   nim c -d:release \
             -r main.nim\nimport styles\n",
        );
        for item in &m.items {
            let name = item.name.lower_camel();
            let _ = write!(
                main,
                "\nlet {name}Value = {name}()\necho \"{name}: \", {name}Value.len, \" properties\"\n"
            );
        }
        vec![
            GeneratedFile {
                path: "styles.nim".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "main.nim".to_string(),
                contents: main,
            },
        ]
    }
}
