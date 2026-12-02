//! Odin codegen backend targeting `azul/azul.odin` (`import azul "azul"`), using
//! `#raw_union` variant structs, slice-literal Vec copies, and `css_str` / `css_concat`.
//!
//! Multi-line DOM calls emit trailing commas for `-strict-style`, and C callbacks set up `runtime.default_context()`.

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::fmt::Write;

use crate::codegen::{
    doc::{render, Doc},
    ir::{
        snake_to_lower_camel, ComponentSpec, EnumShape, Expr, Ident, Item, LibrarySpec, Module,
        Prim,
    },
    lang::{
        dom::{one_line, unused_params, uses_concat},
        escape_quoted, expr_doc, item_comments, item_doc, module_any, unicode_u4,
        variant_ctor_method, ConcatPart, ExprSyntax, MethodLayout,
    },
    lower_types::union_tag,
    CodegenBackend, GeneratedFile,
};

/// The Odin printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct Odin;

/// `is_odin_keyword` of `lang_odin/mod.rs`.
static KEYWORDS: &[&str] = &[
    "asm", "auto_cast", "bit_set", "break", "case", "cast", "context", "continue", "defer",
    "distinct", "do", "dynamic", "else", "enum", "fallthrough", "for", "foreign", "if", "import",
    "in", "map", "matrix", "not_in", "or_else", "or_return", "package", "proc", "return",
    "struct", "switch", "transmute", "typeid", "union", "using", "when", "where",
];

fn ident(name: &str) -> String {
    if KEYWORDS.contains(&name) {
        format!("{name}_")
    } else {
        name.to_string()
    }
}

/// `f(a, b)`; broken: one argument per line, each followed by a comma.
fn odin_call(f: String, args: Vec<Doc>, broken: bool) -> Doc {
    Doc::cat(vec![Doc::text(f), Doc::list("(", args, ", ", ")", false, broken, true)])
}

/// An Odin string literal.
fn odin_lit(s: &str) -> String {
    format!("\"{}\"", escape_quoted(s, &[], &unicode_u4))
}

/// A parameter's Odin name (a keyword gets a `_`).
fn odin_param(name: &Ident) -> String {
    ident(&name.snake())
}

/// `T{a = 1, b = 2}`, one field per line when `broken`.
fn literal(ty: Doc, fields: Vec<Doc>, broken: bool) -> Doc {
    Doc::cat(vec![ty, Doc::list("{", fields, ", ", "}", false, broken, true)])
}

impl ExprSyntax for Odin {
    fn int(&self, value: i128, _ty: Prim) -> String {
        value.to_string()
    }

    fn float(&self, text: &str, ty: Prim) -> String {
        let (bits, int) = if ty == Prim::F64 {
            ("f64", "u64")
        } else {
            ("f32", "u32")
        };
        let pattern = match (text, ty == Prim::F64) {
            ("nan", false) => "0x7fc00000",
            ("inf", false) => "0x7f800000",
            ("-inf", false) => "0xff800000",
            ("nan", true) => "0x7ff8000000000000",
            ("inf", true) => "0x7ff0000000000000",
            ("-inf", true) => "0xfff0000000000000",
            _ => return text.to_string(),
        };
        format!("transmute({bits}){int}({pattern})")
    }

    fn boolean(&self, b: bool) -> String {
        b.to_string()
    }

    fn string(&self, s: &str) -> Doc {
        Doc::text(format!("css_str({})", odin_lit(s)))
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(format!("azul.Az{class}_{}", snake_to_lower_camel(method)), args, broken)
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc {
        match shape {
            EnumShape::CLike => Doc::text(format!("azul.Az{ty}.{}", ident(variant))),
            EnumShape::Tagged => Doc::call(
                format!("azul.Az{ty}_{}", variant_ctor_method(variant)),
                args,
                broken,
            ),
            EnumShape::TaggedShadowed | EnumShape::Generic { .. } => {
                let tag = union_tag(ty, variant).unwrap_or(0);
                let mut inner = vec![Doc::text(format!("tag = {tag}"))];
                if let Some(p) = args.into_iter().next() {
                    inner.push(Doc::cat(vec![Doc::text("payload = "), p]));
                }
                literal(
                    Doc::text(format!("azul.Az{ty}")),
                    vec![Doc::cat(vec![
                        Doc::text(format!("{variant} = ")),
                        Doc::list("{", inner, ", ", "}", false, broken, true),
                    ])],
                    broken,
                )
            }
        }
    }

    fn strukt(&self, ty: &str, fields: Vec<(String, Doc)>, broken: bool) -> Doc {
        let fields = fields
            .into_iter()
            .map(|(k, v)| Doc::cat(vec![Doc::text(format!("{} = ", ident(&k))), v]))
            .collect();
        literal(Doc::text(format!("azul.Az{ty}")), fields, broken)
    }

    fn vec(&self, ty: &str, elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            return Doc::text(format!("azul.Az{ty}_create()"));
        }
        let n = items.len();
        Doc::cat(vec![
            Doc::text(format!("azul.Az{ty}_copyFromPtr(&[]azul.Az{elem}")),
            Doc::list("{", items, ", ", "}", false, broken, true),
            Doc::text(format!("[0], {n})")),
        ])
    }

    fn unsupported(&self, what: &str) -> Doc {
        Doc::text(format!(
            "#panic(\"not expressible: {}\")",
            escape_quoted(what, &[], &unicode_u4)
        ))
    }

    fn dom_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `azul.AzDom_withChild(recv, child)`: the C function takes `self`
    /// first; a chain nests.
    fn method(&self, recv: Doc, class: &str, method: &str, args: Vec<Doc>, layout: MethodLayout) -> Doc {
        let mut all = vec![recv];
        all.extend(args);
        odin_call(
            format!("azul.Az{class}_{}", snake_to_lower_camel(method)),
            all,
            layout.node_tall,
        )
    }

    /// An Odin `string` parameter, converted at every use (a call takes
    /// its `AzString` by value).
    fn param(&self, name: &Ident) -> Doc {
        Doc::text(format!("css_str({})", odin_param(name)))
    }

    fn concat(&self, parts: &[ConcatPart<'_>]) -> Doc {
        let args: Vec<String> = parts
            .iter()
            .map(|p| match p {
                ConcatPart::Lit(s) => odin_lit(s),
                ConcatPart::Param(i) => odin_param(i),
            })
            .collect();
        Doc::text(format!("css_concat({})", args.join(", ")))
    }

    fn limitation(&self, e: &Expr) -> Option<String> {
        match e {
            Expr::ItemCall { args, .. } if args.iter().any(|a| matches!(a, Expr::Concat(_))) => {
                Some(ODIN_JOINED_ARG.to_string())
            }
            _ => None,
        }
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `render_card("Hi", title)`: another proc of the package (Odin
    /// resolves package-level declarations in any order).
    fn item_call(&self, item: &Ident, _params: &[Ident], args: Vec<Doc>, broken: bool) -> Doc {
        odin_call(item.snake(), args, broken)
    }

    /// An Odin `string` argument: a literal or a parameter passed on.
    fn native_string(&self, parts: &[ConcatPart<'_>]) -> Doc {
        match parts {
            [] => Doc::text(odin_lit("")),
            [ConcatPart::Lit(s)] => Doc::text(odin_lit(s)),
            [ConcatPart::Param(p)] => Doc::text(odin_param(p)),
            _ => self.unsupported(ODIN_JOINED_ARG),
        }
    }
}

/// Why Odin cannot pass a text joined from parameters to a component's
/// render function.
const ODIN_JOINED_ARG: &str = "a component's text is an Odin `string`: a text joined from \
                               parameters would need memory the caller frees";

/// `title: string = "Hello", ..` and the `_ = x` lines of the parameters
/// the body never reads (`-vet` rejects unused ones).
fn odin_params(item: &Item) -> (String, String) {
    let sig = item
        .params
        .iter()
        .map(|p| {
            let ty = if p.ty == "String" {
                "string".to_string()
            } else {
                format!("azul.Az{}", p.ty)
            };
            match &p.default {
                Some(Expr::Str(d)) if p.ty == "String" => {
                    format!("{}: {ty} = {}", odin_param(&p.name), odin_lit(d))
                }
                Some(d) => format!("{}: {ty} = {}", odin_param(&p.name), expr_doc(&Odin, d).flat()),
                None => format!("{}: {ty}", odin_param(&p.name)),
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let unused = unused_params(item).iter().fold(String::new(), |mut acc, p| {
        let _ = writeln!(acc, "\t_ = {}", odin_param(&p.name));
        acc
    });
    (sig, unused)
}

fn item_fn(item: &Item) -> (bool, String) {
    let mut out = String::new();
    for line in &item_comments(&Odin, item) {
        let _ = writeln!(out, "// {line}");
    }
    let name = item.name.snake();
    match item_doc(&Odin, item) {
        Ok(doc) => {
            let (sig, unused) = odin_params(item);
            let _ = write!(
                out,
                "{name} :: proc({sig}) -> azul.Az{} {{\n{unused}\treturn {}\n}}\n",
                item.ty,
                render(&doc, "\t", 1)
            );
            (true, out)
        }
        Err(reason) => {
            let _ = writeln!(
                out,
                "// {name}: not expressible with the Odin bindings: {reason}"
            );
            (false, out)
        }
    }
}

/// What the registration calls (only when a component takes parameters).
/// The union tags are api.json's variant indices (`Option`: None = 0,
/// Some = 1; `ComponentDefaultValue`: None = 0, String = 1): the Odin
/// binding keeps a tag as a plain `u8`.
const REGISTRATION_HELPERS: &str = "
// The String value of the data-model field `name` (borrowing the model's
// bytes), or `fallback`.
model_string :: proc(model: ^azul.AzComponentDataModel, name: string, fallback: string) -> string {
\tfields := ([^]azul.AzComponentDataField)(model.fields.ptr)
\tfor i in 0 ..< int(model.fields.len) {
\t\tf := &fields[i]
\t\tif string(f.name.vec.ptr[:f.name.vec.len]) != name {
\t\t\tcontinue
\t\t}
\t\tif f.default_value.Some.tag == 1 && f.default_value.Some.payload.String.tag == 1 {
\t\t\tvalue := &f.default_value.Some.payload.String.payload
\t\t\treturn string(value.vec.ptr[:value.vec.len])
\t\t}
\t}
\treturn fallback
}

// A String field of a component's data model.
string_field :: proc(name: string, value: string, description: string) -> azul.AzComponentDataField {
\treturn azul.AzComponentDataField{
\t\tname = css_str(name),
\t\tfield_type = azul.AzComponentFieldType_string(),
\t\tdefault_value = azul.AzOptionComponentDefaultValue_some(azul.AzComponentDefaultValue_string(css_str(value))),
\t\trequired = false,
\t\tdescription = css_str(description),
\t}
}
";

/// One component of the library: what is written for it, and the call that makes its
/// `ComponentDef`.
fn odin_component(s: &mut String, lib: &LibrarySpec, c: &ComponentSpec, item: &Item) -> String {
    let az = |s: &str| format!("css_str({})", odin_lit(s));
    let item_fn = item.name.snake();
    let sn = Ident::from_text(&c.name).snake();
    let defaults: Vec<String> = item.params.iter().map(|p| odin_lit(p.default_text())).collect();
    let _ = write!(
        s,
        "\n// `{}:{}` with its default arguments.\n{item_fn}_default :: proc() -> azul.AzDom \
         {{\n\treturn {item_fn}({})\n}}\n",
        one_line(&lib.name),
        one_line(&c.name),
        defaults.join(", ")
    );
    let args: Vec<String> = item
        .params
        .iter()
        .map(|p| {
            format!(
                "model_string(model, {}, {})",
                odin_lit(&p.name.snake()),
                odin_lit(p.default_text())
            )
        })
        .collect();
    let _ = write!(
        s,
        "\n{sn}_render_fn :: proc \"c\" (def: ^azul.AzComponentDef, model: \
         ^azul.AzComponentDataModel, component_map: ^azul.AzComponentMap) -> \
         azul.AzResultStyledDomRenderDomError {{\n\tcontext = runtime.default_context()\n\tdom \
         := {item_fn}({})\n\treturn \
         azul.AzResultStyledDomRenderDomError_ok(azul.AzStyledDom_createFromDom(dom))\n}}\n",
        args.join(", ")
    );
    let _ = write!(s, "\n{sn}_def :: proc() -> azul.AzComponentDef {{\n");
    let fields = if item.params.is_empty() {
        "azul.AzComponentDataFieldVec_create()".to_string()
    } else {
        s.push_str("\tfields := [?]azul.AzComponentDataField{\n");
        for (i, p) in item.params.iter().enumerate() {
            let desc = c.field_descriptions.get(i).map_or("", String::as_str);
            let _ = writeln!(
                s,
                "\t\tstring_field({}, {}, {}),",
                odin_lit(&p.name.snake()),
                odin_lit(p.default_text()),
                odin_lit(desc)
            );
        }
        s.push_str(
            "\t}\n\tfield_vec := azul.AzComponentDataFieldVec_copyFromPtr(&fields[0], \
             uint(len(fields)))\n\t// copyFromPtr cloned them.\n\tfor i in 0 ..< len(fields) \
             {\n\t\tazul.AzComponentDataField_delete(&fields[i])\n\t}\n",
        );
        "field_vec".to_string()
    };
    let _ = write!(
        s,
        "\treturn azul.AzComponentDef{{\n\t\tid = azul.AzComponentId_create({}, {}),\n\t\t\
         display_name = {},\n\t\tdescription = {},\n\t\t// The CSS is applied per node by \
         {item_fn}.\n\t\tcss = {},\n\t\tsource = azul.AzComponentSource.UserDefined,\n\t\t\
         data_model = azul.AzComponentDataModel{{\n\t\t\tname = {},\n\t\t\tdescription = \
         {},\n\t\t\tfields = {fields},\n\t\t}},\n\t\trender_fn = {sn}_render_fn,\n\t\t\
         codegen = azul.AzComponentCodegen_renderFunction(),\n\t\trender_fn_source = \
         azul.AzOptionString_none(),\n\t}}\n}}\n",
        az(&lib.name),
        az(&c.name),
        az(&c.display_name),
        az(&c.description),
        az(""),
        az(&c.data_model),
        az(&c.data_model_description),
    );
    format!("{sn}_def()")
}

/// Emits a component library registration (`m.library`) with per-component default wrappers,
/// `proc "c"` render functions (`ComponentCodegen::RenderFunction`), `ComponentDef` builders,
/// and `register_<library>_library` for `azul.AzAppConfig_addComponentLibrary`. Skips missing items.
fn odin_registration(m: &Module, lib: &LibrarySpec) -> String {
    let lsn = Ident::from_text(&lib.name).snake();
    let az = |s: &str| format!("css_str({})", odin_lit(s));
    let components: Vec<(&ComponentSpec, &Item)> = lib
        .components
        .iter()
        .filter_map(|c| m.item(&c.item).map(|i| (c, i)))
        .collect();
    let mut s = String::from("\n// -- registration --\n");
    if components.iter().any(|(_, i)| !i.params.is_empty()) {
        s.push_str(REGISTRATION_HELPERS);
    }
    let mut defs: Vec<String> = Vec::new();
    for (c, item) in &components {
        defs.push(odin_component(&mut s, lib, c, item));
    }
    let _ = write!(
        s,
        "\n// The component library `{}`:\n//     azul.AzAppConfig_addComponentLibrary(&config, \
         {}, register_{lsn}_library)\nregister_{lsn}_library :: proc \"c\" () -> \
         azul.AzComponentLibrary {{\n\tcontext = runtime.default_context()\n",
        one_line(&lib.name),
        az(&lib.name)
    );
    let components = if defs.is_empty() {
        "azul.AzComponentDefVec_create()".to_string()
    } else {
        s.push_str("\tdefs := [?]azul.AzComponentDef{\n");
        for d in &defs {
            let _ = writeln!(s, "\t\t{d},");
        }
        s.push_str(
            "\t}\n\tcomponents := azul.AzComponentDefVec_copyFromPtr(&defs[0], \
             uint(len(defs)))\n\t// copyFromPtr cloned them.\n\tfor i in 0 ..< len(defs) \
             {\n\t\tazul.AzComponentDef_delete(&defs[i])\n\t}\n",
        );
        "components".to_string()
    };
    let _ = write!(
        s,
        "\treturn azul.AzComponentLibrary{{\n\t\tname = {},\n\t\tversion = {},\n\t\tdescription \
         = {},\n\t\tcomponents = {components},\n\t\texportable = true,\n\t\tmodifiable = \
         false,\n\t\tdata_models = azul.AzComponentDataModelVec_create(),\n\t\tenum_models = \
         azul.AzComponentEnumModelVec_create(),\n\t}}\n}}\n",
        az(&lib.name),
        az(&lib.version),
        az("Exported from AzBuilder"),
    );
    s
}

/// The app around a DOM module (`m.app`), as in `examples/odin`: an empty
/// app data type upcast to a `RefAny`, a `proc "c"` layout callback that
/// sets up the Odin context and returns the root item (inside a `body`
/// unless it builds the body itself), and `main`.
fn odin_app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let root = format!("{}()", app.root.snake());
    let body = if app.is_body {
        root
    } else {
        format!("azul.AzDom_withChild(azul.AzDom_createBody(), {root})")
    };
    format!(
        "// {title} - generated by AzBuilder (azul-css codegen, Odin).\n// Copy \
         target/codegen/azul.odin to ./azul/ and libazul here, then:\n//   odin run . \
         -extra-linker-flags:\"-L.\"\npackage main\n\nimport azul \"azul\"\nimport \
         \"base:runtime\"\n\nAppData :: struct {{\n\tunused: u8,\n}}\n\nAPP_DATA_TYPE_TOKEN: u8 = \
         0\n\napp_data_destructor :: proc \"c\" (_: rawptr) {{\n}}\n\napp_data_upcast :: proc(model: \
         AppData) -> azul.AzRefAny {{\n\tlocal := model\n\ttype_name := \"AppData\"\n\tptr := \
         azul.AzGlVoidPtrConst{{ptr = &local, run_destructor = false}}\n\treturn \
         azul.AzRefAny_newC(\n\t\tptr,\n\t\tuint(size_of(AppData)),\n\t\tuint(align_of(AppData)),\
         \n\t\tu64(uintptr(&APP_DATA_TYPE_TOKEN)),\n\t\tazul.AzString_fromUtf8(raw_data(type_name), \
         uint(len(type_name))),\n\t\tapp_data_destructor,\n\t\t0,\n\t\t0,\n\t)\n}}\n\nlayout :: \
         proc \"c\" (data: azul.AzRefAny, info: azul.AzLayoutCallbackInfo) -> azul.AzDom \
         {{\n\tcontext = runtime.default_context()\n\treturn {body}\n}}\n\nmain :: proc() \
         {{\n\twindow := azul.AzWindowCreateOptions_create(layout)\n\ttitle := \
         {title_lit}\n\twindow.window_state.title = azul.AzString_fromUtf8(raw_data(title), \
         uint(len(title)))\n\tapp := azul.AzApp_create(app_data_upcast(AppData{{}}), \
         azul.AzAppConfig_create())\n\tazul.AzApp_run(&app, window)\n}}\n",
        title = one_line(&app.title),
        title_lit = odin_lit(&app.title),
    )
}

const CSS_STR: &str = "css_str :: proc(s: string) -> azul.AzString {
\treturn azul.AzString_fromUtf8(raw_data(s), uint(len(s)))
}
";

/// What an [`Expr::Concat`] calls (the module imports `core:strings`).
const CSS_CONCAT: &str = "// Joins PARTS into one AzString (the Odin string is freed again).
css_concat :: proc(parts: ..string) -> azul.AzString {
\tjoined := strings.concatenate(parts)
\tdefer delete(joined)
\treturn css_str(joined)
}
";

impl CodegenBackend for Odin {
    fn lang(&self) -> &'static str {
        "odin"
    }

    fn display_name(&self) -> &'static str {
        "Odin"
    }

    fn extension(&self) -> &'static str {
        "odin"
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_module(&self, m: &Module) -> String {
        let mut out = String::from(
            "// Generated by azul-css codegen (Odin). Do not edit by hand.\npackage main\n\nimport \
             azul \"azul\"\n",
        );
        let concat = uses_concat(m);
        if m.library.is_some() {
            out.push_str("import \"base:runtime\"\n");
        }
        if concat {
            out.push_str("import \"core:strings\"\n");
        }
        if m.library.is_some()
            || module_any(m, &|e| matches!(e, Expr::Str(_) | Expr::Param(_) | Expr::Concat(_)))
        {
            out.push('\n');
            out.push_str(CSS_STR);
        }
        if concat {
            out.push('\n');
            out.push_str(CSS_CONCAT);
        }
        for item in &m.items {
            out.push('\n');
            out.push_str(&item_fn(item).1);
        }
        if let Some(lib) = &m.library {
            out.push_str(&odin_registration(m, lib));
        }
        out
    }

    fn emit_project_files(&self, m: &Module) -> Vec<GeneratedFile> {
        if m.app.is_some() {
            return vec![
                GeneratedFile {
                    path: "ui.odin".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "main.odin".to_string(),
                    contents: odin_app_main(m),
                },
            ];
        }
        let mut main = String::from(
            "// Copy target/codegen/azul.odin to ./azul/ and libazul here, then:\n//   odin run . \
             -extra-linker-flags:\"-L.\"\npackage main\n\nimport \"core:fmt\"\n\nmain :: proc() \
             {\n",
        );
        for item in m.items.iter().filter(|i| item_fn(i).0) {
            let name = item.name.snake();
            if item.ty == "Dom" {
                let _ = write!(main, "\t_ = {name}()\n\tfmt.println(\"{name}: built\")\n");
                continue;
            }
            let _ = write!(
                main,
                "\t{name}_value := {name}()\n\tfmt.println(\"{name}:\", {name}_value.len, \
                 \"properties\")\n"
            );
        }
        main.push_str("}\n");
        vec![
            GeneratedFile {
                path: "styles.odin".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "main.odin".to_string(),
                contents: main,
            },
        ]
    }
}
