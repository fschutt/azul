//! The widgets of api.json joined with their definition files.
//!
//! A [`Widget`] is one definition resolved against api.json: the type, the setter and the note
//! of every field come from the API data, the default of every field is read from a widget
//! the evaluator builds. From it the page gets
//! - the instance XML (minimal for the code, complete with notes for the reader),
//! - the `ComponentDef` that lowers an instance to the codegen IR (`ComponentCodegen::Call`),
//! - the IR itself, which the printers turn into code and the evaluator into a `Dom`.

use std::collections::{BTreeMap, BTreeSet};

use azul_core::{
    codegen::dom::{lower_components_fragment, Components},
    codegen::render_fn_name,
    window::{AzStringPair, StringPairVec},
    xml::{
        register_builtin_components, user_defined_render_fn, ComponentCallCodegen,
        ComponentCodegen, ComponentDataField, ComponentDataModel, ComponentDef,
        ComponentDefaultValue, ComponentFieldType, ComponentFieldTypeBox, ComponentId,
        ComponentLibrary, ComponentMap, ComponentSource, OptionComponentDefaultValue, XmlNodeChild,
    },
};
use azul_css::{codegen::ir::Module, AzString, StringVec};

use super::{
    def::{Omit, WidgetDef},
    eval::{self, Value},
};
use crate::api::{ClassData, FunctionData, VersionData};

/// The name of the component library the widgets live in (`<widgets:button/>`).
pub const LIBRARY: &str = "widgets";

/// How a field is written in the XML and which value it takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldType {
    Text,
    Bool,
    /// An integer of this Rust type (`u32`, `usize`, ...).
    Int(String),
    /// A float of this Rust type (`f32`, `f64`).
    Float(String),
    /// An enum without payload.
    Enum {
        name: String,
        variants: Vec<String>,
    },
    /// Texts separated by `|`.
    TextList,
}

impl FieldType {
    /// The type of the api.json type `ty`, or `None` if the page cannot show a field of it.
    fn of(ty: &str, version: &VersionData) -> Option<Self> {
        Some(match ty {
            "String" => Self::Text,
            "bool" => Self::Bool,
            "u32" | "u64" | "usize" | "i32" | "i64" => Self::Int(ty.to_string()),
            "f32" | "f64" => Self::Float(ty.to_string()),
            "StringVec" => Self::TextList,
            other => {
                let (_, _, class) = version.find_class(other)?;
                let variants = unit_variants(class)?;
                Self::Enum {
                    name: other.to_string(),
                    variants,
                }
            }
        })
    }

    /// The word the reader sees.
    #[must_use]
    pub fn word(&self) -> String {
        match self {
            Self::Text => "text".to_string(),
            Self::Bool => "bool".to_string(),
            Self::Int(_) => "integer".to_string(),
            Self::Float(_) => "number".to_string(),
            Self::Enum { name, .. } => name.clone(),
            Self::TextList => "list of texts".to_string(),
        }
    }

    fn component_type(&self) -> ComponentFieldType {
        match self {
            Self::Text => ComponentFieldType::String,
            Self::Bool => ComponentFieldType::Bool,
            Self::Int(t) => match t.as_str() {
                "u32" => ComponentFieldType::U32,
                "u64" => ComponentFieldType::U64,
                "usize" => ComponentFieldType::Usize,
                "i32" => ComponentFieldType::I32,
                _ => ComponentFieldType::I64,
            },
            Self::Float(t) if t == "f64" => ComponentFieldType::F64,
            Self::Float(_) => ComponentFieldType::F32,
            Self::Enum { name, .. } => ComponentFieldType::EnumRef(AzString::from(name.as_str())),
            Self::TextList => {
                ComponentFieldType::VecType(ComponentFieldTypeBox::new(ComponentFieldType::String))
            }
        }
    }

    /// The default of a data field as the lowering reads it.
    fn component_default(&self, text: &str) -> ComponentDefaultValue {
        let number = text.trim();
        match self {
            Self::Bool => ComponentDefaultValue::Bool(number == "true"),
            Self::Int(t) => match t.as_str() {
                "u32" => number
                    .parse()
                    .map_or(ComponentDefaultValue::None, ComponentDefaultValue::U32),
                "u64" => number
                    .parse()
                    .map_or(ComponentDefaultValue::None, ComponentDefaultValue::U64),
                "usize" => number
                    .parse()
                    .map_or(ComponentDefaultValue::None, ComponentDefaultValue::Usize),
                "i32" => number
                    .parse()
                    .map_or(ComponentDefaultValue::None, ComponentDefaultValue::I32),
                _ => number
                    .parse()
                    .map_or(ComponentDefaultValue::None, ComponentDefaultValue::I64),
            },
            Self::Float(t) if t == "f64" => number
                .parse()
                .map_or(ComponentDefaultValue::None, ComponentDefaultValue::F64),
            Self::Float(_) => number
                .parse()
                .map_or(ComponentDefaultValue::None, ComponentDefaultValue::F32),
            Self::Text | Self::Enum { .. } | Self::TextList => {
                ComponentDefaultValue::String(AzString::from(text))
            }
        }
    }

    /// `Ok` if `text` is a value of this type.
    fn check(&self, text: &str) -> Result<(), String> {
        let t = text.trim();
        match self {
            Self::Text | Self::TextList => Ok(()),
            Self::Bool if t == "true" || t == "false" => Ok(()),
            Self::Bool => Err(format!("`{text}` is not true or false")),
            Self::Int(ty) => {
                let parsed: Result<(), String> = match ty.as_str() {
                    "u32" => t.parse::<u32>().map(drop).map_err(|e| e.to_string()),
                    "u64" => t.parse::<u64>().map(drop).map_err(|e| e.to_string()),
                    "usize" => t.parse::<usize>().map(drop).map_err(|e| e.to_string()),
                    "i32" => t.parse::<i32>().map(drop).map_err(|e| e.to_string()),
                    _ => t.parse::<i64>().map(drop).map_err(|e| e.to_string()),
                };
                parsed.map_err(|e| format!("`{text}` is not a {ty}: {e}"))
            }
            Self::Float(ty) => t
                .parse::<f64>()
                .map(drop)
                .map_err(|e| format!("`{text}` is not a {ty}: {e}")),
            Self::Enum { variants, .. } if variants.iter().any(|v| v == t) => Ok(()),
            Self::Enum { name, variants } => Err(format!(
                "`{text}` is no variant of {name} (one of {})",
                variants.join(", ")
            )),
        }
    }

    /// The evaluator value of `text`.
    fn value(&self, text: &str) -> Result<Value, String> {
        self.check(text)?;
        let t = text.trim();
        Ok(match self {
            Self::Text => Value::Text(text.to_string()),
            Self::Bool => Value::Bool(t == "true"),
            Self::Int(_) => Value::Int(t.parse::<i128>().map_err(|e| e.to_string())?),
            Self::Float(_) => Value::Float(t.parse::<f64>().map_err(|e| e.to_string())?),
            Self::Enum { .. } => Value::Variant(t.to_string()),
            Self::TextList => Value::List(split_list(text).into_iter().map(Value::Text).collect()),
        })
    }
}

/// The items of a text list value: `a|b|c`, trimmed, empty ones dropped.
#[must_use]
pub fn split_list(text: &str) -> Vec<String> {
    text.split('|')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// The variants of an enum whose variants carry no payload.
fn unit_variants(class: &ClassData) -> Option<Vec<String>> {
    let entries = class.enum_fields.as_ref()?;
    let mut out = Vec::new();
    for entry in entries {
        for (name, variant) in entry {
            if variant.r#type.is_some() {
                return None;
            }
            out.push(name.clone());
        }
    }
    (!out.is_empty()).then_some(out)
}

/// One field of a widget: an attribute of its XML tag.
#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub ty: FieldType,
    /// `true` for an argument of the constructor: it has no default, the XML must give it.
    pub ctor_arg: bool,
    /// The builder method that sets the field, `None` for a constructor argument.
    pub setter: Option<String>,
    /// The sample value of the definition.
    pub value: Option<String>,
    /// The default of the widget, `None` for a constructor argument or when it could not be read.
    pub default: Option<String>,
    /// The first sentence of the API docs of the field.
    pub note: String,
}

impl Field {
    /// The value the minimal instance sets, if any.
    fn customized(&self) -> Option<&str> {
        match (&self.value, &self.default) {
            (Some(v), Some(d)) if v.trim() == d.trim() => None,
            (Some(v), _) => Some(v),
            _ => None,
        }
    }
}

/// A widget of api.json with its definition resolved.
#[derive(Debug, Clone)]
pub struct Widget {
    pub class: String,
    /// The tag of the XML element, `button` for `Button` (`ProgressBar` is `progress-bar`).
    pub tag: String,
    pub constructor: String,
    /// The first sentence of the API docs of the class.
    pub summary: String,
    pub fields: Vec<Field>,
    pub omits: Vec<Omit>,
    pub stage: (u32, u32),
    pub content: Vec<XmlNodeChild>,
    /// How many builder methods of the class the XML cannot express (callbacks, styles,
    /// nested values).
    pub code_only: usize,
}

/// The widgets of the page and the component map that lowers their instances.
#[derive(Debug, Clone)]
pub struct Catalog {
    pub widgets: Vec<Widget>,
    pub map: ComponentMap,
}

/// The classes the page shows: those of the api.json module `widgets` that build a `Dom` and
/// have a constructor, in api.json order.
#[must_use]
pub fn widget_classes(version: &VersionData) -> Vec<String> {
    let Some(module) = version.api.get("widgets") else {
        return Vec::new();
    };
    module
        .classes
        .iter()
        .filter(|(_, c)| {
            c.functions.as_ref().is_some_and(|f| f.contains_key("dom"))
                && c.constructors.as_ref().is_some_and(|c| !c.is_empty())
        })
        .map(|(name, _)| name.clone())
        .collect()
}

/// `ProgressBar` -> `progress-bar`.
#[must_use]
pub fn kebab(class: &str) -> String {
    let chars: Vec<char> = class.chars().collect();
    let mut out = String::new();
    for (i, &c) in chars.iter().enumerate() {
        if c.is_ascii_uppercase() {
            let prev_lower =
                i > 0 && (chars[i - 1].is_ascii_lowercase() || chars[i - 1].is_ascii_digit());
            let acronym_end = i > 0
                && chars[i - 1].is_ascii_uppercase()
                && chars.get(i + 1).is_some_and(char::is_ascii_lowercase);
            if prev_lower || acronym_end {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// The first sentence of API doc lines, without line breaks.
#[must_use]
pub fn first_sentence(lines: &[String]) -> String {
    let mut text = String::new();
    for line in lines {
        let l = line.trim();
        if l.is_empty() {
            if text.is_empty() {
                continue;
            }
            break;
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(l);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut in_code = false;
    for (i, &c) in chars.iter().enumerate() {
        if c == '`' {
            in_code = !in_code;
        }
        if c == '.' && !in_code {
            let next_ends = chars.get(i + 1).map_or(true, |n| n.is_whitespace());
            let before: String = chars[i.saturating_sub(3)..i].iter().collect();
            let abbreviation =
                before.ends_with("e.g") || before.ends_with("i.e") || before.ends_with("etc");
            if next_ends && !abbreviation {
                return chars[..=i].iter().collect();
            }
        }
    }
    text
}

fn doc_of(f: &FunctionData) -> String {
    f.doc.as_deref().map(first_sentence).unwrap_or_default()
}

/// Resolves every definition against api.json, and checks that the definitions and the widgets
/// of api.json match one to one.
///
/// # Errors
/// Every problem found, one per line: a widget without a definition, a definition without a
/// widget, a field the API does not have, a setter the page neither shows nor omits.
pub fn build(version: &VersionData, defs: &[WidgetDef]) -> Result<Catalog, String> {
    let mut errors: Vec<String> = Vec::new();
    let classes = widget_classes(version);
    for class in &classes {
        if !defs.iter().any(|d| &d.class == class) {
            errors.push(format!(
                "widget {class} has no definition: add doc/widgets/{}.xml",
                file_stem(class)
            ));
        }
    }
    let mut widgets = Vec::new();
    for def in defs {
        if !classes.contains(&def.class) {
            errors.push(format!(
                "{}: class {} is no widget of api.json (a class of the module `widgets` with a \
                 constructor and a `dom` method)",
                def.source, def.class
            ));
            continue;
        }
        match resolve(version, def) {
            Ok(w) => widgets.push(w),
            Err(mut e) => errors.append(&mut e),
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    // The page lists widgets in the order of api.json.
    widgets.sort_by_key(|w| classes.iter().position(|c| c == &w.class));
    let library = ComponentLibrary {
        name: AzString::from(LIBRARY),
        version: AzString::from("0.1.0"),
        description: AzString::from("The widgets of azul-layout."),
        components: widgets
            .iter()
            .map(|w| w.component())
            .collect::<Vec<_>>()
            .into(),
        exportable: false,
        modifiable: false,
        data_models: Vec::new().into(),
        enum_models: Vec::new().into(),
    };
    let map = ComponentMap {
        libraries: vec![register_builtin_components(), library].into(),
    };
    Ok(Catalog { widgets, map })
}

/// The file name of a definition: `ProgressBar` -> `progress_bar`.
#[must_use]
pub fn file_stem(class: &str) -> String {
    kebab(class).replace('-', "_")
}

fn resolve(version: &VersionData, def: &WidgetDef) -> Result<Widget, Vec<String>> {
    let src = &def.source;
    let mut errors: Vec<String> = Vec::new();
    let Some(class) = version.get_class("widgets", &def.class) else {
        return Err(vec![format!("{src}: no class {}", def.class)]);
    };
    let ctors = class.constructors.as_ref();
    let functions = class.functions.as_ref();
    let Some(ctor) = ctors.and_then(|c| c.get(&def.constructor)) else {
        return Err(vec![format!(
            "{src}: {} has no constructor `{}`",
            def.class, def.constructor
        )]);
    };
    if !eval::SUPPORTED.contains(&(def.class.as_str(), def.constructor.as_str())) {
        return Err(vec![format!(
            "{src}: the evaluator cannot call {}::{} (its arguments are not text, bool, numbers, \
             enums or text lists)",
            def.class, def.constructor
        )]);
    }
    let struct_doc = |name: &str| -> String {
        class
            .struct_fields
            .iter()
            .flatten()
            .find_map(|m| m.get(name))
            .and_then(|f| f.doc.as_deref())
            .map(first_sentence)
            .unwrap_or_default()
    };

    let mut fields: Vec<Field> = Vec::new();

    // The constructor arguments come first, in the order of the constructor.
    for arg in &ctor.fn_args {
        let Some((name, ty)) = arg.iter().next() else {
            continue;
        };
        let Some(field_type) = FieldType::of(ty, version) else {
            errors.push(format!(
                "{src}: argument `{name}` of {}::{} has the type {ty}, which the page cannot show yet",
                def.class, def.constructor
            ));
            continue;
        };
        let use_ = def.fields.iter().find(|f| &f.name == name);
        let Some(value) = use_.and_then(|u| u.value.clone()) else {
            errors.push(format!(
                "{src}: constructor argument `{name}` needs a value: <field name=\"{name}\" value=\"..\"/>"
            ));
            continue;
        };
        if let Err(e) = field_type.check(&value) {
            errors.push(format!("{src}: field `{name}`: {e}"));
        }
        let note = ctor
            .arg_docs
            .as_ref()
            .and_then(|d| d.get(name))
            .map(|l| first_sentence(l))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| struct_doc(name));
        fields.push(Field {
            name: name.clone(),
            ty: field_type,
            ctor_arg: true,
            setter: None,
            value: Some(value),
            default: None,
            note,
        });
    }
    let ctor_args: BTreeSet<String> = fields.iter().map(|f| f.name.clone()).collect();

    // The other fields, in the order of the definition.
    for use_ in &def.fields {
        if ctor_args.contains(&use_.name) {
            continue;
        }
        let setter = format!("with_{}", use_.name);
        let Some(f) = functions.and_then(|f| f.get(&setter)) else {
            errors.push(format!(
                "{src}: {} has no builder method `{setter}` for field `{}`",
                def.class, use_.name
            ));
            continue;
        };
        let Some((_, ty)) = f
            .fn_args
            .iter()
            .filter_map(|a| a.iter().next())
            .find(|(n, _)| n.as_str() != "self")
        else {
            errors.push(format!("{src}: `{setter}` takes no argument"));
            continue;
        };
        let Some(field_type) = FieldType::of(ty, version) else {
            errors.push(format!(
                "{src}: `{setter}` takes a {ty}, which the page cannot show yet: <omit name=\"{}\" reason=\"..\"/>",
                use_.name
            ));
            continue;
        };
        if !eval::SUPPORTED.contains(&(def.class.as_str(), setter.as_str())) {
            errors.push(format!(
                "{src}: the evaluator cannot call {}::{setter}",
                def.class
            ));
            continue;
        }
        for v in [&use_.value, &use_.default].into_iter().flatten() {
            if let Err(e) = field_type.check(v) {
                errors.push(format!("{src}: field `{}`: {e}", use_.name));
            }
        }
        let note = Some(doc_of(f))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| struct_doc(&use_.name));
        fields.push(Field {
            name: use_.name.clone(),
            ty: field_type,
            ctor_arg: false,
            setter: Some(setter),
            value: use_.value.clone(),
            default: use_.default.clone(),
            note,
        });
    }

    for o in &def.omits {
        if !functions.is_some_and(|f| f.contains_key(&format!("with_{}", o.name))) {
            errors.push(format!(
                "{src}: <omit name=\"{}\"> names no builder method of {}",
                o.name, def.class
            ));
        }
        if def.fields.iter().any(|f| f.name == o.name) {
            errors.push(format!("{src}: `{}` is both a field and omitted", o.name));
        }
    }

    // Every builder method the page can express is shown or omitted with a reason.
    let mut code_only = 0usize;
    if let Some(functions) = functions {
        for (name, f) in functions {
            let Some(field) = name.strip_prefix("with_") else {
                continue;
            };
            let known = ctor_args.contains(field)
                || def.fields.iter().any(|x| x.name == field)
                || def.omits.iter().any(|o| o.name == field);
            if known {
                continue;
            }
            let expressible = eval::SUPPORTED.contains(&(def.class.as_str(), name.as_str()))
                && f.fn_args
                    .iter()
                    .filter_map(|a| a.iter().next())
                    .filter(|(n, _)| n.as_str() != "self")
                    .all(|(_, ty)| FieldType::of(ty, version).is_some());
            if expressible {
                errors.push(format!(
                    "{src}: `{name}` is neither a field nor omitted: <field name=\"{field}\"/> or \
                     <omit name=\"{field}\" reason=\"..\"/>"
                ));
            } else {
                code_only += 1;
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    // The defaults are what the widget holds after the constructor.
    let mut widget = Widget {
        class: def.class.clone(),
        tag: kebab(&def.class),
        constructor: def.constructor.clone(),
        summary: class.doc.as_deref().map(first_sentence).unwrap_or_default(),
        fields,
        omits: def.omits.clone(),
        stage: def.stage,
        content: def.content.clone(),
        code_only,
    };
    widget
        .read_defaults()
        .map_err(|e| vec![format!("{src}: {e}")])?;
    Ok(widget)
}

impl Widget {
    /// Fills the defaults of the fields from a widget built with the sample constructor
    /// arguments.
    fn read_defaults(&mut self) -> Result<(), String> {
        let mut args = Vec::new();
        for f in self.fields.iter().filter(|f| f.ctor_arg) {
            args.push(f.ty.value(f.value.as_deref().unwrap_or_default())?);
        }
        let built = eval::construct(&self.class, &self.constructor, args)?;
        let Value::Obj(object) = built else {
            return Err(format!(
                "{}::{} built no object",
                self.class, self.constructor
            ));
        };
        let debug = eval::debug_of(&self.class, &*object).unwrap_or_default();
        for f in self.fields.iter_mut().filter(|f| !f.ctor_arg) {
            if f.default.is_none() {
                f.default = debug_field(&debug, &f.name).and_then(|raw| decode_debug(&f.ty, &raw));
            }
        }
        Ok(())
    }

    fn data_fields(&self) -> Vec<ComponentDataField> {
        self.fields
            .iter()
            .map(|f| {
                let shown = f.value.as_deref().or(f.default.as_deref());
                ComponentDataField {
                    name: AzString::from(f.name.as_str()),
                    field_type: f.ty.component_type(),
                    default_value: match shown {
                        Some(text) => {
                            OptionComponentDefaultValue::Some(f.ty.component_default(text))
                        }
                        None => OptionComponentDefaultValue::None,
                    },
                    required: f.ctor_arg,
                    description: AzString::from(f.note.as_str()),
                }
            })
            .collect()
    }

    /// The component that lowers `<widgets:tag ..>` to `Class::constructor(..).with_..().dom()`.
    #[must_use]
    pub fn component(&self) -> ComponentDef {
        let args: Vec<AzString> = self
            .fields
            .iter()
            .filter(|f| f.ctor_arg)
            .map(|f| AzString::from(f.name.as_str()))
            .collect();
        let setters: Vec<AzStringPair> = self
            .fields
            .iter()
            .filter_map(|f| {
                f.setter.as_ref().map(|s| AzStringPair {
                    key: AzString::from(f.name.as_str()),
                    value: AzString::from(s.as_str()),
                })
            })
            .collect();
        ComponentDef {
            id: ComponentId::new(LIBRARY, &self.tag),
            display_name: AzString::from(self.class.as_str()),
            description: AzString::from(self.summary.as_str()),
            css: AzString::from(""),
            source: ComponentSource::Compiled,
            data_model: ComponentDataModel {
                name: AzString::from(format!("{}Data", self.class).as_str()),
                description: AzString::from(""),
                fields: self.data_fields().into(),
            },
            render_fn: user_defined_render_fn,
            codegen: ComponentCodegen::Call(ComponentCallCodegen {
                class: AzString::from(self.class.as_str()),
                constructor: AzString::from(self.constructor.as_str()),
                args: StringVec::from_vec(args),
                setters: StringPairVec::from_vec(setters),
                finish: AzString::from("dom"),
            }),
            render_fn_source: None.into(),
        }
    }

    /// The instance XML: `full` sets every field (at its sample or default), otherwise only
    /// the constructor arguments and the fields the sample customizes.
    #[must_use]
    pub fn instance_xml(&self, full: bool) -> String {
        let mut attrs: Vec<(String, String)> = Vec::new();
        for f in &self.fields {
            let value = if f.ctor_arg {
                f.value.clone()
            } else if full {
                f.value.clone().or_else(|| f.default.clone())
            } else {
                f.customized().map(str::to_string)
            };
            if let Some(v) = value {
                attrs.push((f.name.clone(), v));
            }
        }
        let tag = format!("{LIBRARY}:{}", self.tag);
        let mut out = format!("<{tag}");
        if attrs.len() <= 1 {
            for (k, v) in &attrs {
                out.push_str(&format!(" {k}=\"{}\"", escape_attr(v)));
            }
            out.push_str("/>");
        } else {
            for (k, v) in &attrs {
                out.push_str(&format!("\n    {k}=\"{}\"", escape_attr(v)));
            }
            out.push_str("\n/>");
        }
        out
    }

    /// The instance XML a reader copies: a comment per field (type, default, note), then
    /// the complete instance.
    #[must_use]
    pub fn documented_xml(&self) -> String {
        let mut out = String::new();
        for f in &self.fields {
            let default = if f.ctor_arg {
                "required".to_string()
            } else {
                match &f.default {
                    Some(d) if d.is_empty() => "default empty".to_string(),
                    Some(d) => format!("default {d}"),
                    None => "no default read".to_string(),
                }
            };
            let mut note = f.note.clone();
            match &f.ty {
                FieldType::Enum { variants, .. } => {
                    note.push_str(&format!(" One of: {}.", variants.join(", ")));
                }
                FieldType::TextList => note.push_str(" Separate the texts with |."),
                _ => {}
            }
            let head = format!("{} ({}, {default})", f.name, f.ty.word());
            out.push_str(&comment(&head, &note));
        }
        out.push_str(&self.instance_xml(true));
        out
    }

    /// The parsed instance.
    ///
    /// # Errors
    /// The instance XML is no XML (a value the escaping missed).
    pub fn nodes(&self, full: bool) -> Result<Vec<XmlNodeChild>, String> {
        azul_layout::xml::parse_xml_string(&self.instance_xml(full))
            .map_err(|e| format!("{}: the instance is not XML: {e}", self.class))
    }
}

impl Catalog {
    /// The IR of the minimal (`full == false`) or the complete instance of `widget`: one item
    /// `render_<tag>`.
    ///
    /// # Errors
    /// The instance does not parse.
    pub fn module(&self, widget: &Widget, full: bool) -> Result<Module, String> {
        let nodes = widget.nodes(full)?;
        let components = Components {
            map: &self.map,
            template: &|_: &ComponentDef| None,
        };
        Ok(lower_components_fragment(
            &nodes,
            "",
            &Self::function_name(widget),
            Vec::new(),
            &components,
        ))
    }

    /// The name of the render function the snippet of `widget` defines: `render_button`.
    #[must_use]
    pub fn function_name(widget: &Widget) -> String {
        render_fn_name(&widget.tag)
    }
}

/// `-- ` is not allowed inside an XML comment.
fn comment_safe(s: &str) -> String {
    s.replace("--", "- -")
}

/// An XML comment of a head line and a note wrapped at 88 columns.
fn comment(head: &str, note: &str) -> String {
    let mut out = format!("<!-- {}", comment_safe(head));
    let mut line = String::new();
    for word in comment_safe(note).split_whitespace() {
        if line.len() + word.len() + 1 > 82 && !line.is_empty() {
            out.push_str(&format!("\n     {line}"));
            line.clear();
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        out.push_str(&format!("\n     {line}"));
    }
    out.push_str(" -->\n");
    out
}

fn escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#9;"),
            _ => out.push(c),
        }
    }
    out
}

/// The value text of field `name` in a pretty `Debug` dump: the shallowest line `name: value,`
/// whose value fits on the line.
fn debug_field(debug: &str, name: &str) -> Option<String> {
    let needle = format!("{name}: ");
    let mut best: Option<(usize, String)> = None;
    for line in debug.lines() {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        let Some(rest) = trimmed.strip_prefix(&needle) else {
            continue;
        };
        let raw = rest.strip_suffix(',').unwrap_or(rest);
        if raw.ends_with('{') || raw.ends_with('[') || raw.ends_with('(') {
            continue;
        }
        if best.as_ref().map_or(true, |(i, _)| indent < *i) {
            best = Some((indent, raw.to_string()));
        }
    }
    best.map(|(_, v)| v)
}

/// The text of a `Debug` value of a field of type `ty`.
fn decode_debug(ty: &FieldType, raw: &str) -> Option<String> {
    let raw = raw.trim();
    let inner = raw
        .strip_prefix("Some(")
        .and_then(|r| r.strip_suffix(')'))
        .unwrap_or(raw);
    match ty {
        FieldType::Text => {
            if raw == "None" {
                return Some(String::new());
            }
            unquote(inner)
        }
        FieldType::Bool => matches!(inner, "true" | "false").then(|| inner.to_string()),
        FieldType::Int(_) => inner.parse::<i128>().ok().map(|n| n.to_string()),
        FieldType::Float(_) => inner.parse::<f64>().ok().map(|n| n.to_string()),
        FieldType::Enum { variants, .. } => variants
            .iter()
            .any(|v| v == inner)
            .then(|| inner.to_string()),
        FieldType::TextList => None,
    }
}

/// The text of a Rust `Debug` string literal.
fn unquote(s: &str) -> Option<String> {
    let body = s.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            '"' => out.push('"'),
            '\'' => out.push('\''),
            '\\' => out.push('\\'),
            _ => return None,
        }
    }
    Some(out)
}

/// The map from class name to the widget, for lookups.
#[must_use]
pub fn by_class(catalog: &Catalog) -> BTreeMap<&str, &Widget> {
    catalog
        .widgets
        .iter()
        .map(|w| (w.class.as_str(), w))
        .collect()
}
