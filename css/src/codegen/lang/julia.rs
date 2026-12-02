//! Julia code generator targeting `azul.jl` (`Azul` module via `ccall`).
//!
//! Emits `az_union` (handling `_pad0` alignment fields), `az_vec`, and `az_string`
//! helpers for styles, nested `ccall` DOM builders, and `RefAny`/`@cfunction` apps.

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
        dom::{is_dom_item, one_line, registration_note},
        escape_quoted, item_comments, item_doc, unicode_u4, variant_ctor_method, ConcatPart,
        ExprSyntax, MethodLayout,
    },
    lower_types::union_tag,
    CodegenBackend, GeneratedFile,
};

/// The Julia printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct Julia;

/// Julia's reserved words (a parameter named like one gets a `_`).
static KEYWORDS: &[&str] = &[
    "baremodule", "begin", "break", "catch", "const", "continue", "do", "else", "elseif", "end",
    "export", "false", "finally", "for", "function", "global", "if", "import", "let", "local",
    "macro", "module", "quote", "return", "struct", "true", "try", "using", "while", "abstract",
    "mutable", "primitive", "type", "where", "in", "isa", "outer", "public",
];

/// A parameter's Julia name.
fn julia_param(name: &Ident) -> String {
    let n = name.snake();
    if KEYWORDS.contains(&n.as_str()) {
        format!("{n}_")
    } else {
        n
    }
}

/// A Julia string literal (`$` escaped: it would interpolate).
fn julia_str(s: &str) -> String {
    format!("\"{}\"", escape_quoted(s, &['$'], &unicode_u4))
}

impl ExprSyntax for Julia {
    fn int(&self, value: i128, _ty: Prim) -> String {
        value.to_string()
    }

    fn float(&self, text: &str, ty: Prim) -> String {
        let f64_ty = ty == Prim::F64;
        match text {
            "nan" => String::from(if f64_ty { "NaN" } else { "NaN32" }),
            "inf" => String::from(if f64_ty { "Inf" } else { "Inf32" }),
            "-inf" => String::from(if f64_ty { "-Inf" } else { "-Inf32" }),
            _ if f64_ty => text.to_string(),
            _ => format!("{text}f0"),
        }
    }

    fn boolean(&self, b: bool) -> String {
        b.to_string()
    }

    fn string(&self, s: &str) -> Doc {
        Doc::text(format!(
            "Azul.az_string(\"{}\")",
            escape_quoted(s, &['$'], &unicode_u4)
        ))
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(format!("Azul.Az{class}_{}", snake_to_lower_camel(method)), args, broken)
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc {
        match shape {
            EnumShape::CLike => Doc::text(format!("Azul.Az{ty}_{variant}")),
            EnumShape::Tagged => Doc::call(
                format!("Azul.Az{ty}_{}", variant_ctor_method(variant)),
                args,
                broken,
            ),
            // By field name (`az_union`): azul.jl's variant struct may have
            // a `_pad0` field between tag and payload (azul.h's C layout).
            EnumShape::TaggedShadowed | EnumShape::Generic { .. } => {
                let tag = union_tag(ty, variant).unwrap_or(0);
                let mut a = vec![
                    Doc::text(format!("Azul.Az{ty}")),
                    Doc::text(format!("Azul.Az{ty}Variant_{variant}")),
                    Doc::text(format!("UInt8({tag})")),
                ];
                a.extend(args);
                Doc::call("az_union", a, broken)
            }
        }
    }

    fn strukt(&self, ty: &str, fields: Vec<(String, Doc)>, broken: bool) -> Doc {
        Doc::call(
            format!("Azul.Az{ty}"),
            fields.into_iter().map(|(_, v)| v).collect(),
            broken,
        )
    }

    fn vec(&self, ty: &str, elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        if items.is_empty() {
            return Doc::text(format!("Azul.Az{ty}_create()"));
        }
        let mut args = vec![
            Doc::text(format!("Azul.Az{ty}_copyFromPtr")),
            Doc::text(format!("Azul.Az{elem}")),
        ];
        args.extend(items);
        Doc::call("az_vec", args, broken)
    }

    fn unsupported(&self, what: &str) -> Doc {
        Doc::text(format!("error({:?})", format!("not expressible: {what}")))
    }

    fn dom_limitation(&self) -> Option<&'static str> {
        None
    }

    /// The `ccall` layer, like every other node: `Azul.AzDom_withChild(recv, child)`.
    fn method(&self, recv: Doc, class: &str, method: &str, args: Vec<Doc>, layout: MethodLayout) -> Doc {
        let mut all = vec![recv];
        all.extend(args);
        Doc::call(
            format!("Azul.Az{class}_{}", snake_to_lower_camel(method)),
            all,
            layout.node_tall,
        )
    }

    fn param(&self, name: &Ident) -> Doc {
        Doc::text(format!("Azul.az_string({})", julia_param(name)))
    }

    /// An interpolation: `Azul.az_string("by $(author)")`.
    fn concat(&self, parts: &[ConcatPart<'_>]) -> Doc {
        Doc::text(format!("Azul.az_string({})", julia_interp(parts)))
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `render_card("Hi", title)`: another function of the module.
    fn item_call(&self, item: &Ident, _params: &[Ident], args: Vec<Doc>, broken: bool) -> Doc {
        Doc::call(item.snake(), args, broken)
    }

    /// A Julia string argument: `"Hi"`, `title`, `"by $(author)"`.
    fn native_string(&self, parts: &[ConcatPart<'_>]) -> Doc {
        match parts {
            [ConcatPart::Param(p)] => Doc::text(julia_param(p)),
            _ => Doc::text(julia_interp(parts)),
        }
    }
}

/// A Julia string literal interpolating `parts` (`"by $(author)"`).
fn julia_interp(parts: &[ConcatPart<'_>]) -> String {
    let mut out = String::from("\"");
    for p in parts {
        match p {
            ConcatPart::Lit(s) => out.push_str(&escape_quoted(s, &['$'], &unicode_u4)),
            ConcatPart::Param(i) => { let _ = write!(out, "$({})", julia_param(i)); },
        }
    }
    out.push('"');
    out
}

const HELPERS: &str = r"# Copies the items into a Julia array; the C API clones them into the Vec.
function az_vec(copy, ::Type{T}, items...) where {T}
    arr = T[items...]
    GC.@preserve arr copy(pointer(arr), Csize_t(length(arr)))
end

# Unions are opaque blobs in azul.jl: build the variant struct V by field
# name (its tag, its payload if it has one, zeroes for the `_pad0` bytes
# azul.h puts between them when the payload is less aligned than the union)
# and store it into one.
function az_union(::Type{U}, ::Type{V}, tag, payload...) where {U,V}
    fields = map(fieldnames(V)) do f
        if f === :tag
            tag
        elseif f === :payload
            payload[1]
        else
            ntuple(_ -> 0x00, fieldcount(fieldtype(V, f)))
        end
    end
    variant = V(fields...)
    r = Ref{U}()
    GC.@preserve r unsafe_store!(Ptr{V}(Base.unsafe_convert(Ptr{U}, r)), variant)
    r[]
end
";

/// A DOM item: a function taking `AbstractString`s that default to the
/// values the item was made with.
fn dom_item_fn(item: &Item) -> String {
    let mut out = String::new();
    for line in &item_comments(&Julia, item) {
        let _ = writeln!(out, "# {line}");
    }
    let name = item.name.snake();
    let params = item
        .params
        .iter()
        .map(|p| match &p.default {
            Some(Expr::Str(d)) => format!("{}::AbstractString = {}", julia_param(&p.name), julia_str(d)),
            _ => format!("{}::AbstractString", julia_param(&p.name)),
        })
        .collect::<Vec<_>>()
        .join(", ");
    match item_doc(&Julia, item) {
        Ok(doc) => { let _ = write!(
            out,
            "function {name}({params})\n    {}\nend\n",
            render(&doc, "    ", 1)
        ); },
        Err(reason) => { let _ = writeln!(
            out,
            "# not expressible with the Julia bindings: {reason}"
        ); },
    }
    out
}

/// Why the Julia bindings cannot register a component library.
const NO_REGISTRATION: &str = "a Julia render_fn cannot read the data model it is handed: \
                               azul.jl stores every tagged union as an opaque `_data` blob \
                               without accessors, so it cannot tell a field's String default (an \
                               OptionComponentDefaultValue) from its other variants without \
                               reinterpreting the blob's raw bytes";

/// The app's `main.jl` around a DOM module (`m.app`) in `ui.jl`: the
/// binding's hello world (`examples/julia/hello-world.jl`) with an empty
/// model.
fn app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let root = format!("{}()", app.root.snake());
    let body = if app.is_body {
        root
    } else {
        format!("Azul.AzDom_withChild(Azul.AzDom_createBody(), {root})")
    };
    format!(
        r#"# {title_line} - generated by AzBuilder (azul-css codegen, Julia).
# Copy target/codegen/azul.jl to azul/azul.jl, then: AZUL_LIB=$PWD/libazul.so julia main.jl
include(joinpath(@__DIR__, "azul", "azul.jl"))
using .Azul
include(joinpath(@__DIR__, "ui.jl"))

# The app's data: the layout callback gets it back.
struct AppData
    unused::UInt8
end

const APP_DATA_TOKEN = Ref{{UInt8}}(0)

app_data_type_id() = UInt64(UInt(pointer_from_objref(APP_DATA_TOKEN)))

app_data_destructor(::Ptr{{Cvoid}})::Cvoid = nothing

vptr(r::Ref) = Ptr{{Cvoid}}(pointer_from_objref(r))

function app_data_upcast(model::AppData)
    local_ref = Ref(model)
    return GC.@preserve local_ref begin
        wrapper = Azul.AzGlVoidPtrConst(vptr(local_ref), false)
        dtor = @cfunction(app_data_destructor, Cvoid, (Ptr{{Cvoid}},))
        Azul.AzRefAny_newC(
            wrapper,
            Csize_t(sizeof(AppData)),
            Csize_t(Base.datatype_alignment(AppData)),
            app_data_type_id(),
            Azul.az_string("AppData"),
            dtor,
            Csize_t(0),
            Csize_t(0),
        )
    end
end

function layout(data::Azul.AzRefAny, info::Azul.AzLayoutCallbackInfo)::Azul.AzDom
    return {body}
end

function main()
    data = app_data_upcast(AppData(0x00))
    layout_ptr = @cfunction(layout, Azul.AzDom, (Azul.AzRefAny, Azul.AzLayoutCallbackInfo))
    window = Azul.AzWindowCreateOptions_create(layout_ptr)
    window = Azul.setfields(window;
        window_state = Azul.setfields(window.window_state; title = Azul.az_string({title})))
    app = Ref(Azul.AzApp_create(data, Azul.AzAppConfig_create()))
    GC.@preserve app begin
        Azul.AzApp_run(vptr(app), window)
    end
end

main()
"#,
        title_line = one_line(&app.title),
        title = julia_str(&app.title),
    )
}

fn item_fn(item: &Item) -> String {
    if is_dom_item(item) {
        return dom_item_fn(item);
    }
    let mut out = String::new();
    for line in &item_comments(&Julia, item) {
        let _ = writeln!(out, "# {line}");
    }
    let name = item.name.snake();
    match item_doc(&Julia, item) {
        Ok(doc) => { let _ = write!(
            out,
            "function {name}()\n    {}\nend\n",
            render(&doc, "    ", 1)
        ); },
        Err(reason) => { let _ = writeln!(
            out,
            "# not expressible with the Julia bindings: {reason}"
        ); },
    }
    out
}

impl CodegenBackend for Julia {
    fn lang(&self) -> &'static str {
        "julia"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["jl"]
    }

    fn display_name(&self) -> &'static str {
        "Julia"
    }

    fn extension(&self) -> &'static str {
        "jl"
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_module(&self, m: &Module) -> String {
        // `az_vec` / `az_union` serve CSS values only.
        let css = !m.is_dom() || m.items.iter().any(|i| !is_dom_item(i));
        let mut out = String::from(
            "# Generated by azul-css codegen (Julia). Do not edit by hand.\n# Load the bindings \
             first: include(\"azul/azul.jl\"); using .Azul\n",
        );
        if css {
            out.push('\n');
            out.push_str(HELPERS);
        }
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
                    path: "ui.jl".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "main.jl".to_string(),
                    contents: app_main(m),
                },
            ];
        }
        let mut main = String::from(
            "# Copy target/codegen/azul.jl to azul/azul.jl, then: AZUL_LIB=$PWD/libazul.so julia \
             main.jl\ninclude(joinpath(@__DIR__, \"azul\", \"azul.jl\"))\nusing \
             .Azul\ninclude(joinpath(@__DIR__, \"styles.jl\"))\n",
        );
        for item in &m.items {
            let name = item.name.snake();
            let _ = write!(
                main,
                "\n{name}_value = {name}()\nprintln(\"{name}: \", {name}_value.len, \" properties\")\n"
            );
        }
        vec![
            GeneratedFile {
                path: "styles.jl".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "main.jl".to_string(),
                contents: main,
            },
        ]
    }
}
