//! Crystal code generator for the `azul` shard (`doc/src/codegen/v2/lang_crystal`).
//!
//! Emits Crystal `Azul::*` wrapper calls, struct/Vec/String marshalling, chained DOM builder
//! calls (`AzulUi`), and component-library registration (`register_<library>_library`).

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
        dom::one_line, escape_quoted, expr_doc, is_tall, item_comments, item_doc, native_list,
        unicode_braced, variant_ctor_method, ConcatPart, ExprSyntax, MethodLayout,
    },
    CodegenBackend, GeneratedFile,
};

/// The Crystal printer.
#[derive(Debug, Copy, Clone, Default)]
pub struct Crystal;

/// `is_crystal_keyword` of `lang_crystal/mod.rs` (lib struct field names).
static KEYWORDS: &[&str] = &[
    "abstract", "alias", "as", "asm", "begin", "break", "case", "class", "def", "do", "else",
    "elsif", "end", "ensure", "enum", "extend", "false", "for", "fun", "if", "in", "include",
    "instance_sizeof", "lib", "macro", "module", "next", "nil", "of", "offsetof", "out",
    "pointerof", "private", "protected", "require", "rescue", "return", "select", "self",
    "sizeof", "struct", "super", "then", "true", "type", "typeof", "uninitialized", "union",
    "unless", "until", "when", "while", "with", "yield",
];

/// `reserved_method` of `lang_crystal/wrappers.rs`.
static RESERVED_METHODS: &[&str] = &[
    "as", "as?", "is_a?", "nil?", "responds_to?", "class", "hash", "clone", "dup", "to_s",
    "inspect", "to_unsafe", "finalize", "initialize", "allocate", "object_id", "same?",
    "not_nil!", "try", "tap", "itself", "crystal_type_id", "unsafe_as", "in?", "default",
    "pretty_print",
];

/// `snake` of `lang_crystal/wrappers.rs`: `_` before every capital.
fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i != 0 && !out.ends_with('_') {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// The class-method name of the C method `c_method` (`method_name` of
/// `lang_crystal/wrappers.rs`, static case).
fn class_method(c_method: &str) -> String {
    let raw = snake(c_method);
    let name = if raw == "create" {
        "new".to_string()
    } else if let Some(rest) = raw.strip_prefix("create_") {
        rest.to_string()
    } else {
        raw.clone()
    };
    if RESERVED_METHODS.contains(&name.as_str()) || name.starts_with("__") {
        format!("{raw}_")
    } else {
        name
    }
}

/// Returns the Crystal `snake_case` instance-method name for `c_method`
/// (the lowering only emits `with_*` builders, so `get_`/`is_`/`set_` renames do not apply).
fn instance_method(c_method: &str) -> String {
    let raw = snake(c_method);
    if RESERVED_METHODS.contains(&raw.as_str()) {
        format!("{raw}_")
    } else {
        raw
    }
}

/// A parameter's Crystal name (a keyword gets a `_`).
fn cr_param(name: &Ident) -> String {
    field_name(&name.snake())
}

/// The module of a DOM export (`AzulUi`) or of styles (`AzulStyles`).
fn module_name(m: &Module) -> &'static str {
    if m.is_dom() {
        "AzulUi"
    } else {
        "AzulStyles"
    }
}

fn field_name(name: &str) -> String {
    if KEYWORDS.contains(&name) {
        format!("{name}_")
    } else {
        name.to_string()
    }
}

/// The Crystal type of a Vec element (`String` is a Crystal `String`).
fn elem_type(elem: &str) -> String {
    match elem {
        "String" => "::String".to_string(),
        "u8" => "::UInt8".to_string(),
        "u16" => "::UInt16".to_string(),
        "u32" => "::UInt32".to_string(),
        "u64" => "::UInt64".to_string(),
        "i8" => "::Int8".to_string(),
        "i16" => "::Int16".to_string(),
        "i32" => "::Int32".to_string(),
        "i64" => "::Int64".to_string(),
        "f32" => "::Float32".to_string(),
        "f64" => "::Float64".to_string(),
        _ => format!("Azul::{elem}"),
    }
}

fn apply(f: String, args: Vec<Doc>, broken: bool) -> Doc {
    if args.is_empty() {
        Doc::text(f)
    } else {
        Doc::call(f, args, broken)
    }
}

/// The raw lib struct of a struct literal (a struct nested in a struct).
fn lib_struct(s: Crystal, ty: &str, fields: &[(String, Expr)], broken: bool) -> Doc {
    let fields: Vec<Doc> = fields
        .iter()
        .map(|(k, v)| {
            Doc::cat(vec![
                Doc::text(format!("{}: ", field_name(k))),
                s.field_value(v, expr_doc(&s, v)),
            ])
        })
        .collect();
    Doc::call(format!("LibAzul::Az{ty}.new"), fields, broken)
}

impl ExprSyntax for Crystal {
    fn int(&self, value: i128, ty: Prim) -> String {
        let suffix = match ty {
            Prim::U8 => "u8",
            Prim::U16 => "u16",
            Prim::U32 => "u32",
            Prim::U64 | Prim::Usize => "u64",
            Prim::I8 => "i8",
            Prim::I16 => "i16",
            Prim::I32 => "i32",
            Prim::I64 | Prim::Isize => "i64",
            Prim::F32 => "f32",
            Prim::F64 => "f64",
            Prim::Bool => return String::from(if value != 0 { "true" } else { "false" }),
        };
        format!("{value}_{suffix}")
    }

    fn float(&self, text: &str, ty: Prim) -> String {
        let t = if ty == Prim::F64 { "Float64" } else { "Float32" };
        match text {
            "nan" => format!("{t}::NAN"),
            "inf" => format!("{t}::INFINITY"),
            "-inf" => format!("-{t}::INFINITY"),
            _ => format!("{text}_{}", if ty == Prim::F64 { "f64" } else { "f32" }),
        }
    }

    fn boolean(&self, b: bool) -> String {
        b.to_string()
    }

    fn string(&self, s: &str) -> Doc {
        Doc::text(format!("\"{}\"", escape_quoted(s, &['#'], &unicode_braced)))
    }

    fn call(&self, class: &str, method: &str, args: Vec<Doc>, broken: bool) -> Doc {
        apply(
            format!("Azul::{class}.{}", class_method(&snake_to_lower_camel(method))),
            args,
            broken,
        )
    }

    fn variant(&self, ty: &str, shape: EnumShape, variant: &str, args: Vec<Doc>, broken: bool) -> Doc {
        match shape {
            EnumShape::CLike => Doc::text(format!("Azul::{ty}::{variant}")),
            EnumShape::Tagged => apply(
                format!("Azul::{ty}.{}", class_method(&variant_ctor_method(variant))),
                args,
                broken,
            ),
            EnumShape::TaggedShadowed | EnumShape::Generic { .. } => {
                apply(format!("Azul::{ty}::{variant}.new"), args, broken)
            }
        }
    }

    fn strukt(&self, ty: &str, fields: Vec<(String, Doc)>, broken: bool) -> Doc {
        let fields: Vec<Doc> = fields
            .into_iter()
            .map(|(k, v)| Doc::cat(vec![Doc::text(format!("{}: ", field_name(&k))), v]))
            .collect();
        Doc::cat(vec![
            Doc::text(format!("Azul::{ty}.__own(")),
            Doc::call(format!("LibAzul::Az{ty}.new"), fields, broken),
            Doc::text(")"),
        ])
    }

    fn vec(&self, _ty: &str, elem: &str, items: Vec<Doc>, broken: bool) -> Doc {
        let of = format!(" of {}", elem_type(elem));
        if items.is_empty() {
            return Doc::text(format!("[]{of}"));
        }
        Doc::cat(vec![
            Doc::list("[", items, ", ", "]", false, broken, true),
            Doc::text(of),
        ])
    }

    fn unsupported(&self, what: &str) -> Doc {
        Doc::text(format!(
            "raise(\"not expressible: {}\")",
            escape_quoted(what, &['#'], &unicode_braced)
        ))
    }

    fn field_value(&self, field: &Expr, value: Doc) -> Doc {
        match field {
            Expr::Call { .. }
            | Expr::Variant {
                shape: EnumShape::Tagged | EnumShape::TaggedShadowed | EnumShape::Generic { .. },
                ..
            } => Doc::cat(vec![value, Doc::text(".__take")]),
            Expr::Struct { ty, fields } => lib_struct(*self, ty, fields, is_tall(self, field)),
            Expr::Vec { ty, .. } => Doc::call(format!("Azul::Conv.in_{ty}"), vec![value], false),
            Expr::Str(_) => Doc::call("Azul::Native.az_string", vec![value], false),
            _ => value,
        }
    }

    fn dom_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `recv.with_child(..)`: one link per line from the second link on.
    fn method(&self, recv: Doc, _class: &str, method: &str, args: Vec<Doc>, layout: MethodLayout) -> Doc {
        let link = apply(
            format!(".{}", instance_method(&snake_to_lower_camel(method))),
            args,
            layout.args_tall,
        );
        Doc::chained(recv, link)
    }

    /// A String parameter is a Crystal `String`, which every String
    /// argument of the bindings takes.
    fn param(&self, name: &Ident) -> Doc {
        Doc::text(cr_param(name))
    }

    fn item_call_limitation(&self) -> Option<&'static str> {
        None
    }

    /// `render_card("Hi", title)`: another class method of the module,
    /// called on the module's `self` (the native `String` arguments are the
    /// default `native_string`).
    fn item_call(&self, item: &Ident, _params: &[Ident], args: Vec<Doc>, broken: bool) -> Doc {
        apply(item.snake(), args, broken)
    }

    /// An interpolated string.
    fn concat(&self, parts: &[ConcatPart<'_>]) -> Doc {
        let mut out = String::from("\"");
        for p in parts {
            match p {
                ConcatPart::Lit(t) => out.push_str(&escape_quoted(t, &['#'], &unicode_braced)),
                ConcatPart::Param(i) => {
                    out.push_str("#{");
                    out.push_str(&cr_param(i));
                    out.push('}');
                }
            }
        }
        out.push('"');
        Doc::text(out)
    }
}

/// Formats `(title : String = "Hello", ..)`, or an empty string if the item has no parameters.
fn params_sig(item: &Item) -> String {
    if item.params.is_empty() {
        return String::new();
    }
    let params: Vec<String> = item
        .params
        .iter()
        .map(|p| {
            let ty = if p.ty == "String" {
                "String".to_string()
            } else {
                format!("Azul::{}", p.ty)
            };
            p.default.as_ref().map_or_else(
                || format!("{} : {ty}", cr_param(&p.name)),
                |d| format!("{} : {ty} = {}", cr_param(&p.name), expr_doc(&Crystal, d).flat()),
            )
        })
        .collect();
    format!("({})", params.join(", "))
}

fn item_fn(item: &Item) -> String {
    let mut out = String::new();
    for line in &item_comments(&Crystal, item) {
        let _ = writeln!(out, "  # {line}");
    }
    let name = item.name.snake();
    if let Some(list) =
        native_list(&Crystal, &item.value, "[", "] of Azul::CssPropertyWithConditions")
    {
        let _ = write!(
            out,
            "  def self.{name} : Array(Azul::CssPropertyWithConditions)\n    {}\n  end\n",
            render(&list, "  ", 2)
        );
        return out;
    }
    match item_doc(&Crystal, item) {
        Ok(doc) => { let _ = write!(
            out,
            "  def self.{name}{} : Azul::{}\n    {}\n  end\n",
            params_sig(item),
            item.ty,
            render(&doc, "  ", 2)
        ); },
        Err(reason) => { let _ = writeln!(
            out,
            "  # {name}: not expressible with the Crystal bindings: {reason}"
        ); },
    }
    out
}

impl CodegenBackend for Crystal {
    fn lang(&self) -> &'static str {
        "crystal"
    }

    fn aliases(&self) -> &'static [&'static str] {
        &["cr"]
    }

    fn display_name(&self) -> &'static str {
        "Crystal"
    }

    fn extension(&self) -> &'static str {
        "cr"
    }

    fn exports_dom(&self) -> bool {
        true
    }

    fn emit_module(&self, m: &Module) -> String {
        let mut out = format!(
            "# Generated by azul-css codegen (Crystal). Do not edit by hand.\nrequire \
             \"azul\"\n\nmodule {}\n",
            module_name(m)
        );
        for (i, item) in m.items.iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&item_fn(item));
        }
        if let Some(lib) = &m.library {
            out.push_str(&crystal_registration(m, lib));
        }
        out.push_str("end\n");
        out
    }

    fn emit_project_files(&self, m: &Module) -> Vec<GeneratedFile> {
        if m.app.is_some() {
            return vec![
                GeneratedFile {
                    path: "shard.yml".to_string(),
                    contents: shard_yml("azul_app"),
                },
                GeneratedFile {
                    path: "ui.cr".to_string(),
                    contents: self.emit_module(m),
                },
                GeneratedFile {
                    path: "main.cr".to_string(),
                    contents: crystal_app_main(m),
                },
            ];
        }
        let mut main = String::from(
            "# Copy target/codegen/crystal to ./azul and libazul here, then:\n#   shards install \
             && crystal run main.cr --link-flags=-L.\nrequire \"./styles\"\n\n",
        );
        for item in &m.items {
            if item_doc(&Self, item).is_err() {
                continue;
            }
            let name = item.name.snake();
            let module = module_name(m);
            if item.ty == "Dom" {
                let _ = write!(main, "{name} = {module}.{name}\nputs \"{name}: built\"\n");
            } else {
                let _ = write!(
                    main,
                    "{name} = {module}.{name}\nputs \"{name}: #{{{name}.size}} properties\"\n"
                );
            }
        }
        vec![
            GeneratedFile {
                path: "shard.yml".to_string(),
                contents: shard_yml("azul_styles"),
            },
            GeneratedFile {
                path: "styles.cr".to_string(),
                contents: self.emit_module(m),
            },
            GeneratedFile {
                path: "main.cr".to_string(),
                contents: main,
            },
        ]
    }
}

/// What the registration calls (only when a component takes parameters).
const REGISTRATION_HELPERS: &str = "
  # The String value of the data-model field `name`, or `fallback`.
  def self.model_string(model : Void*, name : String, fallback : String) : String
    Azul::ComponentDataModel.__copy_from(model.as(LibAzul::AzComponentDataModel*)).fields.each do |field|
      value = field.default_value
      return value.payload if field.name == name && value.is_a?(Azul::ComponentDefaultValue::String)
    end
    fallback
  end

  # A String field of a component's data model.
  def self.string_field(name : String, value : String, description : String) : Azul::ComponentDataField
    Azul::ComponentDataField.__own(LibAzul::AzComponentDataField.new(
      name: Azul::Native.az_string(name),
      field_type: Azul::ComponentFieldType.string.__take,
      default_value: Azul::Conv.in_OptionComponentDefaultValue(Azul::ComponentDefaultValue::String.new(value)),
      required: false,
      description: Azul::Native.az_string(description)
    ))
  end
";

/// One component of the library: what is written for it, and the call that makes its
/// `ComponentDef`.
fn crystal_component(
    s: &mut String,
    lib: &LibrarySpec,
    c: &ComponentSpec,
    item: &Item,
    module: &str,
) -> String {
    let lit = |s: &str| Crystal.string(s).flat();
    let az = |s: &str| format!("Azul::Native.az_string({})", lit(s));
    let item_fn = item.name.snake();
    let sn = Ident::from_text(&c.name).snake();
    let defaults: Vec<String> = item.params.iter().map(|p| lit(p.default_text())).collect();
    let _ = write!(
        s,
        "\n  # `{}:{}` with its default arguments.\n  def self.{item_fn}_default : \
         Azul::Dom\n    {item_fn}({})\n  end\n",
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
                lit(&p.name.snake()),
                lit(p.default_text())
            )
        })
        .collect();
    let _ = write!(
        s,
        "\n  def self.{sn}_render_fn(def_ : Void*, model : Void*, map : Void*) : \
         LibAzul::AzResultStyledDomRenderDomError\n    dom = {item_fn}({})\n    \
         LibAzul.azResultStyledDomRenderDomError_ok(LibAzul.azStyledDom_createFromDom(dom.\
         __take))\n  end\n",
        args.join(", ")
    );
    let fields = if item.params.is_empty() {
        "LibAzul.azComponentDataFieldVec_create".to_string()
    } else {
        let mut f = String::from("Azul::Conv.in_ComponentDataFieldVec([\n");
        for (i, p) in item.params.iter().enumerate() {
            let desc = c.field_descriptions.get(i).map_or("", String::as_str);
            let _ = writeln!(
                f,
                "          string_field({}, {}, {}),",
                lit(&p.name.snake()),
                lit(p.default_text()),
                lit(desc)
            );
        }
        f.push_str("        ])");
        f
    };
    let _ = write!(
        s,
        "\n  def self.{sn}_def : Azul::ComponentDef\n    \
         Azul::ComponentDef.__own(LibAzul::AzComponentDef.new(\n      id: \
         LibAzul.azComponentId_create({}, {}),\n      display_name: {},\n      description: \
         {},\n      # The CSS is applied per node by {item_fn}.\n      css: {},\n      source: \
         LibAzul::AzComponentSource::UserDefined,\n      data_model: \
         LibAzul::AzComponentDataModel.new(\n        name: {},\n        description: {},\n        \
         fields: {fields}\n      ),\n      render_fn: ->(def_ : Void*, model : Void*, map : \
         Void*) {{ {module}.{sn}_render_fn(def_, model, map) }},\n      codegen: \
         LibAzul.azComponentCodegen_renderFunction,\n      render_fn_source: \
         Azul::Conv.in_OptionString(nil)\n    ))\n  end\n",
        az(&lib.name),
        az(&c.name),
        az(&c.display_name),
        az(&c.description),
        az(""),
        az(&c.data_model),
        az(&c.data_model_description),
    );
    format!("{sn}_def")
}

/// Emits component-library registration inside `AzulUi`: a default-arguments wrapper, a
/// non-capturing C-callback proc + class render method, `ComponentDef`, and
/// `register_<library>_library` for `Azul::AppConfig#add_component_library`.
fn crystal_registration(m: &Module, lib: &LibrarySpec) -> String {
    let module = module_name(m);
    let lsn = Ident::from_text(&lib.name).snake();
    let lit = |s: &str| Crystal.string(s).flat();
    let az = |s: &str| format!("Azul::Native.az_string({})", lit(s));
    let components: Vec<(&ComponentSpec, &Item)> = lib
        .components
        .iter()
        .filter_map(|c| m.item(&c.item).map(|i| (c, i)))
        .collect();
    let mut s = String::from("\n  # -- registration --\n");
    if components.iter().any(|(_, i)| !i.params.is_empty()) {
        s.push_str(REGISTRATION_HELPERS);
    }
    let mut defs: Vec<String> = Vec::new();
    for (c, item) in &components {
        defs.push(crystal_component(&mut s, lib, c, item, module));
    }
    let components = if defs.is_empty() {
        "LibAzul.azComponentDefVec_create".to_string()
    } else {
        format!("Azul::Conv.in_ComponentDefVec([{}])", defs.join(", "))
    };
    let _ = write!(
        s,
        "\n  # The component library `{name}`:\n  #   \
         config.add_component_library({name_lit}, ->{{ {module}.register_{lsn}_library }})\n  def \
         self.register_{lsn}_library : LibAzul::AzComponentLibrary\n    \
         LibAzul::AzComponentLibrary.new(\n      name: {},\n      version: {},\n      \
         description: {},\n      components: {components},\n      exportable: true,\n      \
         modifiable: false,\n      data_models: LibAzul.azComponentDataModelVec_create,\n      \
         enum_models: LibAzul.azComponentEnumModelVec_create\n    )\n  end\n",
        az(&lib.name),
        az(&lib.version),
        az("Exported from AzBuilder"),
        name = one_line(&lib.name),
        name_lit = lit(&lib.name),
    );
    s
}

/// The shard manifest of a project whose target `name` is `main.cr`.
fn shard_yml(name: &str) -> String {
    format!(
        "name: {name}\nversion: 0.1.0\n\ndependencies:\n  azul:\n    path: ./azul\n\ntargets:\n  \
         {name}:\n    main: main.cr\n"
    )
}

/// The app around a DOM module (`m.app`): the layout callback returns the
/// root item (inside a `body` unless it builds the body itself), as in
/// `examples/crystal/hello-world.cr`.
fn crystal_app_main(m: &Module) -> String {
    let Some(app) = &m.app else {
        return String::new();
    };
    let root = format!("{}.{}", module_name(m), app.root.snake());
    let body = if app.is_body {
        root
    } else {
        format!("Azul::Dom.body.with_child({root})")
    };
    format!(
        "# {title} - generated by AzBuilder (azul-css codegen, Crystal).\n# Copy \
         target/codegen/crystal to ./azul and libazul here, then:\n#   shards install && crystal \
         run main.cr --link-flags=-L.\nrequire \"azul\"\nrequire \"./ui\"\n\nclass \
         AppData\nend\n\ndef layout(data : AppData, info : Azul::LayoutCallbackInfo) : \
         Azul::Dom\n  {body}\nend\n\nwindow = \
         Azul::WindowCreateOptions.new(->layout(AppData, Azul::LayoutCallbackInfo))\n\
         window.window_state.title = {title_str}\n\nAzul::App.new(AppData.new, \
         Azul::AppConfig.new).run(window)\n",
        title = one_line(&app.title),
        title_str = Crystal.string(&app.title).flat(),
    )
}
