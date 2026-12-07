//! The definition file of a widget: `doc/widgets/<name>.xml`.
//!
//! One file per widget. It names the api.json class, the constructor, and every field the page
//! shows: the sample value of the preview and the code, or nothing for a field left at its
//! default. The type, the setter, the note and the default of a field come from api.json and the
//! widget itself (see `catalog`), so the file holds no text that could drift from the API.
//!
//! ```xml
//! <widget class="Button">
//!   <field name="label" value="Save"/>
//!   <field name="button_type" value="Primary"/>
//!   <field name="disabled_reason"/>
//!   <omit name="theme" reason="The style toggle of the page sets it."/>
//! </widget>
//! ```
//!
//! A field that holds content or structs has child elements instead of a value: the markup of
//! a slot, or the instances of the items of a list.
//!
//! ```xml
//! <widget class="Ribbon">
//!   <field name="tabs">
//!     <widgets:ribbon-tab label="Home"/>
//!     <widgets:ribbon-tab label="View"/>
//!   </field>
//! </widget>
//! ```
//!
//! The file is read by `azul_layout::xml::parse_xml_string`, the parser of the framework.

use std::path::Path;

use azul_core::xml::{XmlNode, XmlNodeChild};

/// What the picture of a widget shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Surface {
    /// The widget as the page lays it out.
    #[default]
    Widget,
    /// The content of the window the widget opens (a dialog, a menu). The widget holds it in a
    /// `<transient-window>` that the page does not open, so the picture is that window's panel.
    Window,
}

/// One field a definition shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldUse {
    pub name: String,
    /// The sample value, or `None` for a field left at its default.
    pub value: Option<String>,
    /// A default the widget cannot show by itself (see `catalog`); checked against the widget.
    pub default: Option<String>,
    /// `unset="true"`: the widget starts without a value for this field, and the setter turns
    /// something on (a field that stays hidden until it is set), so no value is its default.
    pub unset: bool,
    /// The sample content of a field given as child elements: the instances of the items of a
    /// list, the content of a slot.
    pub children: Vec<XmlNodeChild>,
}

/// A customization the page leaves out, with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Omit {
    pub name: String,
    pub reason: String,
}

/// The parsed definition of one widget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidgetDef {
    /// The api.json class, `Button`.
    pub class: String,
    /// The constructor of the sample, `create` unless the file says otherwise.
    pub constructor: String,
    /// The fields in file order.
    pub fields: Vec<FieldUse>,
    pub omits: Vec<Omit>,
    /// `Some(reason)`: the widget has no constructor a binding can call, so the page has no
    /// code and no picture for it (the test checks that the reason is true).
    pub gap: Option<String>,
    /// `Some(reason)`: the widget draws nothing in the page (a window of its own opens, or it is
    /// not visual). The card has code and XML but no picture; the test checks the render is blank.
    pub blank: Option<String>,
    /// `Some(reason)`: the picture is mostly ground by nature (a map has no tiles without a
    /// network). The quality test does not ask for a share of drawn pixels.
    pub sparse: Option<String>,
    /// What the picture shows: the widget, or the content of the window it opens.
    pub surface: Surface,
    /// A color behind the picture of a widget that overlays another (the dimmed parent of a
    /// modal dialog): `#rrggbb` or `#rrggbbaa`.
    pub backdrop: Option<String>,
    /// A thin outline around the stage, for a widget that fills the stage with a color that
    /// can match the page (a map): the picture then shows where the widget ends.
    pub frame: bool,
    /// The size the preview is laid out in, in CSS pixels: `(width, height)`; 0 means the
    /// widget's own size.
    pub stage: (u32, u32),
    /// The file name the definition came from, for messages.
    pub source: String,
}

/// The value of attribute `name` of `node`.
fn attr<'a>(node: &'a XmlNode, name: &str) -> Option<&'a str> {
    node.attributes
        .get_key(name)
        .map(azul_css::AzString::as_str)
}

/// Parses the text of a definition file.
///
/// # Errors
/// The text is no XML, has no `<widget class="..">` root, or a child lacks its `name`.
pub fn parse_def(source: &str, text: &str) -> Result<WidgetDef, String> {
    let nodes = azul_layout::xml::parse_xml_string(text)
        .map_err(|e| format!("{source}: not well-formed XML: {e}"))?;
    let root = nodes
        .iter()
        .find_map(|n| match n {
            XmlNodeChild::Element(e) if e.node_type.as_str() == "widget" => Some(e),
            _ => None,
        })
        .ok_or_else(|| format!("{source}: no <widget> element"))?;
    let class = attr(root, "class")
        .filter(|c| !c.is_empty())
        .ok_or_else(|| format!("{source}: <widget> has no class attribute"))?
        .to_string();
    let constructor = attr(root, "constructor").unwrap_or("create").to_string();
    let stage = match attr(root, "stage") {
        None => (0, 0),
        Some(s) => parse_stage(s).ok_or_else(|| {
            format!(
                "{source}: stage=\"{s}\" is not WIDTHxHEIGHT in pixels (0 for the widget's own)"
            )
        })?,
    };

    let surface = match attr(root, "surface") {
        None | Some("widget") => Surface::Widget,
        Some("window") => Surface::Window,
        Some(other) => {
            return Err(format!(
                "{source}: surface=\"{other}\" is neither \"widget\" nor \"window\""
            ))
        }
    };
    let frame = match attr(root, "frame") {
        None | Some("false") => false,
        Some("true") => true,
        Some(other) => {
            return Err(format!(
                "{source}: frame=\"{other}\" is neither \"true\" nor \"false\""
            ))
        }
    };
    let backdrop = match attr(root, "backdrop") {
        None => None,
        Some(c) if c.starts_with('#') && matches!(c.len(), 7 | 9) => Some(c.to_string()),
        Some(c) => {
            return Err(format!(
                "{source}: backdrop=\"{c}\" is not a color like #00000066"
            ))
        }
    };

    let mut fields = Vec::new();
    let mut omits = Vec::new();
    let mut gap = None;
    let mut blank = None;
    let mut sparse = None;
    for child in root.children.as_ref() {
        let XmlNodeChild::Element(e) = child else {
            continue;
        };
        match e.node_type.as_str() {
            "field" => {
                let name = attr(e, "name")
                    .filter(|n| !n.is_empty())
                    .ok_or_else(|| format!("{source}: a <field> has no name"))?;
                if fields.iter().any(|f: &FieldUse| f.name == name) {
                    return Err(format!("{source}: field `{name}` is listed twice"));
                }
                fields.push(FieldUse {
                    name: name.to_string(),
                    value: attr(e, "value").map(str::to_string),
                    default: attr(e, "default").map(str::to_string),
                    unset: attr(e, "unset") == Some("true"),
                    children: e
                        .children
                        .as_ref()
                        .iter()
                        .filter(|c| match c {
                            XmlNodeChild::Text(t) => !t.as_str().trim().is_empty(),
                            XmlNodeChild::Element(_) => true,
                        })
                        .cloned()
                        .collect(),
                });
            }
            "gap" => {
                let reason = attr(e, "reason")
                    .filter(|r| !r.trim().is_empty())
                    .ok_or_else(|| format!("{source}: <gap> has no reason"))?;
                gap = Some(reason.to_string());
            }
            "blank" => {
                let reason = attr(e, "reason")
                    .filter(|r| !r.trim().is_empty())
                    .ok_or_else(|| format!("{source}: <blank> has no reason"))?;
                blank = Some(reason.to_string());
            }
            "sparse" => {
                let reason = attr(e, "reason")
                    .filter(|r| !r.trim().is_empty())
                    .ok_or_else(|| format!("{source}: <sparse> has no reason"))?;
                sparse = Some(reason.to_string());
            }
            "omit" => {
                let name = attr(e, "name")
                    .filter(|n| !n.is_empty())
                    .ok_or_else(|| format!("{source}: an <omit> has no name"))?;
                let reason = attr(e, "reason")
                    .filter(|r| !r.trim().is_empty())
                    .ok_or_else(|| format!("{source}: <omit name=\"{name}\"> has no reason"))?;
                omits.push(Omit {
                    name: name.to_string(),
                    reason: reason.to_string(),
                });
            }
            other => return Err(format!("{source}: unknown element <{other}>")),
        }
    }
    Ok(WidgetDef {
        class,
        constructor,
        fields,
        omits,
        gap,
        blank,
        sparse,
        surface,
        backdrop,
        frame,
        stage,
        source: source.to_string(),
    })
}

fn parse_stage(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.split_once('x')?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

/// Reads every `*.xml` file of `dir`, sorted by file name.
///
/// # Errors
/// The directory cannot be read, or a file fails [`parse_def`]; the message lists every failure.
pub fn load_defs(dir: &Path) -> Result<Vec<WidgetDef>, String> {
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "xml"))
        .collect();
    files.sort();
    let mut defs = Vec::new();
    let mut errors = Vec::new();
    for path in files {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        match std::fs::read_to_string(&path)
            .map_err(|e| format!("{name}: {e}"))
            .and_then(|text| parse_def(&name, &text))
        {
            Ok(def) => defs.push(def),
            Err(e) => errors.push(e),
        }
    }
    if errors.is_empty() {
        Ok(defs)
    } else {
        Err(errors.join("\n"))
    }
}

/// The directory of the definition files: `doc/widgets`.
#[must_use]
pub fn defs_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("widgets")
}
