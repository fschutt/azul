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
use azul_css::{
    codegen::ir::{Expr, Module, Prim},
    AzString, StringVec,
};

use super::{
    def::{Omit, Surface, WidgetDef},
    eval::{self, Value},
};
use crate::api::{ClassData, FunctionData, VersionData};

/// The name of the component library the widgets live in (`<widgets:button/>`).
pub const LIBRARY: &str = "widgets";

// `VALUE_MODULES`, `VALUE_CLASSES` and `is_value_class`: the structs the page builds from XML.
// `doc/build.rs` includes the same file, so the evaluator and the catalog agree.
include!("value_classes.rs");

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
    /// A text that may be left out: an `OptionString`.
    OptionText,
    /// Texts separated by `|`.
    TextList,
    /// Numbers separated by `|`.
    FloatList,
    /// A color as text: `#336699`.
    Color,
    /// A `Dom`: the children of the instance.
    Slot,
    /// A list of `Dom`: one child each.
    DomList,
    /// A list of structs: the instances of the struct, as children.
    Items {
        elem: String,
    },
    /// A struct: its instance, as a child.
    Struct {
        class: String,
    },
}

impl FieldType {
    /// The type of the api.json type `ty`, or `None` if the page cannot show a field of it.
    fn of(ty: &str, version: &VersionData) -> Option<Self> {
        match ty {
            "String" => Some(Self::Text),
            "bool" => Some(Self::Bool),
            "u8" | "u16" | "u32" | "u64" | "usize" | "i32" | "i64" => {
                Some(Self::Int(ty.to_string()))
            }
            "OptionString" => Some(Self::OptionText),
            "f32" | "f64" => Some(Self::Float(ty.to_string())),
            "StringVec" => Some(Self::TextList),
            "F32Vec" => Some(Self::FloatList),
            "ColorU" => Some(Self::Color),
            "Dom" => Some(Self::Slot),
            "DomVec" => Some(Self::DomList),
            other => {
                let (module, _, class) = version.find_class(other)?;
                if let Some(variants) = unit_variants(class) {
                    return Some(Self::Enum {
                        name: other.to_string(),
                        variants,
                    });
                }
                if other.ends_with("Vec") {
                    let elem = vec_element(class)?;
                    return item_class_ok(&elem, version).then_some(Self::Items { elem });
                }
                // A widget is a value too when another widget takes it (a toast in a stack).
                (is_value_class(module, other) && item_class_ok(other, version)).then(|| {
                    Self::Struct {
                        class: other.to_string(),
                    }
                })
            }
        }
    }

    /// `true` for a field the instance gives as child elements, not as an attribute.
    #[must_use]
    pub const fn is_child(&self) -> bool {
        matches!(
            self,
            Self::Slot | Self::DomList | Self::Items { .. } | Self::Struct { .. }
        )
    }

    /// The word the reader sees.
    #[must_use]
    pub fn word(&self) -> String {
        match self {
            Self::Text => "text".to_string(),
            Self::OptionText => "text, optional".to_string(),
            Self::Bool => "bool".to_string(),
            Self::Int(_) => "integer".to_string(),
            Self::Float(_) => "number".to_string(),
            Self::Enum { name, .. } => name.clone(),
            Self::TextList => "list of texts".to_string(),
            Self::FloatList => "list of numbers".to_string(),
            Self::Color => "color, #rrggbb".to_string(),
            Self::Slot => "content".to_string(),
            Self::DomList => "list of content".to_string(),
            Self::Items { elem } => format!("list of {elem}"),
            Self::Struct { class } => class.clone(),
        }
    }

    fn component_type(&self) -> ComponentFieldType {
        match self {
            Self::Text => ComponentFieldType::String,
            Self::OptionText => ComponentFieldType::OptionType(ComponentFieldTypeBox::new(
                ComponentFieldType::String,
            )),
            Self::Bool => ComponentFieldType::Bool,
            // The component model has no integer narrower than 32 bits: `u8` and `u16` are
            // written as `u32` (the literal is spelled the same).
            Self::Int(t) => match t.as_str() {
                "u8" | "u16" | "u32" => ComponentFieldType::U32,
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
            Self::FloatList => {
                ComponentFieldType::VecType(ComponentFieldTypeBox::new(ComponentFieldType::F32))
            }
            Self::Color => ComponentFieldType::ColorU,
            Self::Slot => ComponentFieldType::StyledDom,
            Self::DomList => ComponentFieldType::VecType(ComponentFieldTypeBox::new(
                ComponentFieldType::StyledDom,
            )),
            Self::Items { elem } => ComponentFieldType::VecType(ComponentFieldTypeBox::new(
                ComponentFieldType::StructRef(AzString::from(elem.as_str())),
            )),
            Self::Struct { class } => ComponentFieldType::StructRef(AzString::from(class.as_str())),
        }
    }

    /// The default of a data field as the lowering reads it.
    fn component_default(&self, text: &str) -> ComponentDefaultValue {
        let number = text.trim();
        match self {
            Self::Bool => ComponentDefaultValue::Bool(number == "true"),
            Self::Int(t) => match t.as_str() {
                "u8" | "u16" | "u32" => number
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
            Self::Text
            | Self::OptionText
            | Self::Enum { .. }
            | Self::TextList
            | Self::FloatList
            | Self::Color => ComponentDefaultValue::String(AzString::from(text)),
            Self::Slot | Self::DomList | Self::Items { .. } | Self::Struct { .. } => {
                ComponentDefaultValue::None
            }
        }
    }

    /// `Ok` if `text` is a value of this type.
    fn check(&self, text: &str) -> Result<(), String> {
        let t = text.trim();
        match self {
            Self::Text | Self::OptionText | Self::TextList => Ok(()),
            Self::FloatList => t
                .split('|')
                .filter(|p| !p.trim().is_empty())
                .try_for_each(|p| p.trim().parse::<f32>().map(drop))
                .map_err(|e| format!("`{text}` is not a list of numbers: {e}")),
            Self::Color if t.starts_with('#') && matches!(t.len(), 7 | 9) => Ok(()),
            Self::Color => Err(format!("`{text}` is not a color like #336699")),
            Self::Slot | Self::DomList | Self::Items { .. } | Self::Struct { .. } => {
                Err("is given as child elements, not as an attribute".to_string())
            }
            Self::Bool if t == "true" || t == "false" => Ok(()),
            Self::Bool => Err(format!("`{text}` is not true or false")),
            Self::Int(ty) => {
                let parsed: Result<(), String> = match ty.as_str() {
                    "u8" => t.parse::<u8>().map(drop).map_err(|e| e.to_string()),
                    "u16" => t.parse::<u16>().map(drop).map_err(|e| e.to_string()),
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
            Self::OptionText => Value::Some(Box::new(Value::Text(text.to_string()))),
            Self::Bool => Value::Bool(t == "true"),
            Self::Int(_) => Value::Int(t.parse::<i128>().map_err(|e| e.to_string())?),
            Self::Float(_) => Value::Float(t.parse::<f64>().map_err(|e| e.to_string())?),
            Self::Enum { .. } => Value::Variant(t.to_string()),
            Self::TextList => Value::List(split_list(text).into_iter().map(Value::Text).collect()),
            Self::FloatList => Value::List(
                split_list(text)
                    .iter()
                    .filter_map(|p| p.parse::<f64>().ok())
                    .map(Value::Float)
                    .collect(),
            ),
            Self::Color => eval::construct("ColorU", "from_str", vec![Value::Text(t.to_string())])?,
            Self::Slot | Self::DomList | Self::Items { .. } | Self::Struct { .. } => {
                return Err("a child field has no text value".to_string())
            }
        })
    }
}

/// The element type of a vec class: `RibbonTabVec` holds `RibbonTab`.
fn vec_element(class: &ClassData) -> Option<String> {
    let field = class.struct_fields.as_ref()?.first()?.get("ptr")?;
    Some(field.r#type.clone())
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

/// The constructors of struct `class` the evaluator and the page can call: `create` first if it
/// is one of them, then the others in api.json order (`RichTextDoc::create_from_markdown`).
fn item_constructors(class: &str, version: &VersionData) -> Vec<String> {
    if class == "Dom" {
        return Vec::new();
    }
    let Some((_, _, data)) = version.find_class(class) else {
        return Vec::new();
    };
    let Some(ctors) = data.constructors.as_ref() else {
        return Vec::new();
    };
    let usable = |name: &str, f: &FunctionData| {
        eval::SUPPORTED.contains(&(class, name))
            && f.fn_args
                .iter()
                .filter_map(|a| a.iter().next())
                .all(|(_, ty)| FieldType::of(ty, version).is_some())
    };
    let mut out = Vec::new();
    if ctors.get("create").is_some_and(|f| usable("create", f)) {
        out.push("create".to_string());
    }
    out.extend(
        ctors
            .iter()
            .filter(|(name, f)| name.as_str() != "create" && usable(name, f))
            .map(|(name, _)| name.clone()),
    );
    out
}

/// The constructor of struct `class` the page uses for the tag of the class (`<widgets:money-currency>`).
fn item_constructor(class: &str, version: &VersionData) -> Option<String> {
    item_constructors(class, version).into_iter().next()
}

/// `true` if the page can build struct `class`.
fn item_class_ok(class: &str, version: &VersionData) -> bool {
    item_constructor(class, version).is_some()
}

/// An XML attribute name for a field name: `24h` is `_24h`.
fn xml_name(name: &str) -> String {
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        format!("_{name}")
    } else {
        name.to_string()
    }
}

/// One field of a widget: an attribute of its XML tag, or its child elements.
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
    /// The sample children of a field that is given as child elements.
    pub children: Vec<XmlNodeChild>,
    /// The default of the widget, `None` for a constructor argument or when it could not be read.
    pub default: Option<String>,
    /// `true` when the widget holds no value at all by default (an `Option` that is `None`):
    /// setting the empty value is not the same as leaving the field out.
    pub unset: bool,
    /// The first sentence of the API docs of the field.
    pub note: String,
}

impl Field {
    /// The name of the attribute: the field name, with `_` before a digit (`_24h`), because an
    /// XML name cannot start with one.
    #[must_use]
    pub fn xml_name(&self) -> String {
        xml_name(&self.name)
    }

    /// The value the minimal instance sets, if any.
    fn customized(&self) -> Option<&str> {
        match (&self.value, &self.default) {
            (Some(v), Some(d)) if v.trim() == d.trim() => None,
            (Some(v), _) => Some(v),
            _ => None,
        }
    }
}

/// A widget of api.json with its definition resolved. Also the structs a widget takes as items:
/// they have no card, no sample and `finish` is empty (they build a value, not a `Dom`).
#[derive(Debug, Clone)]
pub struct Widget {
    pub class: String,
    /// The tag of the XML element, `button` for `Button` (`ProgressBar` is `progress-bar`).
    pub tag: String,
    pub constructor: String,
    /// The method that makes the `Dom` (`dom`), empty for a struct.
    pub finish: String,
    /// The first sentence of the API docs of the class.
    pub summary: String,
    pub fields: Vec<Field>,
    pub omits: Vec<Omit>,
    /// `Some(reason)`: no binding can construct the widget; there is no code and no picture.
    pub gap: Option<String>,
    /// `Some(reason)`: the widget draws nothing in the page, so the card has no picture.
    pub blank: Option<String>,
    /// `Some(reason)`: the picture is mostly ground by nature.
    pub sparse: Option<String>,
    /// What the picture shows: the widget, or the content of the window it opens.
    pub surface: Surface,
    /// A color behind the picture, for a widget that overlays another.
    pub backdrop: Option<String>,
    /// A thin outline around the stage.
    pub frame: bool,
    pub stage: (u32, u32),
    /// How many builder methods of the class the XML cannot express (callbacks, styles).
    pub code_only: usize,
}

/// The widgets of the page and the component map that lowers their instances.
#[derive(Debug, Clone)]
pub struct Catalog {
    pub widgets: Vec<Widget>,
    /// The structs the widgets take as items (`RibbonTab`).
    pub items: Vec<Widget>,
    pub map: ComponentMap,
    /// The parameters of the api.json functions that are narrower than 32 bits, by class and
    /// function: `None` for a parameter of another type. The component model writes them as `u32`.
    narrow: BTreeMap<(String, String), Vec<Option<Prim>>>,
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
            let next_ends = chars.get(i + 1).is_none_or(|n| n.is_whitespace());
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

/// The file name of a definition: `ProgressBar` -> `progress_bar`.
#[must_use]
pub fn file_stem(class: &str) -> String {
    kebab(class).replace('-', "_")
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

    // The structs the widgets take as items, and those they take in turn.
    let mut items: Vec<Widget> = Vec::new();
    let mut queue: Vec<String> = Vec::new();
    for w in &widgets {
        queue.extend(w.fields.iter().filter_map(|f| f.ty.item_class()));
    }
    while let Some(class) = queue.pop() {
        // A widget that another widget takes as a value is its own component.
        if items.iter().any(|i| i.class == class) || classes.contains(&class) {
            continue;
        }
        // Every constructor the page can call has a tag: `<widgets:rich-text-doc>` is `create`,
        // `<widgets:rich-text-doc-from-markdown>` is `create_from_markdown`.
        let constructors = item_constructors(&class, version);
        if constructors.is_empty() {
            errors.push(format!("{class} has no constructor the page can call"));
        }
        for (i, ctor) in constructors.iter().enumerate() {
            match resolve_item(version, &class, ctor, i == 0) {
                Ok(w) => {
                    queue.extend(w.fields.iter().filter_map(|f| f.ty.item_class()));
                    items.push(w);
                }
                Err(mut e) => errors.append(&mut e),
            }
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    items.sort_by(|a, b| a.class.cmp(&b.class));
    // The page lists widgets in the order of api.json.
    widgets.sort_by_key(|w| classes.iter().position(|c| c == &w.class));
    let library = ComponentLibrary {
        name: AzString::from(LIBRARY),
        version: AzString::from("0.1.0"),
        description: AzString::from("The widgets of azul-layout."),
        components: widgets
            .iter()
            .filter(|w| w.gap.is_none())
            .chain(items.iter())
            .map(Widget::component)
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
    // The instances inside the definitions name widgets and fields that exist.
    for w in &widgets {
        for f in &w.fields {
            check_instances(
                &f.children,
                &map,
                &format!("{}.{}", w.class, f.name),
                &mut errors,
            );
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    // What a widget holds after its constructor: read from the widget the sample builds.
    for w in widgets.iter_mut().filter(|w| w.gap.is_none()) {
        if let Err(e) = w.read_defaults(&map) {
            errors.push(e);
        }
    }
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    Ok(Catalog {
        widgets,
        items,
        map,
        narrow: narrow_params(version),
    })
}

/// The parameters of the api.json functions that are `u8` or `u16`, by class and function name.
fn narrow_params(version: &VersionData) -> BTreeMap<(String, String), Vec<Option<Prim>>> {
    let mut out = BTreeMap::new();
    for module in version.api.values() {
        for (class, data) in &module.classes {
            let functions = data.constructors.iter().chain(data.functions.iter()).flatten();
            for (name, f) in functions {
                let params: Vec<Option<Prim>> = f
                    .fn_args
                    .iter()
                    .filter_map(|a| a.iter().next())
                    .filter(|(n, _)| n.as_str() != "self")
                    .map(|(_, ty)| match ty.as_str() {
                        "u8" => Some(Prim::U8),
                        "u16" => Some(Prim::U16),
                        _ => None,
                    })
                    .collect();
                if params.iter().any(Option::is_some) {
                    out.insert((class.clone(), name.clone()), params);
                }
            }
        }
    }
    out
}

/// Checks the instances of widgets (`<widgets:ribbon-tab label="Home"/>`) among `nodes`: the
/// widget exists, every attribute is a field of it, every constructor argument is given.
fn check_instances(nodes: &[XmlNodeChild], map: &ComponentMap, at: &str, errors: &mut Vec<String>) {
    for node in nodes {
        let XmlNodeChild::Element(e) = node else {
            continue;
        };
        let tag = e.node_type.as_str();
        if let Some(name) = tag.strip_prefix(&format!("{LIBRARY}:")) {
            let Some(def) = map.get(LIBRARY, name) else {
                errors.push(format!("{at}: no widget <{tag}>"));
                continue;
            };
            let fields = def.data_model.fields.as_ref();
            for pair in e.attributes.as_slice() {
                let key = pair.key.as_str();
                let known = fields.iter().any(|f| f.name.as_str() == key);
                if !known {
                    errors.push(format!("{at}: <{tag}> has no field `{key}`"));
                }
            }
            for f in fields.iter().filter(|f| f.required) {
                let is_child = matches!(
                    f.field_type,
                    ComponentFieldType::StyledDom
                        | ComponentFieldType::VecType(_)
                        | ComponentFieldType::StructRef(_)
                );
                let given = if is_child {
                    true
                } else {
                    e.attributes.get_key(f.name.as_str()).is_some()
                };
                if !given {
                    errors.push(format!(
                        "{at}: <{tag}> needs the field `{}`",
                        f.name.as_str()
                    ));
                }
            }
        }
        check_instances(e.children.as_ref(), map, at, errors);
    }
}

impl FieldType {
    /// The struct class an item or a struct field builds.
    fn item_class(&self) -> Option<String> {
        match self {
            Self::Items { elem } => Some(elem.clone()),
            Self::Struct { class } => Some(class.clone()),
            _ => None,
        }
    }
}

/// The one argument of a setter: its name and type. A setter that takes more than one argument
/// has no field of its own: only code calls it.
fn setter_arg(f: &FunctionData) -> Option<(&String, &String)> {
    let mut args = f
        .fn_args
        .iter()
        .filter_map(|a| a.iter().next())
        .filter(|(n, _)| n.as_str() != "self");
    let first = args.next()?;
    args.next().is_none().then_some(first)
}

/// The struct `class` as a widget that builds a value: its `create` constructor and every
/// builder method the page can express. It has no definition file; its instances give the
/// values.
fn resolve_item(
    version: &VersionData,
    class_name: &str,
    ctor_name: &str,
    primary: bool,
) -> Result<Widget, Vec<String>> {
    let Some((_, _, class)) = version.find_class(class_name) else {
        return Err(vec![format!("no class {class_name}")]);
    };
    let ctor_name = ctor_name.to_string();
    let Some(ctor) = class.constructors.as_ref().and_then(|c| c.get(&ctor_name)) else {
        return Err(vec![format!(
            "{class_name} has no constructor `{ctor_name}`"
        )]);
    };
    let mut fields = Vec::new();
    let mut errors = Vec::new();
    for arg in &ctor.fn_args {
        let Some((name, ty)) = arg.iter().next() else {
            continue;
        };
        match FieldType::of(ty, version) {
            Some(field_type) => fields.push(Field {
                name: name.clone(),
                ty: field_type,
                ctor_arg: true,
                setter: None,
                value: None,
                children: Vec::new(),
                default: None,
                unset: false,
                note: ctor
                    .arg_docs
                    .as_ref()
                    .and_then(|d| d.get(name))
                    .map(|l| first_sentence(l))
                    .unwrap_or_default(),
            }),
            None => errors.push(format!(
                "{class_name}::{ctor_name} takes a {ty}, which the page cannot build"
            )),
        }
    }
    let mut code_only = 0usize;
    for (name, f) in class.functions.iter().flatten() {
        let Some(field) = name.strip_prefix("with_") else {
            continue;
        };
        let supported = eval::SUPPORTED.contains(&(class_name, name.as_str()));
        let typed = setter_arg(f).and_then(|(_, ty)| FieldType::of(ty, version));
        match (supported, typed) {
            (true, Some(field_type)) if !fields.iter().any(|x| x.name == field) => {
                fields.push(Field {
                    name: field.to_string(),
                    ty: field_type,
                    ctor_arg: false,
                    setter: Some(name.clone()),
                    value: None,
                    children: Vec::new(),
                    default: None,
                    unset: false,
                    note: doc_of(f),
                });
            }
            (true, Some(_)) => {}
            _ => code_only += 1,
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(Widget {
        class: class_name.to_string(),
        tag: if primary {
            kebab(class_name)
        } else {
            format!(
                "{}-{}",
                kebab(class_name),
                ctor_name
                    .strip_prefix("create_")
                    .unwrap_or(&ctor_name)
                    .replace('_', "-")
            )
        },
        constructor: ctor_name,
        finish: String::new(),
        summary: class.doc.as_deref().map(first_sentence).unwrap_or_default(),
        fields,
        omits: Vec::new(),
        gap: None,
        blank: None,
        sparse: None,
        surface: Surface::Widget,
        backdrop: None,
        frame: false,
        stage: (0, 0),
        code_only,
    })
}

fn resolve(version: &VersionData, def: &WidgetDef) -> Result<Widget, Vec<String>> {
    let src = &def.source;
    let mut errors: Vec<String> = Vec::new();
    let Some(class) = version.get_class("widgets", &def.class) else {
        return Err(vec![format!("{src}: no class {}", def.class)]);
    };
    let ctors = class.constructors.as_ref();
    let functions = class.functions.as_ref();
    if let Some(reason) = &def.gap {
        // A gap must be real: the evaluator builds no constructor of the class.
        let buildable = ctors.iter().copied().flatten().any(|(name, f)| {
            eval::SUPPORTED.contains(&(def.class.as_str(), name.as_str()))
                && f.fn_args
                    .iter()
                    .filter_map(|a| a.iter().next())
                    .all(|(_, ty)| FieldType::of(ty, version).is_some())
        });
        if buildable {
            return Err(vec![format!(
                "{src}: {} has a constructor the page can call; remove its <gap>",
                def.class
            )]);
        }
        return Ok(Widget {
            class: def.class.clone(),
            tag: kebab(&def.class),
            constructor: String::new(),
            finish: "dom".to_string(),
            summary: class.doc.as_deref().map(first_sentence).unwrap_or_default(),
            fields: Vec::new(),
            omits: Vec::new(),
            gap: Some(reason.clone()),
            blank: None,
            sparse: None,
            surface: Surface::Widget,
            backdrop: None,
            frame: false,
            stage: (0, 0),
            code_only: 0,
        });
    }
    let Some(ctor) = ctors.and_then(|c| c.get(&def.constructor)) else {
        return Err(vec![format!(
            "{src}: {} has no constructor `{}`",
            def.class, def.constructor
        )]);
    };
    if !eval::SUPPORTED.contains(&(def.class.as_str(), def.constructor.as_str())) {
        return Err(vec![format!(
            "{src}: the evaluator cannot call {}::{} (an argument is not text, bool, a number, an \
             enum, a list of texts, a color, content or a struct it can build)",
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
        let (value, children) = match (&field_type, use_) {
            (t, Some(u)) if t.is_child() => (None, u.children.clone()),
            (_, Some(u)) if u.value.is_some() => (u.value.clone(), Vec::new()),
            _ => {
                errors.push(format!(
                    "{src}: constructor argument `{name}` needs a value: <field name=\"{name}\" value=\"..\"/>"
                ));
                continue;
            }
        };
        if let Some(v) = &value {
            if let Err(e) = field_type.check(v) {
                errors.push(format!("{src}: field `{name}`: {e}"));
            }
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
            value,
            children,
            default: None,
            unset: false,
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
        let Some((_, ty)) = setter_arg(f) else {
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
            children: use_.children.clone(),
            default: use_.default.clone(),
            unset: use_.unset,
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
                && setter_arg(f).is_some_and(|(_, ty)| FieldType::of(ty, version).is_some());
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

    Ok(Widget {
        class: def.class.clone(),
        tag: kebab(&def.class),
        constructor: def.constructor.clone(),
        finish: "dom".to_string(),
        summary: class.doc.as_deref().map(first_sentence).unwrap_or_default(),
        fields,
        omits: def.omits.clone(),
        gap: None,
        blank: def.blank.clone(),
        sparse: def.sparse.clone(),
        surface: def.surface,
        backdrop: def.backdrop.clone(),
        frame: def.frame,
        stage: def.stage,
        code_only,
    })
}

impl Widget {
    /// Fills the defaults of the fields from the widget the sample builds: the instance is
    /// lowered to the IR and everything but the last call, `dom`, is evaluated.
    fn read_defaults(&mut self, map: &ComponentMap) -> Result<(), String> {
        // The widget after its constructor: the instance with only the constructor arguments
        // (and the children), none of the sample customizations.
        let mut bare = self.clone();
        for f in bare
            .fields
            .iter_mut()
            .filter(|f| !f.ctor_arg && !f.ty.is_child())
        {
            f.value = None;
        }
        let nodes = bare.nodes(false)?;
        let components = Components {
            map,
            template: &|_: &ComponentDef| None,
        };
        let module = lower_components_fragment(
            &nodes,
            "",
            &render_fn_name(&self.tag),
            Vec::new(),
            &components,
        );
        let root = module
            .items
            .last()
            .ok_or_else(|| format!("{}: the instance lowers to nothing", self.class))?;
        let Expr::Method { recv, .. } = &root.value else {
            return Err(format!("{}: the instance is no widget call", self.class));
        };
        let Value::Obj(object) = eval::eval(recv).map_err(|e| format!("{}: {e}", self.class))?
        else {
            return Err(format!("{}: the sample built no object", self.class));
        };
        let debug = eval::debug_of(&self.class, &*object).unwrap_or_default();
        for f in self
            .fields
            .iter_mut()
            .filter(|f| !f.ctor_arg && !f.ty.is_child())
        {
            if f.default.is_none() && !f.unset {
                match debug_field(&debug, &f.name).and_then(|raw| decode_debug(&f.ty, &raw)) {
                    Some(Some(text)) => f.default = Some(text),
                    Some(None) => f.unset = true,
                    None => {}
                }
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
                    name: AzString::from(f.xml_name().as_str()),
                    field_type: f.ty.component_type(),
                    default_value: match shown {
                        Some(text) if !f.ty.is_child() => {
                            OptionComponentDefaultValue::Some(f.ty.component_default(text))
                        }
                        _ => OptionComponentDefaultValue::None,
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
            .map(|f| AzString::from(f.xml_name().as_str()))
            .collect();
        let setters: Vec<AzStringPair> = self
            .fields
            .iter()
            .filter_map(|f| {
                f.setter.as_ref().map(|s| AzStringPair {
                    key: AzString::from(f.xml_name().as_str()),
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
                finish: AzString::from(self.finish.as_str()),
            }),
            render_fn_source: None.into(),
        }
    }

    /// The instance XML: `full` sets every field (at its sample or default), otherwise only
    /// the constructor arguments and the fields the sample customizes. Fields given as
    /// children are in both.
    #[must_use]
    pub fn instance_xml(&self, full: bool) -> String {
        let mut attrs: Vec<(String, String)> = Vec::new();
        for f in self.fields.iter().filter(|f| !f.ty.is_child()) {
            let value = if f.ctor_arg {
                f.value.clone()
            } else if full {
                f.value.clone().or_else(|| f.default.clone())
            } else {
                f.customized().map(str::to_string)
            };
            if let Some(v) = value {
                attrs.push((f.xml_name(), v));
            }
        }
        let slots = self
            .fields
            .iter()
            .filter(|f| matches!(f.ty, FieldType::Slot))
            .count();
        let mut body = String::new();
        for f in self.fields.iter().filter(|f| f.ty.is_child()) {
            if f.children.is_empty() {
                continue;
            }
            let shares_class = f.ty.item_class().is_some_and(|c| {
                self.fields
                    .iter()
                    .filter(|g| g.name != f.name && !g.children.is_empty())
                    .any(|g| g.ty.item_class().as_deref() == Some(c.as_str()))
            });
            if (matches!(f.ty, FieldType::Slot) && slots > 1) || shares_class {
                body.push_str(&format!("    <slot name=\"{}\">\n", f.name));
                write_children(&mut body, &f.children, 2);
                body.push_str("    </slot>\n");
            } else {
                write_children(&mut body, &f.children, 1);
            }
        }
        let tag = format!("{LIBRARY}:{}", self.tag);
        let mut out = format!("<{tag}");
        if attrs.len() <= 1 {
            for (k, v) in &attrs {
                out.push_str(&format!(" {k}=\"{}\"", escape_attr(v)));
            }
        } else {
            for (k, v) in &attrs {
                out.push_str(&format!("\n    {k}=\"{}\"", escape_attr(v)));
            }
            if body.is_empty() {
                out.push('\n');
            }
        }
        if body.is_empty() {
            out.push_str("/>");
        } else {
            out.push_str(&format!(">\n{body}</{tag}>"));
        }
        out
    }

    /// One note per field, for the definition a reader copies: the name of the field, its
    /// head (`name (type, default)`) and its text.
    #[must_use]
    pub fn field_notes(&self) -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        for f in &self.fields {
            let default = if f.ctor_arg || f.ty.is_child() {
                if f.ty.is_child() {
                    "child elements".to_string()
                } else {
                    "required".to_string()
                }
            } else {
                match &f.default {
                    Some(d) if d.is_empty() => "default empty".to_string(),
                    Some(d) => format!("default {d}"),
                    None if f.unset => "default unset".to_string(),
                    None => "no default read".to_string(),
                }
            };
            let mut note = f.note.clone();
            match &f.ty {
                FieldType::Enum { variants, .. } => {
                    note.push_str(&format!(" One of: {}.", variants.join(", ")));
                }
                FieldType::TextList => note.push_str(" Separate the texts with |."),
                FieldType::FloatList => note.push_str(" Separate the numbers with |."),
                _ => {}
            }
            let head = format!("{} ({}, {default})", f.xml_name(), f.ty.word());
            out.push((f.xml_name(), head, note));
        }
        out
    }

    /// The instance XML a reader copies: a comment per field (type, default, note), then
    /// the complete instance.
    #[must_use]
    pub fn documented_xml(&self) -> String {
        let mut out = String::new();
        for (_, head, note) in self.field_notes() {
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
        Ok(self.lower(widget, &widget.nodes(full)?))
    }

    /// The IR of the XML `nodes` of an instance of `widget`: one item `render_<tag>`.
    #[must_use]
    pub fn lower(&self, widget: &Widget, nodes: &[XmlNodeChild]) -> Module {
        let components = Components {
            map: &self.map,
            template: &|_: &ComponentDef| None,
        };
        let mut module = lower_components_fragment(
            nodes,
            "",
            &Self::function_name(widget),
            Vec::new(),
            &components,
        );
        for item in &mut module.items {
            item.value.walk_mut(&mut |e| self.narrow_ints(e));
        }
        module
    }

    /// Gives the integer arguments of the call `e` the width of the api.json parameter. The
    /// component model has no integer narrower than 32 bits, so a `u8` or a `u16` arrives as a
    /// `u32`. A language that types literals (Java, OCaml) needs the width.
    fn narrow_ints(&self, e: &mut Expr) {
        let (Expr::Call { class, method, args } | Expr::Method { class, method, args, .. }) = e
        else {
            return;
        };
        let Some(params) = self.narrow.get(&(class.clone(), method.clone())) else {
            return;
        };
        for (arg, param) in args.iter_mut().zip(params) {
            if let (Expr::Int { ty, .. }, Some(narrow)) = (arg, param) {
                *ty = *narrow;
            }
        }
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

fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Writes `nodes` as XML, one element per line, `depth` levels in (four spaces each).
fn write_children(out: &mut String, nodes: &[XmlNodeChild], depth: usize) {
    let pad = "    ".repeat(depth);
    for node in nodes {
        match node {
            XmlNodeChild::Text(t) => {
                let t = t.as_str().trim();
                if !t.is_empty() {
                    out.push_str(&format!("{pad}{}\n", escape_text(t)));
                }
            }
            XmlNodeChild::Element(e) => {
                out.push_str(&format!("{pad}<{}", e.node_type.as_str()));
                for pair in e.attributes.as_slice() {
                    out.push_str(&format!(
                        " {}=\"{}\"",
                        pair.key.as_str(),
                        escape_attr(pair.value.as_str())
                    ));
                }
                let kids = e.children.as_ref();
                let only_text = kids.iter().all(|k| matches!(k, XmlNodeChild::Text(_)));
                if kids.is_empty() {
                    out.push_str("/>\n");
                } else if only_text {
                    let text: String = kids.iter().filter_map(XmlNodeChild::as_text).collect();
                    out.push_str(&format!(
                        ">{}</{}>\n",
                        escape_text(text.trim()),
                        e.node_type.as_str()
                    ));
                } else {
                    out.push_str(">\n");
                    write_children(out, kids, depth + 1);
                    out.push_str(&format!("{pad}</{}>\n", e.node_type.as_str()));
                }
            }
        }
    }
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
        if best.as_ref().is_none_or(|(i, _)| indent < *i) {
            best = Some((indent, raw.to_string()));
        }
    }
    best.map(|(_, v)| v)
}

/// The default a `Debug` value of a field of type `ty` stands for: `Some(Some(text))`, `Some(None)`
/// for an `Option` that is `None`, `None` when the text is not a value of the type.
fn decode_debug(ty: &FieldType, raw: &str) -> Option<Option<String>> {
    let raw = raw.trim();
    if raw == "None" {
        return Some(None);
    }
    let inner = raw
        .strip_prefix("Some(")
        .and_then(|r| r.strip_suffix(')'))
        .unwrap_or(raw);
    let text = match ty {
        FieldType::Text | FieldType::OptionText => unquote(inner),
        FieldType::Bool => matches!(inner, "true" | "false").then(|| inner.to_string()),
        FieldType::Int(_) => inner.parse::<i128>().ok().map(|n| n.to_string()),
        FieldType::Float(_) => inner.parse::<f64>().ok().map(|n| n.to_string()),
        FieldType::Enum { variants, .. } => variants
            .iter()
            .any(|v| v == inner)
            .then(|| inner.to_string()),
        FieldType::TextList
        | FieldType::FloatList
        | FieldType::Color
        | FieldType::Slot
        | FieldType::DomList
        | FieldType::Items { .. }
        | FieldType::Struct { .. } => None,
    };
    text.map(Some)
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
