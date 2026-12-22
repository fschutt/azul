//! The elements of a window as the text of a page, without a script: the tree that the window laid out, tag by tag.
//!
//! A browser reads a page by the rules of HTML, and a tree that does not follow them (a block in a paragraph, a row without a table, a
//! link in a link) comes out as another tree. Such an element is written as a plain box; its look is in its style, and its meaning in its
//! role. What a page cannot do without the code of the app (a control with a callback) is written as it looks and is listed.

use std::collections::BTreeSet;

use azul_core::{
    a11y::{AccessibilityRole, AccessibilityState},
    dom::{DomId, NodeData, NodeType},
    events::{EventFilter, HoverEventFilter},
    id::NodeId,
    menu::MenuItem,
    resources::ImageRef,
    styled_dom::StyledDom,
    xml::html::{encode_attribute, encode_text},
};

use super::css::{style_of, Fonts, NodeStyle, Style};

/// The trees of one window.
pub trait Trees {
    fn tree(&self, id: DomId) -> Option<&StyledDom>;
    /// The tree that a virtual view at `node` shows.
    fn view(&self, dom: DomId, node: NodeId) -> Option<DomId>;
}

/// The files that a page refers to.
pub trait Files: Fonts {
    /// The address of a picture; `None` when it has no pixels (it is drawn by a callback).
    fn picture(&mut self, image: &ImageRef) -> Option<String>;
}

/// A part of the text of a page. The class and the id are open until all looks of the page are there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    /// The class of the element with this number.
    Class(usize),
    /// The id that the app gave the element.
    Id(String),
}

/// A control whose code is not in the browser.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Control {
    /// `button "Save"`
    pub shown: String,
    /// The address of its callback in this process.
    pub callback: usize,
}

/// A tree as text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rendered {
    pub title: Option<String>,
    pub lang: Option<String>,
    pub pieces: Vec<Piece>,
    /// The style of each element, by its number.
    pub styles: Vec<NodeStyle>,
    pub controls: Vec<Control>,
    /// The background of the page: the one of the root or of the body, which covers the whole window and not only its box.
    pub canvas: Style,
}

/// The most elements of a page, and the deepest tree.
const MAX_ELEMENTS: usize = 200_000;
const MAX_DEPTH: usize = 512;

/// The elements whose start ends a paragraph.
static ENDS_A_PARAGRAPH: &[&str] = &[
    "address", "article", "aside", "blockquote", "details", "dialog", "dir", "div", "dl", "fieldset", "figcaption", "figure", "footer", "form", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr", "li", "main", "menu", "nav", "ol", "p",
    "pre", "section", "summary", "table", "td", "ul",
];

/// Elements that are written under their own name; any other is a box (`div`) or a run of text (`span`).
static WRITTEN: &[&str] = &[
    "a", "abbr", "address", "article", "aside", "b", "bdi", "bdo", "blockquote", "br", "button", "caption", "cite", "code", "dd", "del", "details", "dfn", "div", "dl", "dt", "em", "figcaption", "figure", "footer", "h1", "h2", "h3", "h4",
    "h5", "h6", "header", "hr", "i", "img", "ins", "kbd", "li", "main", "mark", "menu", "meter", "nav", "ol", "output", "p", "pre", "progress", "q", "rp", "rt", "ruby", "s", "samp", "section", "small", "span", "strong", "sub", "summary",
    "sup", "svg", "table", "tbody", "td", "tfoot", "th", "thead", "time", "tr", "u", "ul", "var", "wbr", "label",
];

/// The parts of a drawing, written inside `svg` only. (A parser of HTML knows them in lower case.)
static DRAWING: &[&str] = &["circle", "clippath", "defs", "ellipse", "g", "line", "lineargradient", "marker", "mask", "path", "pattern", "polygon", "polyline", "radialgradient", "rect", "stop", "svg:text", "symbol", "textpath", "tspan", "use"];

fn is_void(tag: &str) -> bool {
    matches!(tag, "br" | "hr" | "img" | "wbr")
}

/// What stands around an element.
#[derive(Clone, Copy)]
struct Around<'a> {
    tag: &'a str,
    in_link: bool,
    in_button: bool,
    in_drawing: bool,
    in_heading: bool,
    depth: usize,
    style: Option<&'a Style>,
}

struct Walk<'a> {
    trees: &'a dyn Trees,
    files: &'a mut dyn Files,
    out: Rendered,
    ids: BTreeSet<String>,
}

/// Writes the tree of a window.
#[must_use]
pub fn render(trees: &dyn Trees, files: &mut dyn Files) -> Rendered {
    let mut walk = Walk { trees, files, out: Rendered::default(), ids: BTreeSet::new() };
    let around = Around { tag: "div", in_link: false, in_button: false, in_drawing: false, in_heading: false, depth: 0, style: None };
    walk.tree(DomId::ROOT_ID, around);
    walk.join_text();
    walk.out
}

fn children(dom: &StyledDom, id: NodeId) -> Vec<NodeId> {
    let hierarchy = dom.node_hierarchy.as_ref();
    let mut found = Vec::new();
    let mut next = hierarchy.get(id.index()).and_then(|node| node.first_child_id(id));
    while let Some(child) = next {
        // A tree has no more children than nodes: a broken one ends here.
        if found.len() > hierarchy.len() {
            break;
        }
        found.push(child);
        next = hierarchy.get(child.index()).and_then(azul_core::styled_dom::NodeHierarchyItem::next_sibling_id);
    }
    found
}

/// The text below a node, for its name in a list.
fn words(dom: &StyledDom, id: NodeId, most: usize, out: &mut String) {
    if out.chars().count() >= most {
        return;
    }
    if let Some(NodeType::Text(text)) = dom.node_data.as_ref().get(id.index()).map(|node| &node.node_type) {
        for word in text.as_str().split_whitespace() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(word);
        }
    }
    for child in children(dom, id) {
        words(dom, child, most, out);
    }
}

fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    let short: String = text.chars().take(most).collect();
    format!("{}...", short.trim_end())
}

/// The role of the web for a role of the desktop, where the element does not say it itself.
fn role_of(role: AccessibilityRole) -> Option<&'static str> {
    use AccessibilityRole as R;
    Some(match role {
        R::MenuBar => "menubar",
        R::Alert => "alert",
        R::MenuPopup => "menu",
        R::MenuItem => "menuitem",
        R::Tooltip => "tooltip",
        R::Dialog => "dialog",
        R::Grouping => "group",
        R::Separator => "separator",
        R::Toolbar => "toolbar",
        R::StatusBar => "status",
        R::Table => "table",
        R::Row => "row",
        R::Cell => "cell",
        R::ColumnHeader => "columnheader",
        R::RowHeader => "rowheader",
        R::Grid => "grid",
        R::GridCell => "gridcell",
        R::Link => "link",
        R::List => "list",
        R::ListItem => "listitem",
        R::Outline => "tree",
        R::OutlineItem => "treeitem",
        R::PageTab => "tab",
        R::PageTabList => "tablist",
        R::PropertyPage => "tabpanel",
        R::Graphic => "img",
        R::PushButton | R::ButtonDropdown | R::ButtonMenu | R::ButtonDropdownGrid | R::SplitButton => "button",
        R::CheckButton => "checkbox",
        R::RadioButton => "radio",
        R::Switch => "switch",
        R::ComboBox | R::DropList => "combobox",
        R::ProgressBar => "progressbar",
        R::Slider | R::Dial => "slider",
        R::SpinButton => "spinbutton",
        R::Text => "textbox",
        _ => return None,
    })
}

/// The role that a tag has by itself.
fn native_role(tag: &str) -> Option<&'static str> {
    Some(match tag {
        "a" => "link",
        "button" => "button",
        "img" => "img",
        "table" => "table",
        "tr" => "row",
        "td" => "cell",
        "th" => "columnheader",
        "ul" | "ol" | "menu" => "list",
        "li" => "listitem",
        "hr" => "separator",
        "progress" => "progressbar",
        _ => return None,
    })
}

/// An address that a link may have: a page of the site, a place in the page, the web, mail, a telephone.
fn link_target(href: &str) -> Option<&str> {
    let href = href.trim();
    if href.is_empty() || href.chars().any(char::is_control) || href.starts_with('\\') {
        return None;
    }
    match href.split_once(':') {
        // `:` after a slash, a question mark or a # belongs to the path.
        Some((scheme, _)) if !scheme.contains(['/', '?', '#']) => matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https" | "mailto" | "tel").then_some(href),
        _ => Some(href),
    }
}

/// Whether a person starts the callback on purpose: with a press, a key or by typing. That a pointer passes or a view scrolls is no control.
fn is_for_a_person(event: &EventFilter) -> bool {
    use HoverEventFilter as H;
    match event {
        EventFilter::Hover(what) => !matches!(what, H::Scroll | H::ScrollStart | H::ScrollEnd | H::MouseOver | H::MouseEnter | H::MouseLeave | H::MouseMove | H::MouseOut),
        EventFilter::Focus(_) => true,
        _ => false,
    }
}

/// The roles of an element that a person operates.
fn is_operated(role: &str) -> bool {
    matches!(role, "button" | "checkbox" | "combobox" | "link" | "menuitem" | "radio" | "slider" | "spinbutton" | "switch" | "tab" | "textbox" | "treeitem")
}

/// The items of a menu that do something: `File > Open`.
fn items(menu: &[MenuItem], path: &str, found: &mut Vec<Control>) {
    for item in menu {
        let MenuItem::String(item) = item else { continue };
        let path = if path.is_empty() { item.label.as_str().to_string() } else { format!("{path} > {}", item.label.as_str()) };
        if let Some(callback) = item.callback.as_ref() {
            found.push(Control { shown: format!("menu item \"{path}\""), callback: callback.callback.cb });
        }
        items(item.children.as_ref(), &path, found);
    }
}

impl Walk<'_> {
    fn text(&mut self, text: &str) {
        self.out.pieces.push(Piece::Text(text.to_string()));
    }

    /// Texts that follow each other are one, so that two looks are compared by what they say.
    fn join_text(&mut self) {
        let mut joined: Vec<Piece> = Vec::with_capacity(self.out.pieces.len());
        for piece in std::mem::take(&mut self.out.pieces) {
            match (joined.last_mut(), piece) {
                (Some(Piece::Text(before)), Piece::Text(more)) => before.push_str(&more),
                (_, piece) => joined.push(piece),
            }
        }
        self.out.pieces = joined;
    }

    fn tree(&mut self, id: DomId, around: Around<'_>) {
        let trees = self.trees;
        let Some(dom) = trees.tree(id) else { return };
        let root = dom.root.into_crate_internal().unwrap_or(NodeId::ZERO);
        self.node(dom, id, root, around);
    }

    /// Whether `tag` ends a paragraph or a heading that is open around it: anywhere below `id`.
    fn holds_a_box(&self, dom: &StyledDom, id: NodeId, depth: usize) -> bool {
        depth > MAX_DEPTH
            || children(dom, id).into_iter().any(|child| {
                let Some(node) = dom.node_data.as_ref().get(child.index()) else { return false };
                matches!(node.node_type, NodeType::VirtualView) || (!matches!(node.node_type, NodeType::Text(_)) && !phrasing(&name_of(node))) || self.holds_a_box(dom, child, depth + 1)
            })
    }

    /// The name an element is written with, so that the parser of a browser builds the tree of the app.
    fn tag(&self, dom: &StyledDom, id: NodeId, node: &NodeData, around: &Around<'_>) -> String {
        let name = name_of(node);
        if around.in_drawing {
            return match name.as_str() {
                "svg:text" => "text".to_string(),
                part if DRAWING.contains(&part) => name,
                _ => "g".to_string(),
            };
        }
        if DRAWING.contains(&name.as_str()) {
            return "div".to_string();
        }
        let table = |parents: &[&str]| parents.contains(&around.tag);
        let fits = match name.as_str() {
            "caption" | "thead" | "tbody" | "tfoot" => table(&["table"]),
            "tr" => table(&["thead", "tbody", "tfoot"]),
            "td" | "th" => table(&["tr"]),
            "li" => table(&["ul", "ol", "menu"]),
            "dt" | "dd" => table(&["dl"]),
            "summary" => table(&["details"]),
            "a" => !around.in_link,
            "button" => !around.in_link && !around.in_button && !self.holds_a_box(dom, id, 0),
            "p" => !self.holds_a_box(dom, id, 0),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => !around.in_heading && !self.holds_a_box(dom, id, 0),
            "details" => !around.in_link && !around.in_button,
            _ => true,
        };
        // In a table a browser moves everything out that is no part of it.
        let displaced = matches!(around.tag, "table" | "thead" | "tbody" | "tfoot" | "tr") && !matches!(name.as_str(), "caption" | "thead" | "tbody" | "tfoot" | "tr" | "td" | "th");
        if fits && !displaced {
            name
        } else if displaced {
            if around.tag == "tr" { "td" } else { "caption" }.to_string()
        } else {
            "div".to_string()
        }
    }

    fn node(&mut self, dom: &StyledDom, dom_id: DomId, id: NodeId, around: Around<'_>) {
        let Some(node) = dom.node_data.as_ref().get(id.index()) else { return };
        if around.depth > MAX_DEPTH || self.out.styles.len() >= MAX_ELEMENTS {
            self.files.left_out("an element beyond the most that a page may have");
            return;
        }
        match &node.node_type {
            NodeType::Html => self.language(node),
            NodeType::Title if !around.in_drawing => {
                let mut title = String::new();
                words(dom, id, 200, &mut title);
                self.out.title = Some(title).filter(|title| !title.is_empty());
                return;
            }
            NodeType::Head => {
                for child in children(dom, id) {
                    if matches!(dom.node_data.as_ref().get(child.index()).map(|node| &node.node_type), Some(NodeType::Title)) {
                        self.node(dom, dom_id, child, around);
                    }
                }
                return;
            }
            NodeType::Script | NodeType::Style | NodeType::Link | NodeType::Meta | NodeType::Base => return,
            // A menu or a dialog that is closed cannot be opened without the code of the app.
            NodeType::TransientWindow(config) if !config.open => return,
            NodeType::Text(text) => {
                // A browser moves text out of a table that stands in none of its cells.
                let cell = match around.tag {
                    "table" => Some("caption"),
                    "thead" | "tbody" | "tfoot" => Some("tr"),
                    "tr" => Some("td"),
                    _ => None,
                };
                let text = encode_text(text.as_str());
                match cell {
                    Some(_) if text.trim().is_empty() => {}
                    Some("tr") => self.text(&format!("<tr><td>{text}</td></tr>")),
                    Some(cell) => self.text(&format!("<{cell}>{text}</{cell}>")),
                    None => self.text(&text),
                }
                return;
            }
            NodeType::Video | NodeType::Audio | NodeType::Canvas | NodeType::Object | NodeType::Embed => self.files.left_out("a film, a sound or a drawing area"),
            _ => {}
        }
        self.menus(node);
        let tag = self.tag(dom, id, node, &around);
        let number = self.out.styles.len();
        let (mut style, whole) = style_of(dom, id, around.style, &mut Borrowed(self.files));
        if matches!(node.node_type, NodeType::Html | NodeType::Body) && self.out.canvas.is_empty() {
            let (canvas, rest): (Style, Style) = style.rest.into_iter().partition(|(name, _)| name.starts_with("background"));
            self.out.canvas = canvas;
            style.rest = rest;
        }
        self.out.styles.push(style);
        self.text(&format!("<{tag}"));
        self.out.pieces.push(Piece::Class(number));
        let linked = self.attributes(dom, id, node, &tag, &around);
        if is_void(&tag) {
            self.text(">");
            return;
        }
        self.text(">");
        let inside = Around {
            tag: &tag,
            in_link: around.in_link || linked,
            in_button: around.in_button || tag == "button",
            in_drawing: around.in_drawing || tag == "svg",
            in_heading: around.in_heading || (tag.len() == 2 && tag.starts_with('h') && tag != "hr"),
            depth: around.depth + 1,
            style: Some(&whole),
        };
        if let Some(view) = self.trees.view(dom_id, id).filter(|view| *view != dom_id) {
            self.tree(view, inside);
        }
        for child in children(dom, id) {
            self.node(dom, dom_id, child, inside);
        }
        self.text(&format!("</{tag}>"));
    }

    /// Lists the items of the menu bar and of a context menu: the page has no code that opens them.
    fn menus(&mut self, node: &NodeData) {
        for menu in node.get_menu_bar().into_iter().chain(node.get_context_menu()) {
            items(menu.items.as_ref(), "", &mut self.out.controls);
        }
    }

    /// Whether a link that works stands somewhere below `id`.
    fn holds_a_link(&self, dom: &StyledDom, id: NodeId, depth: usize) -> bool {
        depth <= MAX_DEPTH
            && children(dom, id).into_iter().any(|child| {
                let Some(node) = dom.node_data.as_ref().get(child.index()) else { return false };
                node.attributes().as_ref().iter().any(|a| a.name() == "href" && link_target(a.value().as_str()).is_some()) || self.holds_a_link(dom, child, depth + 1)
            })
    }

    fn language(&mut self, node: &NodeData) {
        for attribute in node.attributes().as_ref() {
            let value = attribute.value();
            if attribute.name() == "lang" && !value.as_str().is_empty() && value.as_str().bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
                self.out.lang = Some(value.as_str().to_string());
            }
        }
    }

    fn attribute(&mut self, name: &str, value: &str) {
        self.text(&format!(" {name}=\"{}\"", encode_attribute(value)));
    }

    /// Writes the attributes. Gives whether the element is a link that leads somewhere.
    fn attributes(&mut self, dom: &StyledDom, id: NodeId, node: &NodeData, tag: &str, around: &Around<'_>) -> bool {
        let mut linked = false;
        // `#` alone leads to the top of the page: with a callback it is a button that is written as a link.
        let mut leads = false;
        let mut has_role = false;
        let mut says_disabled = false;
        let mut has_label = false;
        let mut has_alt = false;
        let mut new_window = false;
        for attribute in node.attributes().as_ref() {
            let name = attribute.name();
            let value = attribute.value();
            let value = value.as_str();
            match name {
                "id" => {
                    let plain = !value.is_empty() && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'));
                    if plain && !value.starts_with("az-") && self.ids.insert(value.to_string()) {
                        self.out.pieces.push(Piece::Id(value.to_string()));
                    }
                }
                "href" if tag == "a" => {
                    if let Some(target) = link_target(value) {
                        self.attribute("href", target);
                        linked = true;
                        leads = target != "#";
                    }
                }
                "href" if around.in_drawing && value.starts_with('#') => self.attribute("href", value),
                "target" if tag == "a" && value == "_blank" => new_window = true,
                "alt" if tag == "img" => {
                    self.attribute("alt", value);
                    has_alt = true;
                }
                "role" => {
                    if !value.is_empty() && value.bytes().all(|b| b.is_ascii_lowercase() || b == b' ') {
                        self.attribute("role", value);
                        has_role = true;
                    }
                }
                "aria-label" => {
                    self.attribute(name, value);
                    has_label = true;
                }
                // Another element by its number in the tree of the app: the page has other ids.
                "aria-labelledby" | "aria-describedby" => {}
                "title" | "lang" | "dir" | "colspan" | "rowspan" | "scope" | "hidden" | "datetime" => self.attribute(name, value),
                "value" | "max" | "min" if matches!(tag, "progress" | "meter" | "li") => self.attribute(name, value),
                "aria-disabled" => {
                    self.attribute(name, value);
                    says_disabled = true;
                }
                _ if name.starts_with("aria-") && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') => self.attribute(name, value),
                _ if around.in_drawing || tag == "svg" => {
                    let known = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && !name.is_empty();
                    let safe = !name.to_ascii_lowercase().starts_with("on") && name != "style" && name != "class" && (!value.contains("url(") || value.contains("url(#"));
                    if known && safe {
                        self.attribute(name, value);
                    }
                }
                _ => {}
            }
        }
        if new_window && linked {
            self.text(" target=\"_blank\" rel=\"noopener\"");
        }
        if tag == "button" {
            self.text(" type=\"button\"");
        }
        if tag == "img" {
            self.image(node);
            if !has_alt && !has_label {
                self.text(" alt=\"\"");
            }
        }
        self.accessibility(dom, id, node, tag, has_role, has_label);
        self.control(dom, id, node, tag, leads, says_disabled);
        linked
    }

    fn image(&mut self, node: &NodeData) {
        let image: Option<&ImageRef> = match &node.node_type {
            NodeType::Image(image) => Some(image.as_ref()),
            _ => None,
        };
        match image.and_then(|image| self.files.picture(image)) {
            Some(address) => self.attribute("src", &address),
            None => self.files.left_out("a picture that a callback draws"),
        }
    }

    fn accessibility(&mut self, dom: &StyledDom, id: NodeId, node: &NodeData, tag: &str, has_role: bool, has_label: bool) {
        let own = name_of(node);
        let info = node.get_accessibility_info();
        // An element that is written as a box keeps what it is: a heading, a button, a list item.
        let heading = own.strip_prefix('h').filter(|level| own != tag && matches!(*level, "1" | "2" | "3" | "4" | "5" | "6"));
        let role = info.and_then(|info| role_of(info.role)).or_else(|| if heading.is_some() { Some("heading") } else { native_role(&own) }).filter(|role| native_role(tag) != Some(role));
        if let Some(role) = role.filter(|_| !has_role) {
            self.attribute("role", role);
            if let Some(level) = heading.filter(|_| role == "heading") {
                self.attribute("aria-level", level);
            }
        }
        let Some(info) = info else { return };
        if let Some(name) = info.accessibility_name.as_ref().filter(|_| !has_label) {
            let mut shown = String::new();
            words(dom, id, 200, &mut shown);
            // A name on a plain box says nothing to a reader of the screen, and one that repeats the text is read twice.
            if !name.as_str().is_empty() && shown != name.as_str() && (role.is_some() || has_role || native_role(tag).is_some()) {
                self.attribute("aria-label", name.as_str());
            }
        }
        for state in info.states.as_ref() {
            match state {
                AccessibilityState::CheckedTrue => self.text(" aria-checked=\"true\""),
                AccessibilityState::CheckedFalse => self.text(" aria-checked=\"false\""),
                AccessibilityState::CheckedMixed => self.text(" aria-checked=\"mixed\""),
                AccessibilityState::Selected => self.text(" aria-selected=\"true\""),
                AccessibilityState::Expanded => self.text(" aria-expanded=\"true\""),
                AccessibilityState::Collapsed => self.text(" aria-expanded=\"false\""),
                _ => {}
            }
        }
    }

    /// Lists an element that has a callback for a person, unless it is a link that works without it.
    fn control(&mut self, dom: &StyledDom, id: NodeId, node: &NodeData, tag: &str, leads: bool, says_disabled: bool) {
        let Some(callback) = node.get_callbacks().as_ref().iter().find(|callback| is_for_a_person(&callback.event)) else { return };
        if leads {
            return;
        }
        let mut label = String::new();
        words(dom, id, 40, &mut label);
        let info = node.get_accessibility_info();
        if let Some(name) = info.and_then(|info| info.accessibility_name.as_ref()).filter(|_| label.is_empty()) {
            label = name.as_str().to_string();
        }
        let kind = info.and_then(|info| role_of(info.role)).or_else(|| native_role(tag)).unwrap_or(tag);
        // A reader of the screen says "not available" instead of leaving a person to press it for nothing. The word holds for everything inside
        // too, so a box with links that work does not get it.
        if is_operated(kind) && !says_disabled && !self.holds_a_link(dom, id, 0) {
            self.text(" aria-disabled=\"true\"");
        }
        let shown = if label.is_empty() { kind.to_string() } else { format!("{kind} \"{}\"", cut(&label, 40)) };
        self.out.controls.push(Control { shown, callback: callback.callback.cb });
    }
}

/// The name of the tag of a node: its own, `span` for a run of text, `div` for everything that the web has no word for.
fn name_of(node: &NodeData) -> String {
    match &node.node_type {
        NodeType::Image(_) => return "img".to_string(),
        NodeType::Before | NodeType::After | NodeType::Marker | NodeType::Placeholder | NodeType::Icon(_) => return "span".to_string(),
        _ => {}
    }
    let name = node.node_type.get_path().to_string();
    if WRITTEN.contains(&name.as_str()) || DRAWING.contains(&name.as_str()) {
        name
    } else {
        "div".to_string()
    }
}

fn phrasing(tag: &str) -> bool {
    !ENDS_A_PARAGRAPH.contains(&tag) && !matches!(tag, "caption" | "dd" | "dt" | "tbody" | "tfoot" | "th" | "thead" | "tr")
}

/// The files of the walk as the fonts of a style.
struct Borrowed<'a>(&'a mut dyn Files);

impl Fonts for Borrowed<'_> {
    fn embedded(&mut self, font: &azul_css::props::basic::font::FontRef) -> Option<String> {
        self.0.embedded(font)
    }
    fn named(&mut self, family: &str) {
        self.0.named(family);
    }
    fn left_out(&mut self, what: &'static str) {
        self.0.left_out(what);
    }
}
