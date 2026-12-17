//! Build script of azul-doc: the dispatch table of the widget evaluator.
//!
//! The widgets page builds each widget from the codegen IR of its XML definition, with the
//! real widget constructors. Rust has no reflection, so this script reads `api.json` and writes
//! one `match` arm per constructor and builder method (`create`, `with_*`, `dom`) of every
//! widget class and of `Dom`, using the `fn_body` of api.json. A new widget in api.json gets its
//! arms with the next build; nothing is listed by hand.
//!
//! Only calls whose arguments the evaluator can convert get an arm: text, bool, numbers,
//! enums without payload, text lists and `Dom`. The rest (callbacks, styles, structs) is
//! left out and listed nowhere, so a definition naming it fails its test instead of the build.

use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    fmt::Write as _,
    fs,
    path::PathBuf,
};

use serde_json::Value as Json;

// `VALUE_MODULES`, `VALUE_CLASSES` and `is_value_class`: the classes the page builds from XML.
include!("src/docgen/widgets/value_classes.rs");

/// Argument words that cannot be a local variable name.
const KEYWORDS: &[&str] = &[
    "as", "break", "const", "continue", "crate", "else", "enum", "extern", "false", "fn", "for",
    "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
    "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where",
    "while", "async", "await", "dyn", "abstract", "become", "box", "do", "final", "macro",
    "override", "priv", "typeof", "unsized", "virtual", "yield", "try",
];

/// How the evaluator converts one argument.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    Text,
    Bool,
    /// An integer of this Rust type.
    Int(String),
    /// A float of this Rust type.
    Float(String),
    /// An `OptionString`: a text or none.
    OptionText,
    /// An enum without payload, by api.json name.
    Enum(String),
    TextList,
    /// A list of `f32`.
    FloatList,
    Dom,
    /// A struct of the widgets module (or `ColorU`) that has a constructor.
    Item(String),
    /// A vec of such structs: the vec type and the element type.
    Items {
        vec: String,
        elem: String,
    },
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../api.json");
    println!("cargo:rerun-if-changed=src/docgen/widgets/value_classes.rs");
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let text = fs::read_to_string(manifest.join("..").join("api.json")).expect("read api.json");
    let root: Json = serde_json::from_str(&text).expect("parse api.json");
    let out = generate(&root);
    let dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(dir.join("widget_dispatch.rs"), out).expect("write widget_dispatch.rs");
    println!("cargo:rerun-if-changed=l10n/en");
    write_en_files(&manifest, &dir);
}

/// `en_files.rs`: the English files of the catalog (every file of `l10n/en/`), each compiled in. `azul-doc l10n sync-pages` adds
/// files there, and none is listed by hand.
fn write_en_files(manifest: &std::path::Path, out_dir: &std::path::Path) {
    let folder = manifest.join("l10n").join("en");
    let mut names: Vec<String> = fs::read_dir(&folder)
        .expect("read l10n/en")
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension()? == "ftl" {
                Some(path.file_stem()?.to_string_lossy().into_owned())
            } else {
                None
            }
        })
        .collect();
    names.sort();
    let mut text = String::from("pub static EN_FILES: &[(&str, &str)] = &[\n");
    for name in &names {
        let path = folder.join(format!("{name}.ftl"));
        text.push_str(&format!("    ({name:?}, include_str!({:?})),\n", path.to_string_lossy()));
    }
    text.push_str("];\n");
    fs::write(out_dir.join("en_files.rs"), text).expect("write en_files.rs");
}

/// One class of api.json.
struct Class<'a> {
    name: &'a str,
    json: &'a Json,
}

/// What `kind_of` and `arm` look classes up in.
struct Ctx<'a> {
    types: &'a BTreeMap<&'a str, Class<'a>>,
    /// The api.json module of each class.
    modules: &'a BTreeMap<&'a str, &'a str>,
}

fn generate(root: &Json) -> String {
    let versions = root.as_object().expect("api.json is an object");
    let version = versions.keys().max().expect("api.json has a version");
    let api = root[version.as_str()]["api"]
        .as_object()
        .expect("api.json has an api");

    let mut types: BTreeMap<&str, Class<'_>> = BTreeMap::new();
    for module in api.values() {
        if let Some(classes) = module["classes"].as_object() {
            for (name, json) in classes {
                types.entry(name.as_str()).or_insert(Class {
                    name: name.as_str(),
                    json,
                });
            }
        }
    }

    let modules: BTreeMap<&str, &str> = api
        .iter()
        .flat_map(|(module, m)| {
            m["classes"]
                .as_object()
                .into_iter()
                .flat_map(move |c| c.keys().map(move |name| (name.as_str(), module.as_str())))
        })
        .collect();
    let ctx = Ctx {
        types: &types,
        modules: &modules,
    };

    // The classes: the widgets (those of the `widgets` module that build a `Dom` and have a
    // constructor), `Dom` and `ColorU`, then every struct a widget takes as an argument, which
    // may take structs in turn.
    let mut queue: Vec<String> = Vec::new();
    if let Some(widgets) = api["widgets"]["classes"].as_object() {
        for name in widgets.keys() {
            let c = &types[name.as_str()];
            if c.json["functions"]["dom"].is_object() {
                queue.push(name.clone());
            }
        }
    }
    queue.push("Dom".to_string());
    queue.push("ColorU".to_string());

    let mut construct = String::new();
    let mut apply = String::new();
    let mut functions = String::new();
    let mut debug_arms = String::new();
    let mut supported = String::new();
    let mut enums_used: BTreeSet<String> = BTreeSet::new();
    let mut class_names = String::new();
    let mut done: BTreeSet<String> = BTreeSet::new();

    while let Some(name) = queue.pop() {
        if !done.insert(name.clone()) {
            continue;
        }
        let Some(class) = types.get(name.as_str()) else {
            continue;
        };
        let external = class.json["external"].as_str().unwrap_or_default();
        if external.is_empty() {
            continue;
        }
        let _ = writeln!(class_names, "    {:?},", class.name);
        if class.json["derive"]
            .as_array()
            .is_some_and(|d| d.iter().any(|x| x == "Debug"))
        {
            let _ = writeln!(
                debug_arms,
                "        {:?} => obj.downcast_ref::<{external}>().map(|o| format!(\"{{:#?}}\", o)),",
                class.name
            );
        }

        let mut refs: Vec<String> = Vec::new();
        if let Some(ctors) = class.json["constructors"].as_object() {
            for (method, f) in ctors {
                if let Some(arm) = arm(
                    class,
                    external,
                    method,
                    f,
                    true,
                    &ctx,
                    &mut enums_used,
                    &mut refs,
                ) {
                    construct.push_str(&arm.arm);
                    functions.push_str(&arm.function);
                    let _ = writeln!(supported, "    ({:?}, {:?}),", class.name, method);
                }
            }
        }
        if let Some(funcs) = class.json["functions"].as_object() {
            for (method, f) in funcs {
                if let Some(arm) = arm(
                    class,
                    external,
                    method,
                    f,
                    false,
                    &ctx,
                    &mut enums_used,
                    &mut refs,
                ) {
                    apply.push_str(&arm.arm);
                    functions.push_str(&arm.function);
                    let _ = writeln!(supported, "    ({:?}, {:?}),", class.name, method);
                }
            }
        }
        queue.extend(refs);
    }

    let mut enum_fns = String::new();
    let mut enum_table = String::new();
    for name in &enums_used {
        let Some(c) = types.get(name.as_str()) else {
            continue;
        };
        let external = c.json["external"].as_str().unwrap_or_default();
        let variants = unit_variants(c.json).unwrap_or_default();
        let _ = writeln!(
            enum_fns,
            "fn e_{name}(v: &str) -> Result<{external}, String> {{\n    match v {{"
        );
        for v in &variants {
            let _ = writeln!(enum_fns, "        {v:?} => Ok({external}::{v}),");
        }
        let _ = writeln!(
            enum_fns,
            "        other => Err(format!(\"{name} has no variant {{other}}\")),\n    }}\n}}"
        );
        let list = variants
            .iter()
            .map(|v| format!("{v:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(enum_table, "    ({name:?}, &[{list}]),");
    }

    let mut out = String::new();
    out.push_str("// Generated by doc/build.rs from api.json. Do not edit.\n\n");
    let _ = writeln!(
        out,
        "/// The classes the evaluator can build (api.json names).\npub const CLASSES: &[&str] = &[\n{class_names}];\n"
    );
    let _ = writeln!(
        out,
        "/// Every `(class, method)` with an arm below.\npub const SUPPORTED: &[(&str, &str)] = &[\n{supported}];\n"
    );
    let _ = writeln!(
        out,
        "/// The enums the arms take, with their variants in api.json order.\npub const ENUM_VARIANTS: &[(&str, &[&str])] = &[\n{enum_table}];\n"
    );
    out.push_str(&enum_fns);
    out.push('\n');
    out.push_str(&functions);
    out.push('\n');
    let _ = writeln!(
        out,
        "/// Calls the constructor `class::method`.\nfn construct_generated(class: &str, method: &str, args: Vec<Value>) -> Result<Value, String> {{\n    match (class, method) {{\n{construct}        _ => Err(format!(\"the evaluator has no constructor {{class}}::{{method}}\")),\n    }}\n}}\n"
    );
    let _ = writeln!(
        out,
        "/// Calls the by-value method `class::method` on `recv`.\nfn apply_generated(class: &str, method: &str, recv: Box<dyn core::any::Any>, args: Vec<Value>) -> Result<Value, String> {{\n    match (class, method) {{\n{apply}        _ => Err(format!(\"the evaluator has no method {{class}}::{{method}}\")),\n    }}\n}}\n"
    );
    let _ = writeln!(
        out,
        "/// The pretty `Debug` text of a widget `obj` of api.json class `class`.\npub fn debug_of(class: &str, obj: &dyn core::any::Any) -> Option<String> {{\n    match class {{\n{debug_arms}        _ => None,\n    }}\n}}"
    );
    out
}

/// The variant names of an enum whose variants all lack a payload; `None` for any other type.
fn unit_variants(class: &Json) -> Option<Vec<String>> {
    let entries = class["enum_fields"].as_array()?;
    let mut out = Vec::new();
    for entry in entries {
        for (name, variant) in entry.as_object()? {
            if variant.get("type").is_some() {
                return None;
            }
            out.push(name.clone());
        }
    }
    Some(out)
}

/// The element type of a vec class: `RibbonTabVec` holds `RibbonTab`.
fn vec_element(class: &Json) -> Option<String> {
    let fields = class["struct_fields"].as_array()?;
    let ptr = fields.first()?["ptr"]["type"].as_str()?;
    Some(ptr.to_string())
}

/// `true` for a struct the evaluator builds with a constructor: `Dom`, `ColorU` and the structs
/// of the modules in `VALUE_MODULES` (and the classes of `VALUE_CLASSES`) that are no enum, no
/// vec and no callback wrapper.
fn is_item(name: &str, ctx: &Ctx<'_>) -> bool {
    if name == "Dom" || name == "ColorU" {
        return true;
    }
    let Some(class) = ctx.types.get(name) else {
        return false;
    };
    ctx.modules
        .get(name)
        .is_some_and(|module| is_value_class(module, name))
        && class.json["enum_fields"].is_null()
        && class.json["struct_fields"].is_array()
        && class.json["callback_typedef"].is_null()
        && class.json["constructors"]
            .as_object()
            .is_some_and(|c| !c.is_empty())
}

fn kind_of(ty: &str, ctx: &Ctx<'_>) -> Option<Kind> {
    Some(match ty {
        "String" => Kind::Text,
        "bool" => Kind::Bool,
        "u8" | "u16" | "u32" | "u64" | "usize" | "i8" | "i16" | "i32" | "i64" | "isize" => {
            Kind::Int(ty.to_string())
        }
        "f32" | "f64" => Kind::Float(ty.to_string()),
        "OptionString" => Kind::OptionText,
        "StringVec" => Kind::TextList,
        "F32Vec" => Kind::FloatList,
        "Dom" => Kind::Dom,
        other => {
            let c = ctx.types.get(other)?;
            if unit_variants(c.json).is_some_and(|v| !v.is_empty()) {
                c.json["external"].as_str().filter(|e| !e.is_empty())?;
                return Some(Kind::Enum(other.to_string()));
            }
            if other.ends_with("Vec") {
                let elem = vec_element(c.json)?;
                if is_item(&elem, ctx) {
                    c.json["external"].as_str().filter(|e| !e.is_empty())?;
                    return Some(Kind::Items {
                        vec: other.to_string(),
                        elem,
                    });
                }
                return None;
            }
            if is_item(other, ctx) {
                return Some(Kind::Item(other.to_string()));
            }
            return None;
        }
    })
}

/// One function the evaluator can call: its `match` arm and the function the arm calls.
///
/// Each function has a body of its own and the arm only calls it. In a debug build every local
/// of every arm of one big `match` keeps a stack slot of its own, so a `match` with an inline
/// body per function had a frame of about 490 KiB, and one evaluation took that much stack for
/// each level of nesting.
struct Arm {
    /// The line of the `match`: `("Class", "method") => call(..),`.
    arm: String,
    /// The function the line calls.
    function: String,
}

/// The `match` arm of one function, or `None` if the evaluator cannot call it.
fn arm(
    class: &Class<'_>,
    external: &str,
    method: &str,
    f: &Json,
    constructor: bool,
    ctx: &Ctx<'_>,
    enums_used: &mut BTreeSet<String>,
    refs: &mut Vec<String>,
) -> Option<Arm> {
    let fn_args = f["fn_args"].as_array()?;
    let mut args: Vec<(String, Kind)> = Vec::new();
    let mut has_self = false;
    for (i, a) in fn_args.iter().enumerate() {
        let (name, ty) = a.as_object()?.iter().next()?;
        let ty = ty.as_str()?;
        if name == "self" {
            if i != 0 || ty != "value" {
                return None;
            }
            has_self = true;
            continue;
        }
        if KEYWORDS.contains(&name.as_str())
            || !name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        {
            return None;
        }
        args.push((name.clone(), kind_of(ty, ctx)?));
    }
    if constructor == has_self {
        return None;
    }

    // Only the plain shapes: `<external>::name(a, b)` and `object.name(a, b)`.
    let body = f["fn_body"].as_str()?;
    // A constructor that api.json gives no `returns` (autofix writes none) returns its class.
    let returns = match f["returns"]["type"].as_str() {
        Some(returns) => returns,
        None if constructor => class.name,
        None => return None,
    };
    // The `dom` of some widgets goes through the dll in api.json (`map_widget_dom` registers the
    // tile fetch worker first, `video_widget_dom` the decoder). The page builds the layout
    // widget's own `dom`, so it starts no worker and the picture is the widget at rest.
    let body = if !constructor && method == "dom" && returns == "Dom" {
        "object.dom()"
    } else {
        body
    };
    if returns != class.name && returns != "Dom" {
        return None;
    }
    let call_args = if constructor {
        let rest = body.strip_prefix(external)?.strip_prefix("::")?;
        rest.split_once('(')?.1.strip_suffix(')')?
    } else {
        let rest = body.strip_prefix("object.")?;
        rest.split_once('(')?.1.strip_suffix(')')?
    };
    let call_names: Vec<&str> = call_args
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let want: Vec<&str> = args.iter().map(|(n, _)| n.as_str()).collect();
    if call_names != want {
        return None;
    }
    let callee_ok = body.split('(').next().is_some_and(|c| {
        c.chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == ':' || ch == '.')
    });
    if !callee_ok {
        return None;
    }

    let call_context = format!("{}::{method}", class.name);
    let fn_name = format!(
        "{}_{}_{method}",
        if constructor { "construct" } else { "apply" },
        class.name
    );
    let mut s = String::new();
    let _ = writeln!(s, "#[allow(non_snake_case)]\n#[inline(never)]");
    if constructor {
        let _ = writeln!(s, "fn {fn_name}(args: Vec<Value>) -> Result<Value, String> {{");
    } else {
        let _ = writeln!(
            s,
            "fn {fn_name}(recv: Box<dyn core::any::Any>, args: Vec<Value>) -> Result<Value, String> {{"
        );
    }
    let _ = writeln!(s, "    let mut __a = Args::new(args, {call_context:?});");
    if !constructor {
        let _ = writeln!(
            s,
            "    let object = take::<{external}>(recv, {:?})?;",
            class.name
        );
    }
    for (name, kind) in &args {
        let conv = match kind {
            Kind::Text => "__a.text()?".to_string(),
            Kind::Bool => "__a.bool()?".to_string(),
            Kind::Int(t) => format!("__a.int::<{t}>()?"),
            Kind::Float(t) => format!("__a.float::<{t}>()?"),
            Kind::OptionText => "__a.option_text()?".to_string(),
            Kind::TextList => "__a.text_list()?".to_string(),
            Kind::FloatList => "__a.float_list()?".to_string(),
            Kind::Dom => "__a.dom()?".to_string(),
            Kind::Item(c) => {
                refs.push(c.clone());
                let ext = ctx.types[c.as_str()].json["external"].as_str()?;
                format!("__a.item::<{ext}>()?")
            }
            Kind::Items { vec, elem } => {
                refs.push(elem.clone());
                let vec_ext = ctx.types[vec.as_str()].json["external"].as_str()?;
                let elem_ext = ctx.types[elem.as_str()].json["external"].as_str()?;
                format!("{vec_ext}::from_vec(__a.items::<{elem_ext}>()?)")
            }
            Kind::Enum(e) => {
                enums_used.insert(e.clone());
                format!("e_{e}(&__a.variant({e:?})?)?")
            }
        };
        let _ = writeln!(s, "    let {name} = {conv};");
    }
    let _ = writeln!(s, "    __a.finish()?;");
    let _ = writeln!(s, "    Ok(Value::obj({body}))");
    let _ = writeln!(s, "}}");
    let call = if constructor { format!("{fn_name}(args)") } else { format!("{fn_name}(recv, args)") };
    Some(Arm {
        arm: format!("        ({:?}, {:?}) => {call},\n", class.name, method),
        function: s,
    })
}
