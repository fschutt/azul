//! Lower DOM markup (subtrees, component templates, pages, and pasted HTML) to
//! the language-neutral codegen IR ([`azul_css::codegen::ir`]).
//!
//! Selects element constructors, CSS matches, inline styles, template `{name}`
//! parameters, and component calls without emitting target-language source directly.
//! Template placeholders apply only when `params` is `Some`; whitespace collapses outside `<pre>`.

use alloc::{
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::cell::RefCell;

use azul_css::{
    codegen::ir::{
        AppSpec, ComponentSpec, EnumShape, Expr, Ident, Item, ItemParam, LibrarySpec, Module,
        Prim,
    },
    css::{
        Css, CssDeclaration, CssPath, CssPathPseudoSelector, CssPathSelector, CssRuleBlock,
        NodeTypeTag,
    },
    AzString,
};

use super::render_fn_name;
use crate::{
    dom::{AttributeNameValue, AttributeType, NodeType, TabIndex},
    id::NodeId,
    styled_dom::StyledDom,
    window::{AzStringPair, StringPairVec},
    xml::{
        attributes::{self, NodeSetting},
        collect_style_text, element_draws_nothing, get_body_node, get_html_node, normalize_casing,
        tag_to_node_type, tag_to_node_type_tag, CompileError, ComponentCallCodegen,
        ComponentCodegen, ComponentDataField, ComponentDataModel, ComponentDef,
        ComponentDefaultValue, ComponentFieldType, ComponentMap, OptionComponentDefaultValue,
        ResultStyledDomRenderDomError, XmlAttributeMap, XmlNode, XmlNodeChild,
        MAX_XML_NESTING_DEPTH,
    },
};

// Public API

/// A `{name}` placeholder of a template fragment: a string parameter of the
/// generated render function.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FragmentParam {
    /// Placeholder name (`text`, `href`, ...) as written in the template.
    pub name: String,
    /// The value the component was made with (a keyword default in the
    /// languages that have them; the registration's fallback).
    pub default: String,
}

impl FragmentParam {
    /// A parameter with its default value.
    #[must_use]
    pub fn new(name: &str, default: &str) -> Self {
        Self {
            name: name.to_string(),
            default: default.to_string(),
        }
    }
}

/// Lower `root_nodes` (a subtree or component template, not a whole page)
/// to one IR item `fn_name` that builds a `Dom`.
///
/// - `stylesheet`: CSS source whose matching rules become `with_css` calls.
/// - `params`: `Some` lowers a template (`{name}` placeholders become `String` parameters,
///   `{{`/`}}` become literal braces); `None` lowers plain markup.
/// - Multiple roots or a text root are wrapped in a single `div`; `doc` adds item doc lines.
///
/// See [`lower_components_fragment`] for markup with component instances.
#[must_use]
pub fn lower_xml_fragment(
    root_nodes: &[XmlNodeChild],
    stylesheet: &str,
    fn_name: &str,
    params: Option<&[FragmentParam]>,
    doc: Vec<String>,
) -> Module {
    Module {
        items: vec![lower_item(
            root_nodes,
            stylesheet,
            Ident::from_text(fn_name),
            params,
            doc,
            None,
        )],
        ..Module::default()
    }
}

/// Lower `root_nodes` to an app ([`Module::app`]) with a `render_ui` item for `title`.
///
/// A single `<body>` root becomes the window body; other roots are wrapped inside one.
#[must_use]
pub fn lower_xml_fragment_app(root_nodes: &[XmlNodeChild], stylesheet: &str, title: &str) -> Module {
    let mut m = lower_xml_fragment(root_nodes, stylesheet, APP_ROOT, None, Vec::new());
    m.app = Some(app_spec(root_nodes, title, false));
    m
}

/// Lower a full HTML document (`<html>` with `<head><style>` and `<body>`, or a
/// fragment wrapped into one) to a [`Module`] containing its body and `<style>` sheets.
///
/// # Errors
///
/// Returns an error if the parsed document has no `<body>`.
#[allow(clippy::result_large_err)] // the crate's #[repr(C,u8)] FFI error enum (xml.rs CompileError)
pub fn lower_xml_page_app(root_nodes: &[XmlNodeChild], title: &str) -> Result<Module, CompileError> {
    let html = get_html_node(root_nodes)?;
    let body = get_body_node(html.children.as_ref())?.clone();
    let style = document_style_text(root_nodes);
    Ok(lower_xml_fragment_app(
        &[XmlNodeChild::Element(body)],
        &style,
        title,
    ))
}

/// Every `<style>` block's text in `root_nodes` (the document's head and
/// body), in document order: the stylesheet a pasted page or fragment
/// carries.
#[must_use]
pub fn document_style_text(root_nodes: &[XmlNodeChild]) -> String {
    let mut out: Vec<String> = Vec::new();
    for c in root_nodes {
        if let XmlNodeChild::Element(n) = c {
            if normalize_casing(n.node_type.as_str()) == "style" {
                let t = n.get_text_content();
                if !t.is_empty() {
                    out.push(t);
                }
            } else {
                collect_style_text(n, &mut out, 0);
            }
        }
    }
    out.join("\n")
}

/// Split parsed XML into `(body_nodes, concatenated_style_css, is_full_document)`.
///
/// # Errors
///
/// Returns an error if a full document has no `<body>`.
pub fn markup_parts(
    root_nodes: &[XmlNodeChild],
) -> Result<(Vec<XmlNodeChild>, String, bool), String> {
    let css = document_style_text(root_nodes);
    let is_page = root_nodes.iter().any(|c| {
        matches!(c, XmlNodeChild::Element(n)
            if ["html", "body", "head"].iter().any(|t| n.node_type.as_str().eq_ignore_ascii_case(t)))
    });
    if !is_page {
        return Ok((root_nodes.to_vec(), css, false));
    }
    let html = get_html_node(root_nodes).map_err(|e| e.to_string())?;
    let body = get_body_node(html.children.as_ref())
        .map_err(|e| e.to_string())?
        .clone();
    Ok((vec![XmlNodeChild::Element(body)], css, true))
}

/// Derives the default render function name (`render_<id_or_class_or_tag>`, or
/// `render_ui` for multiple/text/component roots).
#[must_use]
pub fn default_fn_name(root_nodes: &[XmlNodeChild]) -> String {
    let Some(n) = single_element_root(root_nodes, true) else {
        return render_fn_name(APP_ROOT_BASE);
    };
    let raw = n.node_type.as_str();
    // A lone component instance emits a call to its own function (`render_<name>`),
    // so the enclosing fragment must not claim that name.
    if component_tag(raw).is_some() {
        return render_fn_name(APP_ROOT_BASE);
    }
    let first = |k: &str| {
        n.attributes
            .get_key(k)
            .and_then(|v| v.as_str().split_whitespace().next().map(ToString::to_string))
    };
    let base = first("id")
        .or_else(|| first("class"))
        .unwrap_or_else(|| normalize_casing(raw));
    render_fn_name(&base)
}

/// `render_ui`'s base.
const APP_ROOT_BASE: &str = "ui";

// Component boundaries
//
// `<library:name ..>` instances resolve via `Components`: `RenderFunction` emits an
// `Expr::ItemCall` (callees ordered before callers; cycles or missing components emit
// an empty div note), `Element` emits the HTML tag, and `Call` emits the widget constructor.

/// A component's markup, as the code export reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentMarkup {
    /// The template with its `{placeholders}` and nested instances as tags
    /// (`is_template`), or what the component renders with its default data.
    pub nodes: Vec<XmlNodeChild>,
    /// The CSS its elements take (the component's own stylesheet).
    pub css: String,
    pub is_template: bool,
}

impl ComponentMarkup {
    /// Renders `def` with its default data model via [`styled_dom_markup`].
    ///
    /// # Errors
    ///
    /// Returns an error if `def.render_fn` fails.
    pub fn rendered(def: &ComponentDef, map: &ComponentMap) -> Result<Self, String> {
        match (def.render_fn)(def, &def.data_model, map) {
            ResultStyledDomRenderDomError::Ok(sd) => Ok(Self {
                nodes: styled_dom_markup(&sd),
                css: def.css.as_str().to_string(),
                is_template: false,
            }),
            ResultStyledDomRenderDomError::Err(e) => Err(format!(
                "render_fn failed for `{}`: {e:?}",
                def.id.qualified_name()
            )),
        }
    }
}

/// Component lookup context and optional template source for lowering.
///
/// Core has no XML parser, so `template` lets the caller supply parsed templates
/// and returns `None` to fall back to rendered output.
pub struct Components<'a> {
    pub map: &'a ComponentMap,
    pub template: &'a dyn Fn(&ComponentDef) -> Option<Result<ComponentMarkup, String>>,
}

impl core::fmt::Debug for Components<'_> {
    /// Skips printing the non-debuggable template callback closure.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Components").finish_non_exhaustive()
    }
}

impl<'a> Components<'a> {
    /// No templates: every component is exported as what it renders.
    #[must_use]
    pub fn rendered_only(map: &'a ComponentMap) -> Self {
        Self {
            map,
            template: &no_template,
        }
    }
}

const fn no_template(_: &ComponentDef) -> Option<Result<ComponentMarkup, String>> {
    None
}

/// Lowers `root_nodes` with component instances into a [`Module`],
/// emitting each used component item in callee-first order before `fn_name`.
#[must_use]
pub fn lower_components_fragment(
    root_nodes: &[XmlNodeChild],
    stylesheet: &str,
    fn_name: &str,
    doc: Vec<String>,
    components: &Components<'_>,
) -> Module {
    let reg = Registry::new(components, fn_name);
    let root = lower_item(
        root_nodes,
        stylesheet,
        Ident::from_text(fn_name),
        None,
        doc,
        Some(&reg),
    );
    Module {
        items: reg.finish(root),
        ..Module::default()
    }
}

/// [`lower_components_fragment`] as an app ([`Module::app`], root
/// `render_ui`, see [`lower_xml_fragment_app`]).
#[must_use]
pub fn lower_components_app(
    root_nodes: &[XmlNodeChild],
    stylesheet: &str,
    title: &str,
    components: &Components<'_>,
) -> Module {
    let mut m = lower_components_fragment(root_nodes, stylesheet, APP_ROOT, Vec::new(), components);
    m.app = Some(app_spec(root_nodes, title, true));
    m
}

/// Lowers all components in `defs` under `library` into render items plus a [`LibrarySpec`],
/// collecting warnings for missing templates or failed renders.
#[must_use]
pub fn lower_component_library(
    library: &str,
    version: &str,
    defs: &[&ComponentDef],
    components: &Components<'_>,
    warnings: &mut Vec<String>,
) -> Module {
    let reg = Registry::new(components, "");
    let mut specs = Vec::new();
    for def in defs {
        let Some(d) = reg.define(def) else {
            continue;
        };
        let (_, descriptions) = component_params(&def.data_model);
        specs.push(ComponentSpec {
            item: d.item,
            name: def.id.name.as_str().to_string(),
            display_name: def.display_name.as_str().to_string(),
            description: def.description.as_str().to_string(),
            data_model: def.data_model.name.as_str().to_string(),
            data_model_description: def.data_model.description.as_str().to_string(),
            field_descriptions: if d.params.is_empty() {
                Vec::new()
            } else {
                descriptions
            },
        });
    }
    warnings.extend(reg.warnings.take());
    Module {
        items: reg.items.into_inner(),
        app: None,
        library: Some(LibrarySpec {
            name: library.to_string(),
            version: version.to_string(),
            components: specs,
        }),
    }
}

/// Extracts template string parameters and field descriptions for non-callback,
/// non-slot fields in `dm`.
#[must_use]
pub fn component_params(dm: &ComponentDataModel) -> (Vec<FragmentParam>, Vec<String>) {
    dm.fields
        .as_ref()
        .iter()
        .filter(|f| {
            !matches!(
                f.field_type,
                ComponentFieldType::Callback(_) | ComponentFieldType::StyledDom
            )
        })
        .map(|f| {
            (
                FragmentParam::new(f.name.as_str(), &default_text(&f.default_value)),
                f.description.as_str().to_string(),
            )
        })
        .unzip()
}

/// A field's default value as text (the way a template substitutes it).
#[must_use]
pub fn default_text(v: &OptionComponentDefaultValue) -> String {
    match v {
        OptionComponentDefaultValue::Some(d) => match d {
            ComponentDefaultValue::String(s)
            | ComponentDefaultValue::CallbackFnPointer(s)
            | ComponentDefaultValue::Json(s) => s.as_str().to_string(),
            ComponentDefaultValue::Bool(b) => b.to_string(),
            ComponentDefaultValue::I32(n) => n.to_string(),
            ComponentDefaultValue::I64(n) => n.to_string(),
            ComponentDefaultValue::U32(n) => n.to_string(),
            ComponentDefaultValue::U64(n) => n.to_string(),
            ComponentDefaultValue::Usize(n) => n.to_string(),
            ComponentDefaultValue::F32(n) => n.to_string(),
            ComponentDefaultValue::F64(n) => n.to_string(),
            ComponentDefaultValue::ColorU(c) => {
                format!("#{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a)
            }
            ComponentDefaultValue::None | ComponentDefaultValue::ComponentInstance(_) => {
                String::new()
            }
        },
        OptionComponentDefaultValue::None => String::new(),
    }
}

/// Converts a rendered [`StyledDom`] back into markup elements and non-whitespace text nodes.
#[must_use]
pub fn styled_dom_markup(sd: &StyledDom) -> Vec<XmlNodeChild> {
    let mut budget = sd.node_data.as_ref().len();
    if budget == 0 {
        return Vec::new();
    }
    markup_node(sd, NodeId::new(0), 0, &mut budget)
        .into_iter()
        .collect()
}

fn markup_node(sd: &StyledDom, id: NodeId, depth: usize, budget: &mut usize) -> Option<XmlNodeChild> {
    let nd = sd.node_data.as_ref().get(id.index())?;
    if let NodeType::Text(t) = nd.get_node_type() {
        let s = t.as_str();
        return (!s.trim().is_empty()).then(|| XmlNodeChild::Text(AzString::from(s)));
    }
    let mut classes: Vec<&str> = Vec::new();
    let mut ids: Vec<&str> = Vec::new();
    for attr in nd.attributes().as_ref() {
        if let Some(c) = attr.as_class() {
            classes.push(c);
        } else if let Some(i) = attr.as_id() {
            ids.push(i);
        }
    }
    let mut attrs: Vec<AzStringPair> = Vec::new();
    if !ids.is_empty() {
        attrs.push(AzStringPair::create(
            AzString::from("id"),
            AzString::from(ids.join(" ").as_str()),
        ));
    }
    if !classes.is_empty() {
        attrs.push(AzStringPair::create(
            AzString::from("class"),
            AzString::from(classes.join(" ").as_str()),
        ));
    }
    let mut children: Vec<XmlNodeChild> = Vec::new();
    if depth < MAX_XML_NESTING_DEPTH {
        let hierarchy = sd.node_hierarchy.as_ref();
        let mut next = hierarchy.get(id.index()).and_then(|h| h.first_child_id(id));
        while let Some(c) = next {
            // Bounded by the node count: a corrupted sibling chain must not
            // loop forever.
            if *budget == 0 {
                break;
            }
            *budget -= 1;
            if let Some(x) = markup_node(sd, c, depth + 1, budget) {
                children.push(x);
            }
            next = hierarchy.get(c.index()).and_then(super::super::styled_dom::NodeHierarchyItem::next_sibling_id);
        }
    }
    Some(XmlNodeChild::Element(XmlNode {
        node_type: nd.get_node_type().get_path().to_string().into(),
        attributes: XmlAttributeMap::from(StringPairVec::from_vec(attrs)),
        children: children.into(),
    }))
}

/// The root item of an app.
const APP_ROOT: &str = "render_ui";

fn app_spec(root_nodes: &[XmlNodeChild], title: &str, instances: bool) -> AppSpec {
    let is_body = single_element_root(root_nodes, instances)
        .is_some_and(|n| normalize_casing(n.node_type.as_str()) == "body");
    AppSpec {
        title: title.to_string(),
        root: Ident::from_text(APP_ROOT),
        is_body,
    }
}

fn parse_stylesheet(stylesheet: &str) -> Css {
    let mut css = if stylesheet.trim().is_empty() {
        Css::empty()
    } else {
        azul_css::parser2::new_from_str(stylesheet).0
    };
    css.sort_by_specificity();
    css
}

/// One item: `nodes` lowered with `stylesheet` (and `params` for a
/// template); the notes of the lowering (a missing component, a cut
/// recursion) join its doc.
fn lower_item(
    nodes: &[XmlNodeChild],
    stylesheet: &str,
    name: Ident,
    params: Option<&[FragmentParam]>,
    mut doc: Vec<String>,
    reg: Option<&Registry<'_>>,
) -> Item {
    let css = parse_stylesheet(stylesheet);
    let collected = RefCell::new(Vec::new());
    let value = lower_roots(nodes, &css, params, reg, &collected);
    for n in collected.into_inner() {
        if !doc.contains(&n) {
            doc.push(n);
        }
    }
    Item {
        name,
        doc,
        ty: "Dom".to_string(),
        params: params
            .unwrap_or(&[])
            .iter()
            .map(|p| ItemParam::string(&p.name, &p.default))
            .collect(),
        value,
    }
}

/// A component's item, once lowered: its name and its parameters (what a
/// call passes, in order).
#[derive(Debug, Clone)]
struct Def {
    item: Ident,
    params: Vec<FragmentParam>,
}

/// Every component a module calls, lowered once each into its own item.
struct Registry<'a> {
    components: &'a Components<'a>,
    /// Qualified name -> item; `None` while lowering (for cycle detection).
    /// inside it is a recursion).
    defined: RefCell<BTreeMap<String, Option<Def>>>,
    /// Taken item names -> owning component (`""` for the root).
    names: RefCell<BTreeMap<String, String>>,
    /// Finished items, callees first.
    items: RefCell<Vec<Item>>,
    warnings: RefCell<Vec<String>>,
}

impl<'a> Registry<'a> {
    fn new(components: &'a Components<'a>, root: &str) -> Self {
        let mut names = BTreeMap::new();
        if !root.is_empty() {
            names.insert(Ident::from_text(root).snake(), String::new());
        }
        Self {
            components,
            defined: RefCell::new(BTreeMap::new()),
            names: RefCell::new(names),
            items: RefCell::new(Vec::new()),
            warnings: RefCell::new(Vec::new()),
        }
    }

    /// The item of `def`, lowered first if needed. `None` while `def` is
    /// being lowered: a component that uses itself.
    fn define(&self, def: &ComponentDef) -> Option<Def> {
        let key = def.id.qualified_name();
        if let Some(state) = self.defined.borrow().get(&key) {
            return state.clone();
        }
        self.defined.borrow_mut().insert(key.clone(), None);
        let item_name = self.item_name(def, &key);
        let title = format!("`{key}` ({})", def.display_name.as_str());
        let markup = (self.components.template)(def)
            .unwrap_or_else(|| ComponentMarkup::rendered(def, self.components.map));
        let (params, item) = match markup {
            Ok(m) => {
                let mut doc = vec![title];
                let params = if m.is_template {
                    component_params(&def.data_model).0
                } else {
                    doc.push("what it renders with its default data (it has no template)".to_string());
                    self.warnings.borrow_mut().push(format!(
                        "{key} has no template (it was not made in AzBuilder): exported what it \
                         renders with its default data"
                    ));
                    Vec::new()
                };
                let item = lower_item(
                    &m.nodes,
                    &m.css,
                    item_name.clone(),
                    m.is_template.then_some(params.as_slice()),
                    doc,
                    Some(self),
                );
                (params, item)
            }
            Err(e) => {
                self.warnings.borrow_mut().push(format!("{key}: {e}"));
                (
                    Vec::new(),
                    Item {
                        name: item_name.clone(),
                        doc: vec![title, format!("could not be exported: {e}")],
                        ty: "Dom".to_string(),
                        params: Vec::new(),
                        value: dom_call("create_div", Vec::new()),
                    },
                )
            }
        };
        self.items.borrow_mut().push(item);
        let d = Def {
            item: item_name,
            params,
        };
        self.defined.borrow_mut().insert(key, Some(d.clone()));
        Some(d)
    }

    /// `render_<name>`, or `render_<library>_<name>` when another component
    /// (or the root) already has that name.
    fn item_name(&self, def: &ComponentDef, key: &str) -> Ident {
        let short = render_fn_name(def.id.name.as_str());
        let mut names = self.names.borrow_mut();
        let name = match names.get(&short) {
            Some(owner) if owner != key => render_fn_name(&format!(
                "{}_{}",
                def.id.collection.as_str(),
                def.id.name.as_str()
            )),
            _ => short,
        };
        names.insert(name.clone(), key.to_string());
        Ident::from_text(&name)
    }

    /// The module's items: every component's, then `root`.
    fn finish(self, root: Item) -> Vec<Item> {
        let mut items = self.items.into_inner();
        items.push(root);
        items
    }
}

/// `(library, name)` of an instance tag `<library:name>` (`svg:` / `html:`
/// / `xhtml:` are namespaces of elements, not libraries).
fn component_tag(raw: &str) -> Option<(&str, &str)> {
    let (library, name) = raw.split_once(':')?;
    if library.is_empty()
        || name.is_empty()
        || matches!(library.to_ascii_lowercase().as_str(), "svg" | "html" | "xhtml")
    {
        return None;
    }
    Some((library, name))
}

/// What the children of a widget instance fill: the expression of each field, and the indices
/// of the children used.
#[derive(Default)]
struct ChildValues {
    exprs: BTreeMap<String, Expr>,
    /// More instances for a struct field: the setter is called once more for each.
    extras: BTreeMap<String, Vec<Expr>>,
    consumed: Vec<usize>,
}

/// The api.json class of the instance `el` when its component is a widget constructor call,
/// whether it finishes with a `Dom` or not. A widget can be the value another widget takes
/// (a toast in a stack of toasts).
fn instance_class(reg: &Registry<'_>, el: &XmlNode) -> Option<String> {
    let (library, name) = component_tag(el.node_type.as_str())?;
    let def = reg.components.map.get(library, name)?;
    match &def.codegen {
        ComponentCodegen::Call(call) => Some(call.class.as_str().to_string()),
        _ => None,
    }
}

/// What a field the children left empty takes: no `Dom` is an empty div, no items an empty list.
fn empty_child_value(f: &ComponentDataField) -> Option<Expr> {
    match &f.field_type {
        ComponentFieldType::StyledDom => Some(dom_call("create_div", Vec::new())),
        ComponentFieldType::VecType(item) => match item.as_ref() {
            ComponentFieldType::StyledDom => Some(Expr::vec("DomVec", "Dom", Vec::new())),
            ComponentFieldType::StructRef(elem) => Some(Expr::vec(
                &format!("{}Vec", elem.as_str()),
                elem.as_str(),
                Vec::new(),
            )),
            _ => None,
        },
        _ => None,
    }
}

/// The value of a data-model field `f` as the instance's text `raw` says,
/// typed by the field (a `Call` codegen passes typed arguments).
fn typed_value(lower: &Lower<'_, '_>, f: &ComponentDataField, raw: &str) -> Expr {
    let r = raw.trim();
    match &f.field_type {
        ComponentFieldType::String => lower.text(raw),
        ComponentFieldType::Bool => r.parse::<bool>().map_or_else(|_| default_value(f), Expr::Bool),
        ComponentFieldType::I32 => r
            .parse::<i32>()
            .map_or_else(|_| default_value(f), |n| Expr::int(i128::from(n), Prim::I32)),
        ComponentFieldType::I64 => r
            .parse::<i64>()
            .map_or_else(|_| default_value(f), |n| Expr::int(i128::from(n), Prim::I64)),
        ComponentFieldType::U32 => r
            .parse::<u32>()
            .map_or_else(|_| default_value(f), |n| Expr::int(i128::from(n), Prim::U32)),
        ComponentFieldType::U64 => r
            .parse::<u64>()
            .map_or_else(|_| default_value(f), |n| Expr::int(i128::from(n), Prim::U64)),
        ComponentFieldType::Usize => r.parse::<u64>().map_or_else(
            |_| default_value(f),
            |n| Expr::int(i128::from(n), Prim::Usize),
        ),
        ComponentFieldType::F32 => r.parse::<f32>().map_or_else(|_| default_value(f), Expr::f32),
        ComponentFieldType::F64 => r.parse::<f64>().map_or_else(|_| default_value(f), Expr::f64),
        ComponentFieldType::ColorU => Expr::call("ColorU", "from_str", vec![Expr::str(r)]),
        ComponentFieldType::EnumRef(name) => enum_value(name.as_str(), r),
        ComponentFieldType::OptionType(inner) if matches!(inner.as_ref(), ComponentFieldType::String) => {
            option_text(Some(lower.text(raw)))
        }
        ComponentFieldType::VecType(item) if matches!(item.as_ref(), ComponentFieldType::String) => {
            text_list(raw)
        }
        ComponentFieldType::VecType(item) if matches!(item.as_ref(), ComponentFieldType::F32) => {
            number_list(raw)
        }
        other => Expr::unsupported(&format!(
            "a {other} value for `{}` (only text, bool, number, enum and text list fields are \
             passed)",
            f.name.as_str()
        )),
    }
}

/// An `OptionString`: `Some(text)`, or `None` when there is no text.
fn option_text(text: Option<Expr>) -> Expr {
    match text {
        Some(text) => Expr::variant("OptionString", EnumShape::Tagged, "Some", vec![text]),
        None => Expr::unit("OptionString", EnumShape::Tagged, "None"),
    }
}

/// A variant of an enum without payload, by its api.json type name.
fn enum_value(ty: &str, variant: &str) -> Expr {
    Expr::unit(ty, EnumShape::CLike, variant)
}

/// The items of a text list field: `a|b|c`, each item trimmed, empty items dropped.
fn text_list(raw: &str) -> Expr {
    let items = raw
        .split('|')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(Expr::str)
        .collect();
    Expr::vec("StringVec", "String", items)
}

/// The items of a number list field: `0.1|0.5|0.3`; an item that is no number is dropped.
fn number_list(raw: &str) -> Expr {
    let items = raw
        .split('|')
        .filter_map(|s| s.trim().parse::<f32>().ok())
        .map(Expr::f32)
        .collect();
    Expr::vec("F32Vec", "f32", items)
}

/// A field's default as a typed value.
fn default_value(f: &ComponentDataField) -> Expr {
    if let OptionComponentDefaultValue::Some(ComponentDefaultValue::String(s)) = &f.default_value {
        match &f.field_type {
            ComponentFieldType::EnumRef(name) => return enum_value(name.as_str(), s.as_str().trim()),
            ComponentFieldType::OptionType(inner)
                if matches!(inner.as_ref(), ComponentFieldType::String) =>
            {
                return option_text(Some(Expr::str(s.as_str())));
            }
            ComponentFieldType::VecType(item)
                if matches!(item.as_ref(), ComponentFieldType::String) =>
            {
                return text_list(s.as_str());
            }
            ComponentFieldType::VecType(item)
                if matches!(item.as_ref(), ComponentFieldType::F32) =>
            {
                return number_list(s.as_str());
            }
            _ => {}
        }
    }
    match &f.default_value {
        OptionComponentDefaultValue::Some(ComponentDefaultValue::String(s)) => Expr::str(s.as_str()),
        OptionComponentDefaultValue::Some(ComponentDefaultValue::Bool(b)) => Expr::Bool(*b),
        OptionComponentDefaultValue::Some(ComponentDefaultValue::I32(n)) => {
            Expr::int(i128::from(*n), Prim::I32)
        }
        OptionComponentDefaultValue::Some(ComponentDefaultValue::I64(n)) => {
            Expr::int(i128::from(*n), Prim::I64)
        }
        OptionComponentDefaultValue::Some(ComponentDefaultValue::U32(n)) => {
            Expr::int(i128::from(*n), Prim::U32)
        }
        OptionComponentDefaultValue::Some(ComponentDefaultValue::U64(n)) => {
            Expr::int(i128::from(*n), Prim::U64)
        }
        OptionComponentDefaultValue::Some(ComponentDefaultValue::Usize(n)) => {
            Expr::int(i128::try_from(*n).unwrap_or_default(), Prim::Usize)
        }
        OptionComponentDefaultValue::Some(ComponentDefaultValue::F32(n)) => Expr::f32(*n),
        OptionComponentDefaultValue::Some(ComponentDefaultValue::F64(n)) => Expr::f64(*n),
        _ => match &f.field_type {
            ComponentFieldType::String => Expr::str(""),
            ComponentFieldType::Bool => Expr::Bool(false),
            ComponentFieldType::OptionType(inner)
                if matches!(inner.as_ref(), ComponentFieldType::String) =>
            {
                option_text(None)
            }
            _ => Expr::unsupported(&format!("`{}` has no default value", f.name.as_str())),
        },
    }
}

// Strings

/// Text or attribute value: [`Expr::Str`], [`Expr::Param`], or [`Expr::Concat`]
/// (placeholders apply only in templates).
fn text_expr(raw: &str, params: Option<&[FragmentParam]>) -> Expr {
    params.map_or_else(|| Expr::str(raw), |params| split_template(raw, params))
}

/// `{name}` -> parameter, `{{` / `}}` -> literal brace, everything else
/// literal (the builder's `substitute` rules).
fn split_template(raw: &str, params: &[FragmentParam]) -> Expr {
    let mut parts: Vec<Expr> = Vec::new();
    let mut lit = String::new();
    let mut rest = raw;
    while let Some(pos) = rest.find(['{', '}']) {
        lit.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        if let Some(after) = tail.strip_prefix("{{") {
            lit.push('{');
            rest = after;
            continue;
        }
        if let Some(after) = tail.strip_prefix("}}") {
            lit.push('}');
            rest = after;
            continue;
        }
        if tail.starts_with('{') {
            if let Some(end) = tail.find('}') {
                let name = &tail[1..end];
                if params.iter().any(|p| p.name == name) {
                    if !lit.is_empty() {
                        parts.push(Expr::str(&core::mem::take(&mut lit)));
                    }
                    parts.push(Expr::param(name));
                    rest = &tail[end + 1..];
                    continue;
                }
            }
        }
        lit.push_str(&tail[..1]);
        rest = &tail[1..];
    }
    lit.push_str(rest);
    if !lit.is_empty() || parts.is_empty() {
        parts.push(Expr::str(&lit));
    }
    Expr::concat(parts)
}

/// `true` if the expression is only whitespace text.
fn is_blank(e: &Expr) -> bool {
    match e {
        Expr::Str(s) => s.trim().is_empty(),
        Expr::Concat(parts) => parts.iter().all(is_blank),
        _ => false,
    }
}

// Lowering

/// Elements that are document plumbing, not content.
static SKIPPED_TAGS: &[&str] = &[
    "style", "script", "head", "title", "meta", "link", "base", "template",
];

fn dom_call(method: &str, args: Vec<Expr>) -> Expr {
    Expr::call("Dom", method, args)
}

fn with(recv: Expr, method: &str, args: Vec<Expr>) -> Expr {
    Expr::method(recv, "Dom", method, args)
}

fn text_node(text: Expr) -> Expr {
    dom_call("create_text_do_not_use_without_block_level_wrapper", vec![text])
}

struct Lower<'a, 'r> {
    css: &'a Css,
    params: Option<&'a [FragmentParam]>,
    /// `Some`: tags `<library:name>` are component instances.
    reg: Option<&'a Registry<'r>>,
    /// Notes for the item's doc (a missing component, a cut recursion).
    notes: &'a RefCell<Vec<String>>,
}

fn lower_roots(
    root_nodes: &[XmlNodeChild],
    css: &Css,
    params: Option<&[FragmentParam]>,
    reg: Option<&Registry<'_>>,
    notes: &RefCell<Vec<String>>,
) -> Expr {
    let lower = Lower {
        css,
        params,
        reg,
        notes,
    };
    // The fragment sits where it would in a page: inside `<body>`, so a rule
    // like `body .card` or `.card > p` matches the way it does when mounted.
    let base = CssMatcher {
        path: vec![CssPathSelector::Type(NodeTypeTag::Body)],
        indices_in_parent: vec![0],
        children_length: vec![1],
    };
    if let Some(root) = single_element_root(root_nodes, reg.is_some()) {
        if let Some(e) = lower.element(root, child_matcher(&base, 0, 1), 0, false) {
            return e;
        }
    }
    // Wrap multiple roots, a text root, or an empty root list in a single `div`.
    let visible: Vec<&XmlNodeChild> = root_nodes.iter().collect();
    lower
        .children(&visible, &base, 0, false)
        .into_iter()
        .fold(dom_call("create_div", Vec::new()), |acc, c| {
            with(acc, "with_child", vec![c])
        })
}

/// The only element among `roots` when there is exactly one and no
/// non-blank text beside it. `instances`: a component instance
/// (`<library:name>`) counts as an element.
fn single_element_root(roots: &[XmlNodeChild], instances: bool) -> Option<&XmlNode> {
    let mut found = None;
    for c in roots {
        match c {
            XmlNodeChild::Element(n) => {
                let raw = n.node_type.as_str();
                let tag = normalize_casing(raw);
                let is_instance = instances && component_tag(raw).is_some();
                if !is_instance
                    && (SKIPPED_TAGS.contains(&tag.as_str()) || element_draws_nothing(raw, &tag))
                {
                    continue;
                }
                if found.is_some() {
                    return None;
                }
                found = Some(n);
            }
            XmlNodeChild::Text(t) => {
                if !t.as_str().trim().is_empty() {
                    return None;
                }
            }
        }
    }
    found
}

fn child_matcher(parent: &CssMatcher, idx: usize, len: usize) -> CssMatcher {
    let mut m = parent.clone();
    m.path.push(CssPathSelector::Children);
    m.indices_in_parent.push(idx);
    m.children_length.push(len);
    m
}

fn split_words(v: Option<&AzString>) -> Vec<String> {
    v.map_or_default(|s| s.as_str().split_whitespace().map(ToString::to_string).collect())
}

/// The children of `node` the fields of its component did not take: the text is left out when
/// the component used it.
fn children_left<'a>(
    node: &'a XmlNode,
    consumed: &[usize],
    text_used: bool,
) -> Vec<&'a XmlNodeChild> {
    node.children
        .as_ref()
        .iter()
        .enumerate()
        .filter(|(i, c)| {
            !consumed.contains(i) && (!text_used || !matches!(c, XmlNodeChild::Text(_)))
        })
        .map(|(_, c)| c)
        .collect()
}

impl Lower<'_, '_> {
    fn text(&self, raw: &str) -> Expr {
        text_expr(raw, self.params)
    }

    fn note(&self, note: String) {
        let mut notes = self.notes.borrow_mut();
        if !notes.contains(&note) {
            notes.push(note);
        }
    }

    /// The constructor call of an element.
    fn ctor(&self, tag: &str, analysed: &NodeCtor) -> Expr {
        match analysed {
            NodeCtor::Plain => {
                let dbg = format!("{:?}", tag_to_node_type(tag));
                let t = safe_container_tag(&dbg);
                dom_call(&format!("create_{}", t.to_lowercase()), Vec::new())
            }
            NodeCtor::Semantic { suffix, args, .. } => {
                if suffix == "ANoA11y" {
                    // `create_a(href, text, label(text))`: see the module docs.
                    let href = match args.first() {
                        Some(CtorArg::Str(s)) => self.text(s),
                        _ => Expr::str(""),
                    };
                    let text = match args.get(1) {
                        Some(CtorArg::OptSome(s)) => self.text(s),
                        _ => href.clone(),
                    };
                    let label = Expr::call("SmallAriaInfo", "label", vec![text.clone()]);
                    return dom_call("create_a", vec![href, text, label]);
                }
                let args = args
                    .iter()
                    .map(|a| match a {
                        // `OptSome`: only `ANoA11y` takes an OptionString (handled above).
                        CtorArg::Str(s) | CtorArg::OptSome(s) => self.text(s),
                        CtorArg::Aria(s) => {
                            Expr::call("SmallAriaInfo", "label", vec![self.text(s)])
                        }
                        CtorArg::Float(f) => Expr::f32(*f),
                        CtorArg::OptNone => Expr::str(""),
                    })
                    .collect();
                dom_call(&format!("create_{}", camel_to_snake(suffix)), args)
            }
        }
    }

    /// An element, or a component instance (with components).
    fn element(
        &self,
        node: &XmlNode,
        matcher: CssMatcher,
        depth: usize,
        in_pre: bool,
    ) -> Option<Expr> {
        let raw_tag = node.node_type.as_str();
        if let Some(reg) = self.reg {
            if let Some((library, name)) = component_tag(raw_tag) {
                return Some(self.instance(reg, library, name, node, matcher, depth, in_pre));
            }
        }
        self.html_element(node, raw_tag, &normalize_casing(raw_tag), matcher, depth, in_pre)
    }

    /// An HTML element `tag` (`raw_tag` as written: it decides whether the
    /// element draws at all).
    fn html_element(
        &self,
        node: &XmlNode,
        raw_tag: &str,
        tag: &str,
        mut matcher: CssMatcher,
        depth: usize,
        in_pre: bool,
    ) -> Option<Expr> {
        if SKIPPED_TAGS.contains(&tag) || element_draws_nothing(raw_tag, tag) {
            return None;
        }

        let analysed = analyze_node_ctor(tag, node);
        let (consumes_text, skip_caption) = match &analysed {
            NodeCtor::Plain => (false, false),
            NodeCtor::Semantic {
                consumes_text,
                skip_caption,
                ..
            } => (*consumes_text, *skip_caption),
        };
        let mut e = self.ctor(tag, &analysed);

        // What the attributes set, from the table the loaders use; the ones
        // the constructor took are not set twice.
        let taken = ctor_attributes(tag, &analysed);
        let settings = attributes::ordered(node.attributes.as_slice().iter().filter_map(|p| {
            let name = p.key.as_str().trim().to_ascii_lowercase();
            if taken.contains(&name.as_str()) {
                return None;
            }
            attributes::setting_of(tag, &name, p.value.as_str())
        }));
        let mut ids: Vec<String> = Vec::new();
        let mut classes: Vec<String> = Vec::new();
        let mut direction = None;
        let mut style: Option<String> = None;
        let mut calls: Vec<(&'static str, Expr)> = Vec::new();
        for setting in settings {
            match setting {
                NodeSetting::Ids(v) => ids.extend(v.iter().map(|x| x.as_str().to_string())),
                NodeSetting::Classes(v) => {
                    classes.extend(v.iter().map(|x| x.as_str().to_string()));
                }
                NodeSetting::Direction(d) => direction = Some(d),
                NodeSetting::Style(v) => style = Some(v.as_str().to_string()),
                NodeSetting::TabIndex(t) => calls.push(("with_tab_index", tab_index_expr(t))),
                NodeSetting::Editable => calls.push(("with_contenteditable", Expr::Bool(true))),
                NodeSetting::Attribute(a) => calls.push(("with_attribute", attribute_expr(&a))),
                NodeSetting::NotExported(why) => self.note(format!("<{tag}> {}", why.as_str())),
            }
        }
        matcher
            .path
            .push(CssPathSelector::Type(tag_to_node_type_tag(tag)));
        matcher
            .path
            .extend(ids.iter().map(|i| CssPathSelector::Id(i.clone().into())));
        matcher
            .path
            .extend(classes.iter().map(|c| CssPathSelector::Class(c.clone().into())));

        let css = inline_css(
            &get_css_blocks(self.css, &matcher),
            direction,
            style.as_deref(),
        );
        if !css.is_empty() {
            e = with(e, "with_css", vec![Expr::str(&css)]);
        }
        for id in &ids {
            e = with(e, "with_id", vec![Expr::str(id)]);
        }
        for class in &classes {
            e = with(e, "with_class", vec![Expr::str(class)]);
        }
        for (method, arg) in calls {
            e = with(e, method, vec![arg]);
        }

        if depth < MAX_XML_NESTING_DEPTH {
            let in_pre = in_pre || tag == "pre";
            let kids = node.children.as_ref();
            let mut caption_skipped = false;
            let visible: Vec<&XmlNodeChild> = kids
                .iter()
                .filter(|c| match c {
                    XmlNodeChild::Text(_) => !consumes_text,
                    XmlNodeChild::Element(el) => {
                        if skip_caption
                            && !caption_skipped
                            && el.node_type.as_str().eq_ignore_ascii_case("caption")
                        {
                            caption_skipped = true;
                            false
                        } else {
                            true
                        }
                    }
                })
                .collect();
            for c in self.children(&visible, &matcher, depth + 1, in_pre) {
                e = with(e, "with_child", vec![c]);
            }
        }
        Some(e)
    }

    /// A component instance `<library:name ..>`: see "Component boundaries".
    #[allow(clippy::too_many_arguments)]
    fn instance(
        &self,
        reg: &Registry<'_>,
        library: &str,
        name: &str,
        node: &XmlNode,
        mut matcher: CssMatcher,
        depth: usize,
        in_pre: bool,
    ) -> Expr {
        let key = format!("{library}:{name}");
        let Some(def) = reg.components.map.get(library, name) else {
            self.note(format!("missing component `{key}`: an empty div stands for it"));
            return dom_call("create_div", Vec::new());
        };
        let text = node_direct_text(node);
        // The children of the instance a widget takes into its fields (a slot, the items of a
        // list): they are not appended to the Dom as children.
        let mut consumed: Vec<usize> = Vec::new();
        let (mut e, text_used) = match &def.codegen {
            ComponentCodegen::Element => {
                return self
                    .html_element(node, name, &normalize_casing(name), matcher, depth, in_pre)
                    .unwrap_or_else(|| dom_call("create_div", Vec::new()));
            }
            ComponentCodegen::Call(call) => {
                let (e, text_used, taken) =
                    self.widget(reg, call, def, node, &text, &matcher, depth, in_pre);
                consumed = taken;
                (e, text_used)
            }
            ComponentCodegen::RenderFunction => {
                let Some(d) = reg.define(def) else {
                    self.note(format!(
                        "cut a recursive use of `{key}`: an empty div stands for it"
                    ));
                    return dom_call("create_div", Vec::new());
                };
                let mut text_used = false;
                let args = d
                    .params
                    .iter()
                    .map(|p| {
                        match node.attributes.get_key(&p.name) {
                            Some(v) => self.text(v.as_str()),
                            None if p.name == "text" && !text.is_empty() => {
                                text_used = true;
                                self.text(&text)
                            }
                            None => Expr::str(&p.default),
                        }
                    })
                    .collect();
                (
                    Expr::ItemCall {
                        item: d.item,
                        params: d.params.iter().map(|p| Ident::from_text(&p.name)).collect(),
                        args,
                    },
                    text_used,
                )
            }
        };

        // `class` / `id` / `style` that are not fields style the returned
        // Dom (the builder passes them through to the component's root).
        let is_field = |k: &str| def.data_model.get_field(k).is_some();
        let ids = if is_field("id") {
            Vec::new()
        } else {
            split_words(node.attributes.get_key("id"))
        };
        let classes = if is_field("class") {
            Vec::new()
        } else {
            split_words(node.attributes.get_key("class"))
        };
        matcher
            .path
            .push(CssPathSelector::Type(tag_to_node_type_tag(&normalize_casing(name))));
        matcher
            .path
            .extend(ids.iter().map(|i| CssPathSelector::Id(i.clone().into())));
        matcher
            .path
            .extend(classes.iter().map(|c| CssPathSelector::Class(c.clone().into())));
        let style = if is_field("style") {
            None
        } else {
            node.attributes.get_key("style").map(AzString::as_str)
        };
        let css = inline_css(&get_css_blocks(self.css, &matcher), None, style);
        if !css.is_empty() {
            e = with(e, "with_css", vec![Expr::str(&css)]);
        }
        for id in &ids {
            e = with(e, "with_id", vec![Expr::str(id)]);
        }
        for class in &classes {
            e = with(e, "with_class", vec![Expr::str(class)]);
        }

        // The instance's children are appended to what the component builds.
        if depth < MAX_XML_NESTING_DEPTH {
            let kids = children_left(node, &consumed, text_used);
            for c in self.children(&kids, &matcher, depth + 1, in_pre) {
                e = with(e, "with_child", vec![c]);
            }
        }
        e
    }

    /// Emits a widget constructor call (`ComponentCodegen::Call`) with typed arguments,
    /// field setters, and the finishing method.
    ///
    /// Besides the attributes, the children of the instance fill the fields that are not text:
    /// a `Dom` field takes `<slot name="field">..</slot>` (or all the other children when it is
    /// the only one), a list field takes the instances of its item widget, a struct field takes
    /// the instance of that struct. Returns the expression, whether the text of the instance was
    /// used, and the indices of the children the fields took.
    #[allow(clippy::too_many_arguments)]
    fn widget(
        &self,
        reg: &Registry<'_>,
        call: &ComponentCallCodegen,
        def: &ComponentDef,
        node: &XmlNode,
        text: &str,
        matcher: &CssMatcher,
        depth: usize,
        in_pre: bool,
    ) -> (Expr, bool, Vec<usize>) {
        let class = call.class.as_str();
        let mut text_used = false;
        let taken = self.child_values(reg, def, node, matcher, depth, in_pre);
        let mut value = |field: &str| -> Expr {
            if let Some(e) = taken.exprs.get(field) {
                return e.clone();
            }
            let raw = match node.attributes.get_key(field) {
                Some(v) => Some(v.as_str().to_string()),
                None if field == "text" && !text.is_empty() => {
                    text_used = true;
                    Some(text.to_string())
                }
                None => None,
            };
            match (def.data_model.get_field(field), raw) {
                (Some(f), Some(r)) => typed_value(self, f, &r),
                (Some(f), None) => empty_child_value(f).unwrap_or_else(|| default_value(f)),
                (None, Some(r)) => self.text(&r),
                (None, None) => Expr::str(""),
            }
        };
        let args: Vec<Expr> = call.args.as_ref().iter().map(|a| value(a.as_str())).collect();
        let mut e = Expr::call(class, call.constructor.as_str(), args);
        for setter in call.setters.as_ref() {
            let field = setter.key.as_str();
            if node.attributes.get_key(field).is_some() || taken.exprs.contains_key(field) {
                e = Expr::method(e, class, setter.value.as_str(), vec![value(field)]);
                for more in taken.extras.get(field).into_iter().flatten() {
                    e = Expr::method(e, class, setter.value.as_str(), vec![more.clone()]);
                }
            }
        }
        if !call.finish.as_str().is_empty() {
            e = Expr::method(e, class, call.finish.as_str(), Vec::new());
        }
        (e, text_used, taken.consumed)
    }

    /// The fields of `def` that take instances of other widgets: the items of a list field, the
    /// value of a struct field. A `<slot name="field">` holds them when two fields take the same
    /// kind of instance; otherwise they are direct children.
    #[allow(clippy::too_many_arguments)]
    fn instance_fields(
        &self,
        reg: &Registry<'_>,
        def: &ComponentDef,
        children: &[XmlNodeChild],
        matcher: &CssMatcher,
        depth: usize,
        in_pre: bool,
        out: &mut ChildValues,
    ) {
        let fields = def.data_model.fields.as_ref();
        for (field_index, f) in fields.iter().enumerate() {
            let (class, many) = match &f.field_type {
                ComponentFieldType::VecType(item) => match item.as_ref() {
                    ComponentFieldType::StructRef(elem) => (elem.as_str(), true),
                    _ => continue,
                },
                ComponentFieldType::StructRef(class) => (class.as_str(), false),
                _ => continue,
            };
            // A later field of the same kind (a root, then its children) leaves the instances
            // after the first one to that field.
            let leaves_rest = !many
                && fields[field_index + 1..].iter().any(|g| {
                    matches!(&g.field_type, ComponentFieldType::StructRef(c) if c.as_str() == class)
                });
            let slot = children.iter().enumerate().find_map(|(i, c)| match c {
                XmlNodeChild::Element(el)
                    if el.node_type.as_str() == "slot"
                        && el.attributes.get_key("name").map(AzString::as_str)
                            == Some(f.name.as_str())
                        && !out.consumed.contains(&i) =>
                {
                    Some((i, el))
                }
                _ => None,
            });
            let (scope, base): (&[XmlNodeChild], Option<usize>) = match slot {
                Some((i, el)) => (el.children.as_ref(), Some(i)),
                None => (children, None),
            };
            let mut items = Vec::new();
            let mut used = Vec::new();
            for (i, c) in scope.iter().enumerate() {
                let XmlNodeChild::Element(el) = c else {
                    continue;
                };
                // A direct child may already belong to another field.
                if base.is_none() && out.consumed.contains(&i) {
                    continue;
                }
                if instance_class(reg, el).as_deref() == Some(class) {
                    items.push(self.value_instance(reg, el, matcher, depth + 1, in_pre));
                    used.push(i);
                }
            }
            if items.is_empty() {
                continue;
            }
            if leaves_rest && base.is_none() {
                items.truncate(1);
                used.truncate(1);
            }
            match base {
                Some(slot_index) => out.consumed.push(slot_index),
                None => out.consumed.extend(used),
            }
            let expr = if many {
                Expr::vec(&format!("{class}Vec"), class, items)
            } else {
                let first = items.remove(0);
                if !items.is_empty() {
                    out.extras.insert(f.name.as_str().to_string(), items);
                }
                first
            };
            out.exprs.insert(f.name.as_str().to_string(), expr);
        }
    }

    /// The fields of widget `def` the children of `node` fill: see [`Self::widget`].
    fn child_values(
        &self,
        reg: &Registry<'_>,
        def: &ComponentDef,
        node: &XmlNode,
        matcher: &CssMatcher,
        depth: usize,
        in_pre: bool,
    ) -> ChildValues {
        let mut out = ChildValues::default();
        if depth >= MAX_XML_NESTING_DEPTH {
            return out;
        }
        let children = node.children.as_ref();
        let fields = def.data_model.fields.as_ref();
        // Instances of other widgets: the items of a list field, the value of a struct field.
        self.instance_fields(reg, def, children, matcher, depth, in_pre, &mut out);
        // The `Dom` fields (slots).
        let slots: Vec<&ComponentDataField> = fields
            .iter()
            .filter(|f| matches!(f.field_type, ComponentFieldType::StyledDom))
            .collect();
        for f in &slots {
            for (i, c) in children.iter().enumerate() {
                let XmlNodeChild::Element(el) = c else {
                    continue;
                };
                if el.node_type.as_str() == "slot"
                    && el.attributes.get_key("name").map(AzString::as_str) == Some(f.name.as_str())
                    && !out.consumed.contains(&i)
                {
                    let content: Vec<&XmlNodeChild> = el.children.as_ref().iter().collect();
                    out.exprs.insert(
                        f.name.as_str().to_string(),
                        self.slot_dom(&content, matcher, depth, in_pre),
                    );
                    out.consumed.push(i);
                    break;
                }
            }
        }
        // A list of `Dom`: one item per child that is left, the only such field.
        let dom_lists: Vec<&ComponentDataField> = fields
            .iter()
            .filter(|f| match &f.field_type {
                ComponentFieldType::VecType(item) => {
                    matches!(item.as_ref(), ComponentFieldType::StyledDom)
                }
                _ => false,
            })
            .collect();
        if let [list] = dom_lists.as_slice() {
            let rest: Vec<(usize, &XmlNodeChild)> = children
                .iter()
                .enumerate()
                .filter(|(i, c)| {
                    !out.consumed.contains(i) && matches!(c, XmlNodeChild::Element(_))
                })
                .collect();
            let items: Vec<Expr> = rest
                .iter()
                .filter_map(|(_, c)| self.children(&[*c], matcher, depth + 1, in_pre).pop())
                .collect();
            if !items.is_empty() {
                out.exprs.insert(
                    list.name.as_str().to_string(),
                    Expr::vec("DomVec", "Dom", items),
                );
                out.consumed.extend(rest.iter().map(|(i, _)| *i));
            }
        }
        // The only `Dom` field takes what the others left.
        if let [only] = slots.as_slice() {
            if !out.exprs.contains_key(only.name.as_str()) {
                let rest: Vec<(usize, &XmlNodeChild)> = children
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !out.consumed.contains(i))
                    .collect();
                if rest.iter().any(|(_, c)| matches!(c, XmlNodeChild::Element(_))) {
                    let content: Vec<&XmlNodeChild> = rest.iter().map(|(_, c)| *c).collect();
                    out.exprs.insert(
                        only.name.as_str().to_string(),
                        self.slot_dom(&content, matcher, depth, in_pre),
                    );
                    out.consumed.extend(rest.iter().map(|(i, _)| *i));
                }
            }
        }
        out
    }

    /// The `Dom` of the children of a slot: nothing is an empty div, one child is itself, more
    /// are the children of a div.
    fn slot_dom(
        &self,
        content: &[&XmlNodeChild],
        matcher: &CssMatcher,
        depth: usize,
        in_pre: bool,
    ) -> Expr {
        let mut kids = self.children(content, matcher, depth + 1, in_pre);
        match kids.len() {
            0 => dom_call("create_div", Vec::new()),
            1 => kids.remove(0),
            _ => kids
                .into_iter()
                .fold(dom_call("create_div", Vec::new()), |acc, c| {
                    with(acc, "with_child", vec![c])
                }),
        }
    }

    /// The value an instance of a widget without a `Dom` (an item of a list) builds.
    fn value_instance(
        &self,
        reg: &Registry<'_>,
        el: &XmlNode,
        matcher: &CssMatcher,
        depth: usize,
        in_pre: bool,
    ) -> Expr {
        let Some((library, name)) = component_tag(el.node_type.as_str()) else {
            return Expr::unsupported("an item that is no component instance");
        };
        let Some(def) = reg.components.map.get(library, name) else {
            return Expr::unsupported(&format!("the missing component `{library}:{name}`"));
        };
        let ComponentCodegen::Call(call) = &def.codegen else {
            return Expr::unsupported(&format!("`{library}:{name}` is no widget"));
        };
        let text = node_direct_text(el);
        // A widget used as a value stops at its constructor and its setters: no `dom()`.
        let mut value_call = call.clone();
        value_call.finish = AzString::from("");
        self.widget(reg, &value_call, def, el, &text, matcher, depth, in_pre)
            .0
    }

    /// `kids`: the children to emit. Structural selectors (`:first-child`,
    /// `:nth-child`) count elements, as in CSS, so the matcher indexes the
    /// element children only.
    fn children(
        &self,
        kids: &[&XmlNodeChild],
        parent: &CssMatcher,
        depth: usize,
        in_pre: bool,
    ) -> Vec<Expr> {
        let last = kids.len().saturating_sub(1);
        let elements = kids
            .iter()
            .filter(|c| matches!(c, XmlNodeChild::Element(_)))
            .count();
        let mut element_idx = 0;
        let mut out = Vec::new();
        for (i, c) in kids.iter().enumerate() {
            match c {
                XmlNodeChild::Element(el) => {
                    let m = child_matcher(parent, element_idx, elements);
                    element_idx += 1;
                    if let Some(x) = self.element(el, m, depth, in_pre) {
                        out.push(x);
                    }
                }
                XmlNodeChild::Text(t) => {
                    let mut s = if in_pre {
                        t.as_str().to_string()
                    } else {
                        collapse_whitespace(t.as_str())
                    };
                    if !in_pre {
                        if i == 0 {
                            s = s.trim_start().to_string();
                        }
                        if i == last {
                            s = s.trim_end().to_string();
                        }
                    }
                    let text = self.text(&s);
                    if !is_blank(&text) {
                        out.push(text_node(text));
                    }
                }
            }
        }
        out
    }
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !in_ws {
                out.push(' ');
            }
            in_ws = true;
        } else {
            out.push(ch);
            in_ws = false;
        }
    }
    out
}

// Shared decisions: CSS matching and element constructors

#[derive(Debug, Clone)]
pub struct CssMatcher {
    path: Vec<CssPathSelector>,
    indices_in_parent: Vec<usize>,
    children_length: Vec<usize>,
}

impl CssMatcher {
    fn matches(&self, path: &CssPath) -> bool {
        use azul_css::css::CssPathSelector::*;

        use crate::style::{CssGroupIterator, CssGroupSplitReason};

        if self.path.is_empty() {
            return false;
        }
        if path.selectors.as_ref().is_empty() {
            return false;
        }

        // self_matcher is only ever going to contain "Children" selectors, never "DirectChildren"
        let mut path_groups = CssGroupIterator::new(path.selectors.as_ref()).collect::<Vec<_>>();
        path_groups.reverse();

        if path_groups.is_empty() {
            return false;
        }
        let mut self_groups = CssGroupIterator::new(self.path.as_ref()).collect::<Vec<_>>();
        self_groups.reverse();
        if self_groups.is_empty() {
            return false;
        }

        if self.indices_in_parent.len() != self_groups.len() {
            return false;
        }
        if self.children_length.len() != self_groups.len() {
            return false;
        }

        // self_groups = [ // HTML
        //     "body",
        //     "div.__azul_native-ribbon-container"
        //     "div.__azul_native-ribbon-tabs"
        //     "p.home"
        // ]
        //
        // path_groups = [ // CSS
        //     ".__azul_native-ribbon-tabs"
        //     "div.after-tabs"
        // ]

        // get the first path group and see if it matches anywhere in the self group
        let mut cur_selfgroup_scan = 0;
        let mut cur_pathgroup_scan = 0;
        let mut valid = false;
        let mut path_group = path_groups[cur_pathgroup_scan];

        while cur_selfgroup_scan < self_groups.len() {
            let mut advance = None;

            // scan all remaining path groups
            for (id, cg) in self_groups[cur_selfgroup_scan..].iter().enumerate() {
                let gm = group_matches(
                    path_group.0,
                    self_groups[cur_selfgroup_scan + id].0,
                    self.indices_in_parent[cur_selfgroup_scan + id],
                    self.children_length[cur_selfgroup_scan + id],
                );

                if gm {
                    // ok: ".__azul_native-ribbon-tabs" was found within self_groups
                    // advance the self_groups by n
                    advance = Some(id);
                    break;
                }
            }

            match advance {
                Some(n) => {
                    // group was found in remaining items
                    // advance cur_pathgroup_scan by 1 and cur_selfgroup_scan by n
                    if cur_pathgroup_scan == path_groups.len() - 1 {
                        // last path group
                        return cur_selfgroup_scan + n == self_groups.len() - 1;
                    }
                    cur_pathgroup_scan += 1;
                    cur_selfgroup_scan += n;
                    path_group = path_groups[cur_pathgroup_scan];
                }
                None => return false, // group was not found in remaining items
            }
        }

        // only return true if all path_groups matched
        cur_pathgroup_scan == path_groups.len() - 1
    }
}

// does p.home match div.after-tabs?
// a: div.after-tabs
fn group_matches(
    a: &[CssPathSelector],
    b: &[CssPathSelector],
    idx_in_parent: usize,
    parent_children: usize,
) -> bool {
    use azul_css::css::{
        CssNthChildSelector, CssPathPseudoSelector,
        CssPathSelector::{Class, Global, Id, PseudoSelector, Type},
    };

    for selector in a {
        match selector {
            // always matches
            Global
            | PseudoSelector(
                CssPathPseudoSelector::Hover
                | CssPathPseudoSelector::Active
                | CssPathPseudoSelector::Focus
                | CssPathPseudoSelector::FocusVisible
                | CssPathPseudoSelector::SeatFocus,
            ) => {}

            Type(tag) => {
                if !b.iter().any(|t| *t == Type(*tag)) {
                    return false;
                }
            }
            Class(class) => {
                if !b.iter().any(|t| *t == Class(class.clone())) {
                    return false;
                }
            }
            Id(id) => {
                if !b.iter().any(|t| *t == Id(id.clone())) {
                    return false;
                }
            }
            PseudoSelector(CssPathPseudoSelector::First) => {
                if idx_in_parent != 0 {
                    return false;
                }
            }
            PseudoSelector(CssPathPseudoSelector::Last) => {
                if idx_in_parent != parent_children.saturating_sub(1) {
                    return false;
                }
            }
            PseudoSelector(CssPathPseudoSelector::NthChild(CssNthChildSelector::Number(i))) => {
                if idx_in_parent != *i as usize {
                    return false;
                }
            }
            PseudoSelector(CssPathPseudoSelector::NthChild(CssNthChildSelector::Even)) => {
                if !idx_in_parent.is_multiple_of(2) {
                    return false;
                }
            }
            PseudoSelector(CssPathPseudoSelector::NthChild(CssNthChildSelector::Odd)) => {
                if idx_in_parent.is_multiple_of(2) {
                    return false;
                }
            }
            PseudoSelector(CssPathPseudoSelector::NthChild(CssNthChildSelector::Pattern(p))) => {
                if !idx_in_parent
                    .saturating_sub(p.offset as usize)
                    .is_multiple_of(p.pattern_repeat as usize)
                {
                    return false;
                }
            }

            _ => return false, // can't happen
        }
    }

    true
}

struct CssBlock {
    ending: Option<CssPathPseudoSelector>,
    block: CssRuleBlock,
}

/// Serialize the CSS blocks matched for a node into one inline CSS string for
/// `Dom::with_css(...)`. `with_css` parses via `Css::parse_scoped`, which runs
/// the full selector+nesting machinery, so `:hover`/`:active`/`:focus` are
/// emitted as nested pseudo blocks and round-trip faithfully; plain rules are
/// emitted flat as `key: value;` (via `CssProperty::key()` / `value()`).
fn css_blocks_to_inline_string(blocks: &[CssBlock]) -> String {
    fn decls_of(block: &CssBlock) -> Vec<String> {
        block
            .block
            .declarations
            .as_ref()
            .iter()
            .map(|d| match d {
                CssDeclaration::Static(s) => format!("{}: {};", s.key(), s.value()),
                // A `var()` keeps its reference and a definition stays a
                // definition: the cascade resolves them where the exported
                // `with_css` string is loaded. An `env()` keeps its fallback,
                // as it always did.
                CssDeclaration::Dynamic(_) if d.var_reference().is_some() => d.format_css(),
                CssDeclaration::Dynamic(dy) => {
                    format!("{}: {};", dy.default_value.key(), dy.default_value.value())
                }
                CssDeclaration::CustomProperty(_) => d.format_css(),
            })
            .collect()
    }

    let mut normal: Vec<String> = Vec::new();
    let mut pseudo: Vec<String> = Vec::new();
    for block in blocks {
        let pseudo_sel = match block.ending {
            Some(CssPathPseudoSelector::Hover) => Some(":hover"),
            Some(CssPathPseudoSelector::Active) => Some(":active"),
            Some(CssPathPseudoSelector::Focus) => Some(":focus"),
            Some(CssPathPseudoSelector::FocusVisible) => Some(":focus-visible"),
            Some(CssPathPseudoSelector::SeatFocus) => Some(":seat-focus"),
            _ => None,
        };
        match pseudo_sel {
            None => normal.extend(decls_of(block)),
            Some(sel) => pseudo.push(format!("{} {{ {} }}", sel, decls_of(block).join(" "))),
        }
    }

    let mut parts = normal;
    parts.extend(pseudo);
    parts.join(" ")
}

/// Combines matched stylesheet blocks, writing direction (`dir`), and the node's `style`
/// attribute (last, for precedence) into a single-line inline CSS string safe for C/C++/Python string literals.
fn inline_css(
    blocks: &[CssBlock],
    direction: Option<azul_css::props::style::StyleDirection>,
    style: Option<&str>,
) -> String {
    let mut css = css_blocks_to_inline_string(blocks);
    let mut push = |part: &str| {
        if !part.is_empty() {
            if !css.is_empty() {
                css.push(' ');
            }
            css.push_str(part);
        }
    };
    if let Some(d) = direction {
        push(&attributes::direction_css(d));
    }
    if let Some(style) = style {
        push(&style.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    css
}

fn get_css_blocks(css: &Css, matcher: &CssMatcher) -> Vec<CssBlock> {
    let mut blocks = Vec::new();

    for css_block in css.rules.as_ref() {
        if matcher.matches(&css_block.path) {
            let ending = match css_block.path.selectors.as_ref().last() {
                Some(CssPathSelector::PseudoSelector(p)) => Some(p.clone()),
                _ => None,
            };

            blocks.push(CssBlock {
                ending,
                block: css_block.clone(),
            });
        }
    }

    blocks
}

/// Tags with a zero-arg per-tag creator (`create_<tag>()` / `AzDom_create<Tag>()`
/// / `create_node(NodeType::<Tag>)`). Interactive / data elements (Button, Input,
/// Img, Select, Textarea, Label, A, Table, ...) take constructor arguments, so an
/// exported page maps them to a plain `div` container (structure preserved; the
/// user re-wires behavior). Keep these CamelCase to match `NodeTypeTag` debug names.
static SAFE_CONTAINER_TAGS: &[&str] = &[
    // Must match `NodeType` Debug names exactly for string comparison
    // (preserve PascalCase variants like "Blockquote" and "Tbody").
    "Abbr",
    "Acronym",
    "Address",
    "Article",
    "Aside",
    "B",
    "Bdi",
    "Bdo",
    "Big",
    "BlockQuote",
    "Body",
    "Br",
    "Caption",
    "Cite",
    "Code",
    "ColGroup",
    "Dd",
    "Del",
    "Dfn",
    "Dir",
    "Div",
    "Dl",
    "Dt",
    "Em",
    "Embed",
    "FigCaption",
    "Figure",
    "Footer",
    "H1",
    "H2",
    "H3",
    "H4",
    "H5",
    "H6",
    "Head",
    "Header",
    "Hr",
    "Html",
    "I",
    "Ins",
    "Kbd",
    "Li",
    "Link",
    "Main",
    "Map",
    "Mark",
    "Meta",
    "Nav",
    "Object",
    "Ol",
    "P",
    "Pre",
    "Q",
    "Rp",
    "Rt",
    "Rtc",
    "Ruby",
    "S",
    "Samp",
    "Script",
    "Section",
    "Small",
    "Span",
    "Strong",
    "Style",
    "Sub",
    "Sup",
    "Svg",
    "TBody",
    "Td",
    "TFoot",
    "Th",
    "THead",
    "Title",
    "Tr",
    "U",
    "Ul",
    "Var",
    "Wbr",
];

/// The CamelCase tag to actually emit a creator for: the tag itself if it has a
/// zero-arg creator, else `"Div"`.
fn safe_container_tag(tag_dbg: &str) -> &'static str {
    SAFE_CONTAINER_TAGS
        .iter()
        .copied()
        .find(|t| *t == tag_dbg)
        .unwrap_or("Div")
}

// Semantic / accessibility-aware constructor selection
//
// Picks the most specific `Dom::create_*` constructor before falling back to `div`:
// - Tier A: `create_<tag>_with_text(text)` for single-text-child elements
// - Tier B: `create_<tag>(SmallAriaInfo)` / `create_<tag>_no_a11y()` for ARIA/void widgets
// - Tier C: multi-arg widgets (Button, A, Label, Input, Select, Textarea, Table)
// - Tier D: scalar-driven widgets (Progress, Meter, Dialog) via `*_no_a11y`

/// Positional argument of a semantic constructor; string payloads are raw
/// and escaped by target printers.
#[derive(Debug, Clone, PartialEq)]
enum CtorArg {
    /// Plain string literal (`AzString` / `String` / `"..."`).
    Str(String),
    /// `SmallAriaInfo` built from an accessible label.
    Aria(String),
    /// `f32` numeric literal.
    Float(f32),
    /// `OptionString::Some(text)`.
    OptSome(String),
    /// `OptionString::None`.
    OptNone,
}

/// The constructor chosen for an element node.
#[derive(Debug, Clone, PartialEq)]
enum NodeCtor {
    /// Plain container: `create_<tag>()` (or `create_div()`, see
    /// [`safe_container_tag`]).
    Plain,
    /// A specific semantic constructor.
    Semantic {
        /// Canonical CamelCase suffix after `create` / `AzDom_create`
        /// (e.g. `Button`, `ButtonNoA11y`, `PWithText`, `A`, `ANoA11y`).
        suffix: String,
        args: Vec<CtorArg>,
        /// The node's direct text is folded into the ctor; skip text children
        /// in the walk so it isn't emitted twice.
        consumes_text: bool,
        /// The table aria form injects its own `<caption>` child; drop the
        /// first literal `<caption>` element so it isn't duplicated.
        skip_caption: bool,
    },
}

/// Uppercase the first character (`button` -> `Button`, `h1` -> `H1`). HTML tags
/// are single lowercase tokens, so this yields the exact `AzDom_create<Suffix>`
/// spelling.
fn cap_first(tag: &str) -> String {
    let mut c = tag.chars();
    c.next().map_or_else(String::new, |f| {
        f.to_uppercase().collect::<String>() + c.as_str()
    })
}

/// CamelCase -> `snake_case` for C++/Python/Rust method names
/// (`ButtonNoA11y` -> `button_no_a11y`, `PWithText` -> `p_with_text`,
/// `ANoA11y` -> `a_no_a11y`, `H1WithText` -> `h1_with_text`).
fn camel_to_snake(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    for (i, &ch) in chars.iter().enumerate() {
        if ch.is_ascii_uppercase() && i > 0 {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(char::is_ascii_lowercase);
            if prev.is_ascii_lowercase()
                || prev.is_ascii_digit()
                || (prev.is_ascii_uppercase() && next_lower)
            {
                out.push('_');
            }
        }
        out.extend(ch.to_lowercase());
    }
    out
}

/// Joined, trimmed text of a node's direct text children (`"  Go  "` -> `"Go"`).
fn node_direct_text(node: &XmlNode) -> String {
    node.children
        .as_ref()
        .iter()
        .filter_map(|c| match c {
            XmlNodeChild::Text(t) => {
                let t = t.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(t.to_string())
                }
            }
            XmlNodeChild::Element(_) => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Non-empty `aria-label` attribute value, if present.
fn node_aria_label(node: &XmlNode) -> Option<String> {
    node.attributes.get_key("aria-label").and_then(|v| {
        let v = v.as_str().trim();
        if v.is_empty() {
            None
        } else {
            Some(v.to_string())
        }
    })
}

/// Attribute value, or `default` when absent.
fn node_attr_or(node: &XmlNode, key: &str, default: &str) -> String {
    node.attributes
        .get_key(key)
        .map_or_else(|| default.to_string(), |v| v.as_str().to_string())
}

/// Attribute parsed as `f32`, or `default` when absent / unparsable.
fn node_attr_f32(node: &XmlNode, key: &str, default: f32) -> f32 {
    node.attributes
        .get_key(key)
        .and_then(|v| v.as_str().trim().parse::<f32>().ok())
        .unwrap_or(default)
}

/// Text of the node's first `<caption>` element child, if any (non-empty).
fn first_caption_text(node: &XmlNode) -> Option<String> {
    node.children.as_ref().iter().find_map(|c| match c {
        XmlNodeChild::Element(e) if e.node_type.as_str().eq_ignore_ascii_case("caption") => {
            let t = e.get_text_content();
            let t = t.trim();
            if t.is_empty() {
                None
            } else {
                Some(t.to_string())
            }
        }
        _ => None,
    })
}

/// Tags with a single-arg `create_<tag>_with_text(text)` constructor (Tier A).
static WITH_TEXT_TAGS: &[&str] = &[
    "acronym",
    "b",
    "bdi",
    "bdo",
    "big",
    "blockquote",
    "cite",
    "code",
    "del",
    "dfn",
    "em",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "i",
    "ins",
    "kbd",
    "li",
    "mark",
    "p",
    "pre",
    "rp",
    "rt",
    "s",
    "samp",
    "small",
    "span",
    "strong",
    "style",
    "sub",
    "sup",
    "td",
    "th",
    "title",
    "u",
    "var",
];

/// Pick the semantic constructor for `tag` (lowercase HTML tag) + `node`.
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose parser/builder/dispatch (one
                                 // branch per input variant)
fn analyze_node_ctor(tag: &str, node: &XmlNode) -> NodeCtor {
    // Helper for the common "no caption skip" case.
    fn sem(suffix: impl Into<String>, args: Vec<CtorArg>, consumes_text: bool) -> NodeCtor {
        NodeCtor::Semantic {
            suffix: suffix.into(),
            args,
            consumes_text,
            skip_caption: false,
        }
    }

    let aria = node_aria_label(node);
    let has_aria = aria.is_some();
    let label = aria.unwrap_or_default();
    // `has_only_text_children()` is also true for childless nodes; pair it with
    // `has_text` so empty elements stay plain containers.
    let pure_text = node.has_only_text_children();
    let text = node_direct_text(node);
    let has_text = !text.is_empty();
    let cap = cap_first(tag);

    // Tier A — *_with_text (single text child, no element children).
    if WITH_TEXT_TAGS.contains(&tag) {
        if pure_text && has_text {
            return sem(format!("{cap}WithText"), vec![CtorArg::Str(text)], true);
        }
        return NodeCtor::Plain;
    }

    match tag {
        // Tier B — aria-only / void widgets.
        "details" | "form" | "fieldset" | "legend" | "menu" | "output" | "datalist" | "canvas"
        | "audio" | "video" | "area" => {
            if has_aria {
                sem(cap, vec![CtorArg::Aria(label)], false)
            } else {
                sem(format!("{cap}NoA11y"), vec![], false)
            }
        }
        // Summary is Tier B but also has a WithText form for a single text child.
        "summary" => {
            if pure_text && has_text {
                if has_aria {
                    sem(
                        "SummaryWithText",
                        vec![CtorArg::Str(text), CtorArg::Aria(label)],
                        true,
                    )
                } else {
                    sem("SummaryWithTextNoA11y", vec![CtorArg::Str(text)], true)
                }
            } else if has_aria {
                sem("Summary", vec![CtorArg::Aria(label)], false)
            } else {
                sem("SummaryNoA11y", vec![], false)
            }
        }

        // Tier C — multi-arg widgets (args from HTML attributes).
        "button" => {
            if has_aria {
                sem(
                    "Button",
                    vec![CtorArg::Str(text), CtorArg::Aria(label)],
                    true,
                )
            } else {
                sem("ButtonNoA11y", vec![CtorArg::Str(text)], true)
            }
        }
        "a" => {
            let href = node_attr_or(node, "href", "");
            if has_aria {
                sem(
                    "A",
                    vec![CtorArg::Str(href), CtorArg::Str(text), CtorArg::Aria(label)],
                    true,
                )
            } else {
                let lbl = if has_text {
                    CtorArg::OptSome(text)
                } else {
                    CtorArg::OptNone
                };
                sem("ANoA11y", vec![CtorArg::Str(href), lbl], true)
            }
        }
        "label" => {
            let for_id = node_attr_or(node, "for", "");
            if has_aria {
                sem(
                    "Label",
                    vec![
                        CtorArg::Str(for_id),
                        CtorArg::Str(text),
                        CtorArg::Aria(label),
                    ],
                    true,
                )
            } else {
                sem(
                    "LabelNoA11y",
                    vec![CtorArg::Str(for_id), CtorArg::Str(text)],
                    true,
                )
            }
        }
        "input" => {
            let ty = node_attr_or(node, "type", "text");
            let name = node_attr_or(node, "name", "");
            if has_aria {
                sem(
                    "Input",
                    vec![
                        CtorArg::Str(ty),
                        CtorArg::Str(name),
                        CtorArg::Str(label.clone()),
                        CtorArg::Aria(label),
                    ],
                    false,
                )
            } else {
                sem(
                    "InputNoA11y",
                    vec![CtorArg::Str(ty), CtorArg::Str(name), CtorArg::Str(label)],
                    false,
                )
            }
        }
        "textarea" => {
            let name = node_attr_or(node, "name", "");
            if has_aria {
                sem(
                    "Textarea",
                    vec![
                        CtorArg::Str(name),
                        CtorArg::Str(label.clone()),
                        CtorArg::Aria(label),
                    ],
                    false,
                )
            } else {
                sem(
                    "TextareaNoA11y",
                    vec![CtorArg::Str(name), CtorArg::Str(label)],
                    false,
                )
            }
        }
        "select" => {
            let name = node_attr_or(node, "name", "");
            if has_aria {
                sem(
                    "Select",
                    vec![
                        CtorArg::Str(name),
                        CtorArg::Str(label.clone()),
                        CtorArg::Aria(label),
                    ],
                    false,
                )
            } else {
                sem(
                    "SelectNoA11y",
                    vec![CtorArg::Str(name), CtorArg::Str(label)],
                    false,
                )
            }
        }
        "option" => {
            let value = node_attr_or(node, "value", "");
            if has_aria {
                sem(
                    "Option",
                    vec![
                        CtorArg::Str(value),
                        CtorArg::Str(text),
                        CtorArg::Aria(label),
                    ],
                    true,
                )
            } else {
                sem(
                    "OptionNoA11y",
                    vec![CtorArg::Str(value), CtorArg::Str(text)],
                    true,
                )
            }
        }
        "optgroup" => {
            let lbl = node_attr_or(node, "label", "");
            if has_aria {
                sem(
                    "Optgroup",
                    vec![CtorArg::Str(lbl), CtorArg::Aria(label)],
                    false,
                )
            } else {
                sem("OptgroupNoA11y", vec![CtorArg::Str(lbl)], false)
            }
        }
        "table" => {
            if has_aria {
                // The aria form injects a caption child, so take the caption from
                // the literal <caption> (or the aria label) and drop the literal.
                let caption = first_caption_text(node).unwrap_or_else(|| label.clone());
                NodeCtor::Semantic {
                    suffix: "Table".to_string(),
                    args: vec![CtorArg::Str(caption), CtorArg::Aria(label)],
                    consumes_text: false,
                    skip_caption: true,
                }
            } else {
                sem("TableNoA11y", vec![], false)
            }
        }

        // Tier D — scalar-driven widgets (NoA11y form with extracted numbers).
        "progress" => sem(
            "ProgressNoA11y",
            vec![
                CtorArg::Float(node_attr_f32(node, "value", 0.0)),
                CtorArg::Float(node_attr_f32(node, "max", 1.0)),
            ],
            false,
        ),
        "meter" => sem(
            "MeterNoA11y",
            vec![
                CtorArg::Float(node_attr_f32(node, "value", 0.0)),
                CtorArg::Float(node_attr_f32(node, "min", 0.0)),
                CtorArg::Float(node_attr_f32(node, "max", 1.0)),
            ],
            false,
        ),
        "dialog" => sem("DialogNoA11y", vec![], false),

        _ => NodeCtor::Plain,
    }
}

// The lowering reads these flags by matching; the unit tests ask.
#[cfg(test)]
impl NodeCtor {
    const fn consumes_text(&self) -> bool {
        matches!(
            self,
            Self::Semantic {
                consumes_text: true,
                ..
            }
        )
    }
    const fn skip_caption(&self) -> bool {
        matches!(
            self,
            Self::Semantic {
                skip_caption: true,
                ..
            }
        )
    }
}

// Attributes as builder calls

/// The attributes an element's constructor takes as arguments
/// (`analyze_node_ctor`): the table's settings of them are not written
/// again as builder calls.
fn ctor_attributes(tag: &str, ctor: &NodeCtor) -> &'static [&'static str] {
    if matches!(ctor, NodeCtor::Plain) {
        return &[];
    }
    match tag {
        "a" => &["href", "aria-label"],
        "label" => &["for", "aria-label"],
        "input" => &["type", "name", "aria-label"],
        "textarea" | "select" => &["name", "aria-label"],
        "option" => &["value", "aria-label"],
        "optgroup" => &["label", "aria-label"],
        "progress" => &["value", "max"],
        "meter" => &["value", "min", "max"],
        _ => &["aria-label"],
    }
}

/// A `TabIndex` value in api.json vocabulary.
fn tab_index_expr(t: TabIndex) -> Expr {
    match t {
        TabIndex::Auto => Expr::unit("TabIndex", EnumShape::Tagged, "Auto"),
        TabIndex::OverrideInParent(n) => Expr::variant(
            "TabIndex",
            EnumShape::Tagged,
            "OverrideInParent",
            vec![Expr::int(i128::from(n), Prim::U32)],
        ),
        TabIndex::NoKeyboardFocus => Expr::unit("TabIndex", EnumShape::Tagged, "NoKeyboardFocus"),
    }
}

/// An `AttributeType` value in api.json vocabulary.
fn attribute_expr(a: &AttributeType) -> Expr {
    fn v(variant: &str, args: Vec<Expr>) -> Expr {
        Expr::variant("AttributeType", EnumShape::Tagged, variant, args)
    }
    fn unit(variant: &str) -> Expr {
        Expr::unit("AttributeType", EnumShape::Tagged, variant)
    }
    fn text(variant: &str, s: &AzString) -> Expr {
        v(variant, vec![Expr::str(s.as_str())])
    }
    fn pair(variant: &str, nv: &AttributeNameValue) -> Expr {
        v(
            variant,
            vec![Expr::strukt(
                "AttributeNameValue",
                vec![
                    ("attr_name", Expr::str(nv.attr_name.as_str())),
                    ("value", Expr::str(nv.value.as_str())),
                ],
            )],
        )
    }
    fn int(variant: &str, n: i32) -> Expr {
        v(variant, vec![Expr::int(i128::from(n), Prim::I32)])
    }
    match a {
        AttributeType::Id(s) => text("Id", s),
        AttributeType::Class(s) => text("Class", s),
        AttributeType::AriaLabel(s) => text("AriaLabel", s),
        AttributeType::AriaLabelledBy(s) => text("AriaLabelledBy", s),
        AttributeType::AriaDescribedBy(s) => text("AriaDescribedBy", s),
        AttributeType::AriaRole(s) => text("AriaRole", s),
        AttributeType::AriaState(nv) => pair("AriaState", nv),
        AttributeType::AriaProperty(nv) => pair("AriaProperty", nv),
        AttributeType::Href(s) => text("Href", s),
        AttributeType::Rel(s) => text("Rel", s),
        AttributeType::Target(s) => text("Target", s),
        AttributeType::Src(s) => text("Src", s),
        AttributeType::Alt(s) => text("Alt", s),
        AttributeType::Title(s) => text("Title", s),
        AttributeType::Name(s) => text("Name", s),
        AttributeType::Value(s) => text("Value", s),
        AttributeType::InputType(s) => text("InputType", s),
        AttributeType::Placeholder(s) => text("Placeholder", s),
        AttributeType::Required => unit("Required"),
        AttributeType::Disabled => unit("Disabled"),
        AttributeType::Readonly => unit("Readonly"),
        AttributeType::CheckedTrue => unit("CheckedTrue"),
        AttributeType::CheckedFalse => unit("CheckedFalse"),
        AttributeType::Selected => unit("Selected"),
        AttributeType::Max(s) => text("Max", s),
        AttributeType::Min(s) => text("Min", s),
        AttributeType::Step(s) => text("Step", s),
        AttributeType::Pattern(s) => text("Pattern", s),
        AttributeType::MinLength(n) => int("MinLength", *n),
        AttributeType::MaxLength(n) => int("MaxLength", *n),
        AttributeType::Autocomplete(s) => text("Autocomplete", s),
        AttributeType::Scope(s) => text("Scope", s),
        AttributeType::ColSpan(n) => int("ColSpan", *n),
        AttributeType::RowSpan(n) => int("RowSpan", *n),
        AttributeType::TabIndex(n) => int("TabIndex", *n),
        AttributeType::Focusable => unit("Focusable"),
        AttributeType::Autofocus => unit("Autofocus"),
        AttributeType::Lang(s) => text("Lang", s),
        AttributeType::Dir(s) => text("Dir", s),
        AttributeType::ContentEditable(b) => v("ContentEditable", vec![Expr::Bool(*b)]),
        AttributeType::Draggable(b) => v("Draggable", vec![Expr::Bool(*b)]),
        AttributeType::Hidden => unit("Hidden"),
        AttributeType::Titlebar(b) => v("Titlebar", vec![Expr::Bool(*b)]),
        AttributeType::Data(nv) => pair("Data", nv),
        AttributeType::Custom(nv) => pair("Custom", nv),
    }
}

#[cfg(test)]
#[path = "dom_test.rs"]
mod dom_test;
