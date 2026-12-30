//! Renders an Azul `Dom` to HTML with `#az_N` CSS rules from the `StyledDom` cascade.
//!
//! Resolves conditional rules (`@media`, OS, theme, language) server-side; only interactive
//! pseudo-states (`:hover`, `:focus`, `:active`) remain in CSS. Images are served at
//! `/az/img/{id}` and fonts at `/az/font/{id}`.

use std::{collections::BTreeMap, sync::Arc};

use azul_core::{
    callbacks::{LayoutCallback, LayoutCallbackInfo, LayoutCallbackInfoRefData},
    dom::{Dom, NodeData, NodeType},
    gl::OptionGlContextPtr,
    id::NodeId,
    prop_cache::{CssPropertyCache, StatefulCssProperty},
    refany::RefAny,
    resources::{ImageCache, ImageRef, RouteMatch},
    styled_dom::StyledDom,
    xml::html::{encode_attribute, encode_script_json, encode_style, encode_text, page_attribute},
};
use azul_css::{
    dynamic_selector::{PseudoStateType, ResolveSystemColors},
    props::property::CssPropertyType,
    system::SystemStyle,
};
use azul_layout::window_state::FullWindowState;
use rust_fontconfig::{registry::FcFontRegistry, FcFontCache};

use super::DiscoveredCallback;

/// Collected image to serve at `/az/img/{id}`.
#[derive(Debug, Clone)]
pub struct CollectedImage {
    pub id: usize,
    pub data: Vec<u8>,
    pub content_type: &'static str,
}

/// Collected font to serve at `/az/font/{id}`.
#[derive(Debug, Clone)]
pub struct CollectedFont {
    pub id: usize,
    pub name: String,
    pub data: Vec<u8>,
    pub content_type: &'static str,
}

/// Complete output of rendering a route.
#[derive(Debug, Clone)]
#[must_use]
pub struct RenderOutput {
    pub html: String,
    pub images: Vec<CollectedImage>,
    pub fonts: Vec<CollectedFont>,
    /// Callbacks discovered during the DOM walk, each tagged with its
    /// `az_N` synthetic node ID. Phase C consumers dedupe these by
    /// `callback.cb` to produce the per-process `CallbackWasm` list.
    pub callbacks: Vec<DiscoveredCallback>,
}

/// Where the pictures and the fonts of a page lie.
#[derive(Debug, Clone, Copy)]
enum Files<'a> {
    /// The server does not run yet. It gets the files together with the page ([`RenderOutput`]).
    ToCollect,
    /// The server runs and answers these. It takes no more files.
    Served {
        images: &'a [CollectedImage],
        fonts: &'a [CollectedFont],
    },
}

/// Renders the initial full HTML page for a route (`Dom` -> `StyledDom` -> HTML + CSS),
/// resolving static cascade conditions server-side while keeping pseudo-state rules.
pub fn render_initial_page(
    app_data: &RefAny,
    layout_callback: &LayoutCallback,
    window_state: &FullWindowState,
    fc_cache: &Arc<FcFontCache>,
    _font_registry: Option<&FcFontRegistry>,
    mini_wasm: &[u8],
    active_route: Option<&RouteMatch>,
    bundled_fonts: &[azul_core::resources::NamedFont],
) -> RenderOutput {
    render_page(
        app_data,
        layout_callback,
        window_state,
        fc_cache,
        mini_wasm,
        active_route,
        bundled_fonts,
        Files::ToCollect,
    )
}

/// Renders a page again while the server runs, for example after somebody pressed a button. Its pictures and fonts have the
/// addresses under which the server answers them already. One that the server does not have, for example a chart that the
/// button changed, stands in the page itself (`data:image/png;base64,...`).
#[allow(clippy::too_many_arguments)]
pub fn render_page_again(
    app_data: &RefAny,
    layout_callback: &LayoutCallback,
    window_state: &FullWindowState,
    fc_cache: &Arc<FcFontCache>,
    mini_wasm: &[u8],
    active_route: Option<&RouteMatch>,
    bundled_fonts: &[azul_core::resources::NamedFont],
    images: &[CollectedImage],
    fonts: &[CollectedFont],
) -> String {
    render_page(
        app_data,
        layout_callback,
        window_state,
        fc_cache,
        mini_wasm,
        active_route,
        bundled_fonts,
        Files::Served { images, fonts },
    )
    .html
}

#[allow(clippy::too_many_arguments)]
fn render_page(
    app_data: &RefAny,
    layout_callback: &LayoutCallback,
    window_state: &FullWindowState,
    fc_cache: &Arc<FcFontCache>,
    mini_wasm: &[u8],
    active_route: Option<&RouteMatch>,
    bundled_fonts: &[azul_core::resources::NamedFont],
    files: Files<'_>,
) -> RenderOutput {
    // What the client starts its state from. All of it is public: everybody who opens the page reads it.
    let hydrate_block = hydration_block(app_data);
    // 1. Run layout callback → Dom (recursive tree with CSS attached)
    let dom = call_layout(
        app_data,
        layout_callback,
        window_state,
        fc_cache,
        active_route,
    );

    // Gate DOM tree logging on `log::debug!` (`AZ_LOG=debug`) rather than build profile.
    if log::log_enabled!(log::Level::Debug) {
        let mut debug_counter = 0;
        debug_print_dom(&dom, 0, &mut debug_counter);
    }

    // 2. Run Azul's full cascade: Dom → StyledDom This resolves ALL conditions (OS, theme,
    //    viewport, container, language) and produces computed styles per node.
    let styled_dom = StyledDom::create_from_dom(dom);

    log::debug!(
        "[azul-web] StyledDom cascade complete: {} nodes",
        styled_dom.node_data.as_ref().len(),
    );

    // 3. Walk the StyledDom: generate HTML structure + CSS rules from computed styles. The walk
    //    also collects every callback fn-pointer it sees, deduped by fn-ptr in mod.rs to produce
    //    the global CallbackWasm list.
    let mut ctx = RenderContext::new(files);

    // Collect bundled fonts as @font-face rules
    for named_font in bundled_fonts {
        let address = ctx.font_address(named_font);
        ctx.font_face_rules.push(format!(
            "@font-face {{ font-family: \"{}\"; src: url(\"{address}\"); }}",
            css_string(named_font.name.as_str()),
        ));
    }

    // Render the flat StyledDom arena into HTML, reading computed styles from the cache
    let body_html = ctx.render_styled_dom(&styled_dom);

    log::debug!(
        "[azul-web] Rendered {} nodes, {} with callbacks, {} CSS rules, {} images, {} fonts",
        ctx.node_counter,
        ctx.callback_count,
        ctx.css_rules.len(),
        ctx.images.len(),
        ctx.fonts.len(),
    );

    // 4. Generate preload hints for discovered callbacks (`/az/cb/...`) and layout (`/az/layout/...`),
    //    plus loader JS.
    let layout_cb_name = super::resolve_fn_ptr(layout_callback.cb as usize).name;
    let layout_cb_hash = super::fnv1a64_hex(layout_cb_name.as_bytes());
    let layout_preload_hint = format!(
        "<link rel=\"preload\" href=\"/az/layout/{}.{}.wasm\" as=\"fetch\" crossorigin>\n",
        layout_cb_name, layout_cb_hash,
    );
    let mut preload_hints = generate_preload_hints(mini_wasm, &ctx.callbacks);
    preload_hints.push_str(&layout_preload_hint);
    // The Phase-0 loader pulls every WASM URL from the HTML head hints, so it
    // takes no arguments. Revisit once M4 wires real per-callback module
    // preloading into the HTML head.
    let mut loader_js_content = super::loader_js::generate_loader_js();
    if ctx.needs_transient_dismiss_js {
        loader_js_content.push_str(TRANSIENT_DISMISS_JS);
    }

    // 5. Build stylesheet
    let stylesheet = build_stylesheet(&ctx);

    // Honor document metadata from the DOM (`<html lang>` / `<title>`); fall back
    // to sensible defaults when the app's DOM doesn't carry a <head>/<title>.
    let (dom_title, dom_lang) = extract_head_meta(&styled_dom);
    let page_title_esc = encode_text(dom_title.as_deref().unwrap_or("Azul Web App"));
    let page_lang_esc = encode_attribute(dom_lang.as_deref().unwrap_or("en"));

    let html = format!(
        r#"<!DOCTYPE html>
<html lang="{page_lang_esc}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{page_title_esc}</title>
{}
{}
<style>{}
{}
</style>
</head>
<body>
<div id="az-body">
{}
</div>
<script>
{}
</script>
</body>
</html>"#,
        preload_hints, hydrate_block, RESET_CSS, stylesheet, body_html, loader_js_content,
    );

    RenderOutput {
        html,
        images: ctx.images,
        fonts: ctx.fonts,
        callbacks: ctx.callbacks,
    }
}

/// Writes the block of the page that holds the state of the app, for the callbacks that run in the browser.
///
/// It holds the JSON that the app itself makes of its state, and never the memory of the state: that would tell every visitor addresses of
/// this program and the fields that the app left out of its JSON. A state that is one number needs no more than that. For any other the
/// app registers how to read its JSON back (`AZ_REFLECT_JSON` does both).
fn hydration_block(app_data: &RefAny) -> String {
    let json = match azul_layout::json::refany_serialize_to_json(app_data) {
        azul_core::json::OptionJson::Some(json) => json.to_string(),
        azul_core::json::OptionJson::None => String::from("null"),
    };
    let state = ClientState::of(app_data);
    // (the type is written as text: a number of JavaScript is too short for it)
    format!(
        r#"<script id="az-hydrate" type="application/json">{{"type_id":"{}","json":{},"size":{},"deserialize_fn":{}}}</script>"#,
        state.type_id,
        encode_script_json(&json),
        app_data.get_data_len(),
        state.deserialize_fn,
    )
}

/// The state's type and the function that reads it, as the lifted code of the browser knows them.
struct ClientState {
    type_id: u64,
    /// `0` when the lifted code has none.
    deserialize_fn: u64,
}

impl ClientState {
    /// The addresses of the lifted code, which tell nothing about the memory of this program.
    #[cfg(feature = "web-transpiler")]
    fn of(app_data: &RefAny) -> Self {
        let lifted = |native: usize| super::symbol_table::get().and_then(|table| table.native_to_synth(native)).map(|at| at as u64);
        let type_id = app_data.get_type_id();
        let native_deserializer = app_data.get_deserialize_fn();
        Self {
            type_id: lifted(type_id as usize).unwrap_or(type_id),
            deserialize_fn: if native_deserializer == 0 { 0 } else { lifted(native_deserializer).unwrap_or(0) },
        }
    }

    /// No code is lifted, so none runs in the browser.
    #[cfg(not(feature = "web-transpiler"))]
    fn of(_app_data: &RefAny) -> Self {
        Self { type_id: 0, deserialize_fn: 0 }
    }
}

/// Build the full CSS stylesheet from collected rules.
fn build_stylesheet(ctx: &RenderContext) -> String {
    let mut parts = Vec::new();
    for rule in &ctx.font_face_rules {
        parts.push(rule.clone());
    }
    for rule in &ctx.css_rules {
        parts.push(rule.clone());
    }
    encode_style(&parts.join("\n"))
}

/// A name for the inside of a `"..."` of CSS: a character that could end the string is written as its number, `"` as `\22 `.
fn css_string(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c == '"' || c == '\\' || c.is_control() {
            out.push_str(&format!("\\{:x} ", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// The number of a file of a page, for an address like `/az/img/104857600000000000`. `there` are the files that the page has
/// already, each with its number.
///
/// A server with several pages moves the numbers of a page: it adds how many files the pages before it have, and replaces
/// one address after the other in the text of the page. With the numbers 0, 1 and 2, moved by 2, the first address became
/// 2, and with the third one it was moved again, to the file of another page. So every number here has 18 digits, and two
/// numbers of a page are at least a million apart: none is the beginning of another one, and one that was moved is never
/// one that is still to be moved.
///
/// The number comes from the content, because a browser keeps the file of an address for a year: a file that changed gets
/// another address.
///
/// 18 digits need a system of 64 bits. No build of ours for 32 bits has this server.
fn file_number<'f>(data: &[u8], there: impl Iterator<Item = (usize, &'f [u8])> + Clone) -> usize {
    const APART: u64 = 1_000_000;
    const FIRST: u64 = 100_000_000_000;
    const PLACES: u64 = 900_000_000_000;
    let hash = data.iter().fold(super::FNV_OFFSET_BASIS, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(super::FNV_PRIME)
    });
    let mut place = hash % PLACES;
    loop {
        let number = ((FIRST + place) * APART) as usize;
        // by chance another file of the page can have it
        if there.clone().all(|(id, other)| id != number || other == data) {
            return number;
        }
        place = (place + 1) % PLACES;
    }
}

/// The address of a file that stands in the page itself.
fn data_url(content_type: &str, data: &[u8]) -> String {
    format!(
        "data:{content_type};base64,{}",
        azul_layout::callbacks::base64_encode(data)
    )
}

/// State accumulated during `StyledDom` -> HTML rendering.
struct RenderContext<'a> {
    files: Files<'a>,
    node_counter: usize,
    callback_count: usize,
    css_rules: Vec<String>,
    font_face_rules: Vec<String>,
    images: Vec<CollectedImage>,
    fonts: Vec<CollectedFont>,
    /// Callbacks discovered during the walk, paired with their `az_N` ID.
    /// Each entry's `callback` is the underlying `CoreCallback` (fn-ptr
    /// usize + optional ctx). Returned to the caller via `RenderOutput`.
    callbacks: Vec<DiscoveredCallback>,
    /// At least one `<transient-window dismiss=outside|escape>` was rendered:
    /// emit the page-level light-dismiss listener once.
    needs_transient_dismiss_js: bool,
}

impl<'a> RenderContext<'a> {
    fn new(files: Files<'a>) -> Self {
        Self {
            files,
            node_counter: 0,
            callback_count: 0,
            css_rules: Vec::new(),
            font_face_rules: Vec::new(),
            images: Vec::new(),
            fonts: Vec::new(),
            callbacks: Vec::new(),
            needs_transient_dismiss_js: false,
        }
    }

    /// Render the StyledDom (flat arena) into HTML, reading computed styles
    /// from the property cache. Uses a depth-first traversal of the node hierarchy.
    fn render_styled_dom(&mut self, styled_dom: &StyledDom) -> String {
        let node_data = styled_dom.node_data.as_ref();
        let hierarchy = styled_dom.node_hierarchy.as_container();
        let cache: &CssPropertyCache = &styled_dom.css_property_cache.ptr;

        if node_data.is_empty() {
            return String::new();
        }

        // The root is typically node 0 (or styled_dom.root)
        let root_id = styled_dom
            .root
            .into_crate_internal()
            .unwrap_or(NodeId::ZERO);
        self.render_node_recursive(root_id, node_data, hierarchy.internal, cache)
    }

    /// Recursively render a node and its children from the flat arena.
    fn render_node_recursive(
        &mut self,
        node_id: NodeId,
        node_data: &[NodeData],
        hierarchy: &[azul_core::styled_dom::NodeHierarchyItem],
        cache: &CssPropertyCache,
    ) -> String {
        let idx = node_id.index();
        if idx >= node_data.len() {
            return String::new();
        }

        let nd = &node_data[idx];

        // Document metadata (`<head>` and its `<title>`) is emitted into the real
        // `<head>` via extract_head_meta — never into the rendered `<body>`.
        if matches!(nd.node_type, NodeType::Head | NodeType::Title) {
            return String::new();
        }

        let az_id = self.node_counter;
        self.node_counter += 1;

        if let NodeType::Text(ref text) = nd.node_type {
            return encode_text(text.as_str());
        }

        let tag = match &nd.node_type {
            NodeType::Body | NodeType::Html | NodeType::Head => "div",
            other => node_type_to_html_tag(other),
        };
        let is_void = is_void_element(tag);

        let mut attrs = self.build_node_attrs(nd, az_id);
        if is_never_shown(&nd.node_type) {
            attrs.push_str(" hidden");
        }
        self.transient_window_attrs(nd, &mut attrs);
        self.collect_image(nd, &mut attrs);
        self.emit_css_from_cache(cache, idx, az_id);
        self.emit_callback_attrs(nd, az_id, &mut attrs);

        if is_void {
            return format!("<{}{}/>", tag, attrs);
        }

        let children_html = self.render_children(nd, node_id, idx, node_data, hierarchy, cache);
        format!("<{}{}>{}</{}>", tag, attrs, children_html, tag)
    }

    /// Build the HTML attribute string from a node's DOM attributes.
    fn build_node_attrs(&self, nd: &NodeData, az_id: usize) -> String {
        let mut classes = Vec::new();
        let mut html_attrs = Vec::new();

        for attr in nd.attributes().as_ref().iter() {
            let name = attr.name();
            if name == "id" {
                if let Some(id) = attr.as_id() {
                    html_attrs.push(format!("data-az-id=\"{}\"", encode_attribute(id)));
                }
            } else if name == "class" {
                if let Some(class) = attr.as_class() {
                    classes.push(encode_attribute(class));
                }
            } else if attr.is_boolean() {
                html_attrs.push(name.to_string());
            } else if name.to_ascii_lowercase().starts_with("data-az-") {
                // The loader finds the callbacks by these: only `emit_callback_attrs` writes them.
            } else {
                let value = attr.value();
                if let Some(value) = page_attribute(name, value.as_str()).filter(|value| !value.is_empty()) {
                    html_attrs.push(format!("{}=\"{}\"", name, encode_attribute(value)));
                }
            }
        }

        let mut attrs = format!(" id=\"az_{}\"", az_id);
        if !classes.is_empty() {
            attrs.push_str(&format!(" class=\"{}\"", classes.join(" ")));
        }
        for a in &html_attrs {
            attrs.push(' ');
            attrs.push_str(a);
        }
        attrs
    }

    /// Emits `<transient-window>` attributes and edge positioning CSS, enabling the page-level
    /// `dismiss=outside|escape` listener when needed.
    fn transient_window_attrs(&mut self, nd: &NodeData, attrs: &mut String) {
        let NodeType::TransientWindow(cfg) = &nd.node_type else {
            return;
        };
        use azul_core::transient::TransientAnchor;
        attrs.push_str(" class=\"az-transient-window\"");
        attrs.push_str(&format!(
            " data-open=\"{}\" data-anchor=\"{}\" data-dismiss=\"{}\"",
            cfg.open,
            cfg.anchor.as_str(),
            cfg.dismiss.as_str()
        ));
        // Edge placement overrides the UA `top: 100%` default; `Cursor` has
        // no cursor on a static page and falls back to "below".
        let edge = match cfg.anchor {
            TransientAnchor::Bottom | TransientAnchor::Cursor => "top:100%;left:0;",
            // The page's top layer: the whole viewport, above everything.
            TransientAnchor::Viewport => {
                "position:fixed;top:0;left:0;width:100vw;height:100vh;z-index:2147483000;"
            }
            // Dialog window: centered in the page's top layer.
            TransientAnchor::Dialog => {
                "position:fixed;top:50%;left:50%;transform:translate(-50%,-50%);\
                 z-index:2147483000;"
            }
            TransientAnchor::Top => "bottom:100%;top:auto;left:0;",
            TransientAnchor::Left => "right:100%;top:0;left:auto;",
            TransientAnchor::Right => "left:100%;top:0;",
        };
        let display = if cfg.open { "" } else { "display:none;" };
        attrs.push_str(&format!(" style=\"position:absolute;{edge}{display}\""));
        if cfg.dismiss != azul_core::transient::TransientDismiss::None {
            self.needs_transient_dismiss_js = true;
        }
    }

    /// If the node is an image, collect it and append the `src` attribute.
    fn collect_image(&mut self, nd: &NodeData, attrs: &mut String) {
        let NodeType::Image(ref img_ref) = nd.node_type else {
            return;
        };
        let image_ref: &ImageRef = img_ref.as_ref();
        let Some(raw_image) = image_ref.get_rawimage() else {
            return;
        };
        let (data, content_type) =
            match azul_layout::image::encode::encode_png(&raw_image).into_result() {
                Ok(encoded) => (encoded.into_library_owned_vec(), "image/png"),
                Err(_) => {
                    // Fallback to raw pixel bytes (rarely useful in a browser but
                    // avoids dropping the image entirely if PNG encoding fails).
                    let bytes = match raw_image.pixels {
                        azul_core::resources::RawImageData::U8(v) => v.into_library_owned_vec(),
                        _ => Vec::new(),
                    };
                    (bytes, "application/octet-stream")
                }
            };
        let address = self.image_address(data, content_type);
        attrs.push_str(&format!(" src=\"{address}\""));
    }

    /// The address of a picture for this page. A picture that the page shows twice has one address.
    fn image_address(&mut self, data: Vec<u8>, content_type: &'static str) -> String {
        let id = match self.files {
            Files::ToCollect => {
                let there = self.images.iter().map(|image| (image.id, image.data.as_slice()));
                let id = file_number(&data, there);
                if self.images.iter().all(|image| image.id != id) {
                    self.images.push(CollectedImage { id, data, content_type });
                }
                id
            }
            Files::Served { images, .. } => {
                match images.iter().find(|image| image.data == data) {
                    Some(image) => image.id,
                    None => return data_url(content_type, &data),
                }
            }
        };
        format!("/az/img/{id}")
    }

    /// The address of a font for this page, as [`Self::image_address`].
    fn font_address(&mut self, font: &azul_core::resources::NamedFont) -> String {
        let (data, content_type) = (font.bytes.as_ref(), "font/ttf");
        let id = match self.files {
            Files::ToCollect => {
                let there = self.fonts.iter().map(|font| (font.id, font.data.as_slice()));
                let id = file_number(data, there);
                if self.fonts.iter().all(|font| font.id != id) {
                    self.fonts.push(CollectedFont {
                        id,
                        name: font.name.as_str().to_string(),
                        data: data.to_vec(),
                        content_type,
                    });
                }
                id
            }
            Files::Served { fonts, .. } => match fonts.iter().find(|font| font.data == data) {
                Some(font) => font.id,
                None => return data_url(content_type, data),
            },
        };
        format!("/az/font/{id}")
    }

    /// Appends callback attributes (`data-az-cb`, `data-az-ev`, `data-az-wasm`) for server-side
    /// and client-side WASM event dispatch.
    fn emit_callback_attrs(&mut self, nd: &NodeData, az_id: usize, attrs: &mut String) {
        if nd.callbacks.as_ref().is_empty() {
            return;
        }
        self.callback_count += 1;
        attrs.push_str(&format!(" data-az-cb=\"{}\"", az_id));
        let Some(first_cb) = nd.callbacks.as_ref().first() else {
            return;
        };
        let ev_name = event_filter_to_js_name(&first_cb.event);
        attrs.push_str(&format!(" data-az-ev=\"{}\"", ev_name));
        let core_cb = first_cb.callback.clone();
        let sym = super::resolve_fn_ptr(core_cb.cb);
        let content_hash = super::fnv1a64_hex(sym.name.as_bytes());
        attrs.push_str(&format!(
            " data-az-wasm=\"/az/cb/{}.{}.wasm\"",
            sym.name, content_hash
        ));
        self.callbacks.push(DiscoveredCallback {
            node_idx: az_id as u32,
            name: sym.name,
            content_hash,
            callback: core_cb,
            fn_addr: sym.addr,
            fn_size: sym.size,
        });
    }

    /// Render inline text and child nodes via the arena hierarchy.
    fn render_children(
        &mut self,
        nd: &NodeData,
        node_id: NodeId,
        idx: usize,
        node_data: &[NodeData],
        hierarchy: &[azul_core::styled_dom::NodeHierarchyItem],
        cache: &CssPropertyCache,
    ) -> String {
        let mut children_html = String::new();

        if let Some(text) = node_type_inline_text(&nd.node_type) {
            children_html.push_str(&encode_text(text));
        }

        if let Some(first_child) = hierarchy.get(idx).and_then(|h| h.first_child_id(node_id)) {
            let mut child_id = first_child;
            loop {
                children_html
                    .push_str(&self.render_node_recursive(child_id, node_data, hierarchy, cache));
                match hierarchy
                    .get(child_id.index())
                    .and_then(|h| h.next_sibling_id())
                {
                    Some(next) => child_id = next,
                    None => break,
                }
            }
        }

        children_html
    }

    /// Emits base (`#az_N`) and interactive pseudo-state (`:hover`, `:focus`, etc.) CSS rules
    /// for a node from `cache`.
    fn emit_css_from_cache(&mut self, cache: &CssPropertyCache, node_idx: usize, az_id: usize) {
        // Base styles combine inheritable properties (`computed_values`) with normal-state
        // non-inherited properties (`cascaded_props`, `css_props`) in cascade order, resolving
        // `system:` color keywords to concrete values for browser CSS.
        let ctx = cache.dynamic_context.as_deref();
        let css_of = |p: &azul_css::props::property::CssProperty| {
            p.clone().resolve_system_colors(ctx).format_css()
        };
        let mut decls: Vec<String> = Vec::new();
        for slice in [
            cache.cascaded_props.get_slice(node_idx),
            cache.css_props.get_slice(node_idx),
        ] {
            for sp in slice {
                if sp.state == azul_css::dynamic_selector::PseudoStateType::Normal {
                    decls.push(css_of(&sp.property));
                }
            }
        }
        // `InheritedValues` is bucketed by value now, so a node's inherited
        // set is assembled by `values_for` (`get` became a per-property
        // lookup — `(node, prop_type)` — when the store changed shape).
        decls.extend(
            cache
                .computed_values
                .values_for(node_idx)
                .iter()
                .map(|(_t, p)| css_of(&p.property)),
        );
        if !decls.is_empty() {
            self.css_rules
                .push(format!("#az_{} {{ {} }}", az_id, decls.join(" ")));
        }

        // Interactive pseudo-state rules from the css_props cache
        // (these are properties that differ based on :hover, :focus, :active, etc.)
        let props_slice = cache.css_props.get_slice(node_idx);
        if !props_slice.is_empty() {
            let mut pseudo_groups: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
            for sp in props_slice.iter() {
                if let Some(css_pseudo) = pseudo_state_to_css(&sp.state) {
                    pseudo_groups
                        .entry(css_pseudo)
                        .or_default()
                        .push(css_of(&sp.property));
                }
                // Normal state properties are already in computed_values, skip them here
            }
            for (pseudo, decls) in pseudo_groups {
                self.css_rules
                    .push(format!("#az_{}{} {{ {} }}", az_id, pseudo, decls.join(" ")));
            }
        }
    }
}

/// Convert a PseudoStateType to a CSS pseudo-class string.
/// Returns None for Normal (those are in computed_values, not pseudo rules).
fn pseudo_state_to_css(state: &PseudoStateType) -> Option<&'static str> {
    match state {
        PseudoStateType::Normal => None, // base styles handled by computed_values
        PseudoStateType::Hover => Some(":hover"),
        PseudoStateType::Active => Some(":active"),
        PseudoStateType::Focus => Some(":focus"),
        PseudoStateType::FocusVisible => Some(":focus-visible"),
        PseudoStateType::FocusWithin => Some(":focus-within"),
        PseudoStateType::Disabled => Some(":disabled"),
        PseudoStateType::CheckedTrue => Some(":checked"),
        PseudoStateType::Visited => Some(":visited"),
        PseudoStateType::Dragging => Some(":active"), // closest CSS equivalent
        _ => None,
    }
}

/// Call the layout callback to produce a Dom tree.
fn call_layout(
    app_data: &RefAny,
    layout_callback: &LayoutCallback,
    window_state: &FullWindowState,
    fc_cache: &Arc<FcFontCache>,
    active_route: Option<&RouteMatch>,
) -> Dom {
    let image_cache = ImageCache::default();
    let gl_context = OptionGlContextPtr::None;
    let system_style = Arc::new(SystemStyle::default());
    // What `LayoutCallbackInfo::get_locale` / `is_rtl` answer: the (default)
    // system language - the web target has no OS locale to read.
    let locale = system_style.language.id.clone();
    let text_direction = if system_style.language.is_rtl {
        azul_core::callbacks::TextDirection::RightToLeft
    } else {
        azul_core::callbacks::TextDirection::LeftToRight
    };

    let ref_data = LayoutCallbackInfoRefData {
        locale: &locale,
        accessed_locale: core::cell::Cell::new(false),
        accessed_text_direction: core::cell::Cell::new(false),
        text_direction,
        image_cache: &image_cache,
        gl_context: &gl_context,
        system_fonts: fc_cache.as_ref(),
        // The web target has no app-level font manager to hand over.
        registered_fonts: None,
        localizer: None,
        system_style,
        active_route,
        // Web target: no OS monitor enumeration.
        monitors: azul_core::window::MonitorVec::from_const_slice(&[]),
        // The web target has no system bars to avoid.
        safe_area: azul_css::system::SafeAreaInsets::default(),
        display_features: azul_core::display_features::DisplayFeatures::none(),
        // Browser pages cannot register system-wide hotkeys.
        global_hotkeys: azul_core::global_hotkey::GlobalHotkeyInfoVec::from_const_slice(&[]),
        window_id: &window_state.window_id,
    };

    let info =
        LayoutCallbackInfo::new(&ref_data, window_state.size.clone(), window_state.mode);
    // The page this DOM is built for, for the widgets whose structure depends
    // on its width (the ribbon scales a tab that does not fit down to it).
    let _window_scope = azul_core::callbacks::WindowSizeScope::enter(window_state.size.dimensions);
    // `invoke` hands the host-invoker thunk its host handle (through
    // `info.get_ctx()`); calling `cb` directly would return the kind's
    // default (empty body).
    layout_callback.invoke(app_data.clone(), info)
}

/// Debug-print the DOM tree structure at startup.
fn debug_print_dom(dom: &Dom, depth: usize, counter: &mut usize) {
    let indent = "  ".repeat(depth);
    let node_id = *counter;
    *counter += 1;
    let node_data = &dom.root;

    let tag = node_type_to_html_tag(&node_data.node_type);
    // Field rename: NodeData.css_props was replaced by NodeData.style
    // (an azul_css::css::Css value) when the per-node style storage was
    // unified. `.style.css_rules` is the corresponding rule list.
    let css_count = node_data.style.rules.as_ref().len();
    let cb_count = node_data.callbacks.as_ref().len();
    let attr_count = node_data.attributes().as_ref().len();

    let mut extras = Vec::new();
    if css_count > 0 {
        extras.push(format!("{} css rules", css_count));
    }
    if cb_count > 0 {
        extras.push(format!("{} callbacks", cb_count));
    }
    if attr_count > 0 {
        extras.push(format!("{} attrs", attr_count));
    }

    let extras_str = if extras.is_empty() {
        String::new()
    } else {
        format!(" ({})", extras.join(", "))
    };

    if let NodeType::Text(ref text) = node_data.node_type {
        let preview: String = text.as_str().chars().take(40).collect();
        log::debug!("[azul-web]   {}[{}] #text \"{}\"", indent, node_id, preview);
    } else {
        log::debug!(
            "[azul-web]   {}[{}] <{}>{}",
            indent, node_id, tag, extras_str
        );
    }

    for rule_block in node_data.style.rules.as_ref().iter() {
        // CSS rule blocks now hold declaration lists, not flat per-node
        // property entries. Print the count rather than each property to
        // keep this debug emit compact.
        log::debug!(
            "[azul-web]   {}  rule: {} declaration(s)",
            indent,
            rule_block.declarations.as_ref().len()
        );
    }

    for child in dom.children.as_ref().iter() {
        debug_print_dom(child, depth + 1, counter);
    }
}

/// Generates `<link rel="preload">` hints for `mini.wasm` and each unique discovered callback.
fn generate_preload_hints(mini_wasm: &[u8], discovered: &[DiscoveredCallback]) -> String {
    let mut hints = String::new();
    if !mini_wasm.is_empty() {
        let hash = content_hash(mini_wasm);
        hints.push_str(&format!(
            "<link rel=\"preload\" href=\"/az/mini.{}.wasm\" as=\"fetch\" crossorigin>\n",
            hash
        ));
    }
    // Dedupe by content_hash (which is fnv1a64(name)) so a callback bound
    // to multiple nodes still only gets one preload hint.
    let mut seen: BTreeMap<String, ()> = BTreeMap::new();
    for cb in discovered {
        if seen.insert(cb.content_hash.clone(), ()).is_some() {
            continue;
        }
        hints.push_str(&format!(
            "<link rel=\"preload\" href=\"/az/cb/{}.{}.wasm\" as=\"fetch\" crossorigin>\n",
            cb.name, cb.content_hash
        ));
    }
    hints
}

/// FNV-1a 64-bit content hash for cache-busting URLs. Thin wrapper over
/// `super::fnv1a64_hex` so the existing call site keeps reading naturally.
fn content_hash(data: &[u8]) -> String {
    super::fnv1a64_hex(data)
}

/// Scans the DOM for document-level metadata that belongs in `<head>`: the
/// `<title>` text (a `NodeType::Title` node's first text child) and the `lang`
/// attribute on the root `NodeType::Html` node. Either may be absent.
fn extract_head_meta(styled_dom: &StyledDom) -> (Option<String>, Option<String>) {
    let node_data = styled_dom.node_data.as_ref();
    let hierarchy = styled_dom.node_hierarchy.as_container();
    let mut title = None;
    let mut lang = None;

    for (idx, nd) in node_data.iter().enumerate() {
        match &nd.node_type {
            NodeType::Html => {
                for attr in nd.attributes().as_ref().iter() {
                    if attr.name() == "lang" {
                        let v = attr.value();
                        if !v.as_str().is_empty() {
                            lang = Some(v.as_str().to_string());
                        }
                    }
                }
            }
            NodeType::Title => {
                let node_id = NodeId::new(idx);
                if let Some(child) = hierarchy
                    .internal
                    .get(idx)
                    .and_then(|h| h.first_child_id(node_id))
                {
                    if let Some(NodeType::Text(s)) =
                        node_data.get(child.index()).map(|c| &c.node_type)
                    {
                        title = Some(s.as_str().to_string());
                    }
                }
            }
            _ => {}
        }
        if title.is_some() && lang.is_some() {
            break;
        }
    }

    (title, lang)
}

/// Whether the text of an element is code or a description, which a window does not show either.
fn is_never_shown(node_type: &NodeType) -> bool {
    matches!(
        node_type,
        NodeType::Script | NodeType::Style | NodeType::SvgScript | NodeType::SvgStyle | NodeType::SvgMetadata | NodeType::SvgDesc
    )
}

/// Map NodeType to HTML tag name. An element that brings code or another page with it, or changes the whole page (`script`, `style`,
/// `base`, `meta`, `link`, `object`, `embed`), is written as a plain box: it can come from someone else, for example in a mail that the app
/// shows. The styles are in the cascade already.
fn node_type_to_html_tag(node_type: &NodeType) -> &'static str {
    match node_type {
        NodeType::Html => "html",
        NodeType::Head => "head",
        NodeType::Body => "body",
        NodeType::Div => "div",
        NodeType::P => "p",
        NodeType::Article => "article",
        NodeType::Section => "section",
        NodeType::Nav => "nav",
        NodeType::Aside => "aside",
        NodeType::Header => "header",
        NodeType::Footer => "footer",
        NodeType::Main => "main",
        NodeType::Figure => "figure",
        NodeType::FigCaption => "figcaption",
        NodeType::H1 => "h1",
        NodeType::H2 => "h2",
        NodeType::H3 => "h3",
        NodeType::H4 => "h4",
        NodeType::H5 => "h5",
        NodeType::H6 => "h6",
        NodeType::Br => "br",
        NodeType::Hr => "hr",
        NodeType::Pre => "pre",
        NodeType::BlockQuote => "blockquote",
        NodeType::Address => "address",
        NodeType::Details => "details",
        NodeType::Summary => "summary",
        NodeType::Dialog => "dialog",
        NodeType::Ul => "ul",
        NodeType::Ol => "ol",
        NodeType::Li => "li",
        NodeType::Dl => "dl",
        NodeType::Dt => "dt",
        NodeType::Dd => "dd",
        NodeType::Menu => "menu",
        NodeType::MenuItem => "menuitem",
        NodeType::Dir => "dir",
        NodeType::Table => "table",
        NodeType::Caption => "caption",
        NodeType::THead => "thead",
        NodeType::TBody => "tbody",
        NodeType::TFoot => "tfoot",
        NodeType::Tr => "tr",
        NodeType::Th => "th",
        NodeType::Td => "td",
        NodeType::ColGroup => "colgroup",
        NodeType::Col => "col",
        NodeType::Form => "form",
        NodeType::FieldSet => "fieldset",
        NodeType::Legend => "legend",
        NodeType::Label => "label",
        NodeType::Input => "input",
        NodeType::Button => "button",
        NodeType::Select => "select",
        NodeType::OptGroup => "optgroup",
        NodeType::SelectOption => "option",
        NodeType::TextArea => "textarea",
        NodeType::Output => "output",
        NodeType::Progress => "progress",
        NodeType::Meter => "meter",
        NodeType::DataList => "datalist",
        NodeType::Span => "span",
        NodeType::A => "a",
        NodeType::Em => "em",
        NodeType::Strong => "strong",
        NodeType::B => "b",
        NodeType::I => "i",
        NodeType::U => "u",
        NodeType::S => "s",
        NodeType::Mark => "mark",
        NodeType::Del => "del",
        NodeType::Ins => "ins",
        NodeType::Code => "code",
        NodeType::Samp => "samp",
        NodeType::Kbd => "kbd",
        NodeType::Var => "var",
        NodeType::Cite => "cite",
        NodeType::Dfn => "dfn",
        NodeType::Abbr => "abbr",
        NodeType::Acronym => "acronym",
        NodeType::Q => "q",
        NodeType::Time => "time",
        NodeType::Sub => "sub",
        NodeType::Sup => "sup",
        NodeType::Small => "small",
        NodeType::Big => "big",
        NodeType::Bdo => "bdo",
        NodeType::Bdi => "bdi",
        NodeType::Wbr => "wbr",
        NodeType::Ruby => "ruby",
        NodeType::Rt => "rt",
        NodeType::Rtc => "rtc",
        NodeType::Rp => "rp",
        NodeType::Data => "data",
        NodeType::Canvas => "canvas",
        NodeType::Audio => "audio",
        NodeType::Video => "video",
        NodeType::Source => "source",
        NodeType::Track => "track",
        NodeType::Map => "map",
        NodeType::Area => "area",
        NodeType::Image(_) => "img",
        NodeType::Svg => "svg",
        NodeType::SvgG => "g",
        NodeType::SvgDefs => "defs",
        NodeType::SvgSymbol => "symbol",
        NodeType::SvgUse => "use",
        NodeType::SvgSwitch => "switch",
        NodeType::SvgPath => "path",
        NodeType::SvgCircle => "circle",
        NodeType::SvgRect => "rect",
        NodeType::SvgEllipse => "ellipse",
        NodeType::SvgLine => "line",
        NodeType::SvgPolygon => "polygon",
        NodeType::SvgPolyline => "polyline",
        NodeType::SvgText => "text",
        NodeType::SvgTspan => "tspan",
        NodeType::SvgTextPath => "textPath",
        NodeType::SvgLinearGradient => "linearGradient",
        NodeType::SvgRadialGradient => "radialGradient",
        NodeType::SvgStop => "stop",
        NodeType::SvgPattern => "pattern",
        NodeType::SvgClipPathElement => "clipPath",
        NodeType::SvgMask => "mask",
        NodeType::SvgFilter => "filter",
        NodeType::SvgImage(_) => "image",
        NodeType::SvgForeignObject => "foreignObject",
        NodeType::SvgTitle => "title",
        NodeType::SvgA => "a",
        NodeType::SvgMarker => "marker",
        NodeType::Title => "title",
        NodeType::Before | NodeType::After | NodeType::Marker | NodeType::Placeholder => "span",
        NodeType::Text(_) => "span",
        NodeType::VirtualView => "div",
        NodeType::Icon(_) => "span",
        _ => "div",
    }
}

fn node_type_inline_text(node_type: &NodeType) -> Option<&str> {
    match node_type {
        NodeType::Text(s) => Some(s.as_str()),
        _ => None,
    }
}

fn is_void_element(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

fn event_filter_to_js_name(event: &azul_core::events::EventFilter) -> &'static str {
    use azul_core::events::{EventFilter, FocusEventFilter, HoverEventFilter, WindowEventFilter};
    match event {
        EventFilter::Hover(h) => match h {
            HoverEventFilter::MouseUp => "click",
            HoverEventFilter::MouseDown => "mousedown",
            HoverEventFilter::MouseOver => "mouseover",
            HoverEventFilter::MouseMove => "mousemove",
            HoverEventFilter::MouseLeave => "mouseleave",
            HoverEventFilter::MouseEnter => "mouseenter",
            HoverEventFilter::RightMouseUp => "contextmenu",
            HoverEventFilter::Scroll => "scroll",
            HoverEventFilter::TextInput => "input",
            HoverEventFilter::VirtualKeyDown => "keydown",
            HoverEventFilter::VirtualKeyUp => "keyup",
            _ => "click",
        },
        EventFilter::Focus(f) => match f {
            FocusEventFilter::FocusReceived => "focus",
            FocusEventFilter::FocusLost => "blur",
            // The browser applies the edit before `input` fires, so the web
            // backend cannot tell the pre-commit `TextInput` from the
            // post-commit `TextChanged`: both listen to the same event.
            FocusEventFilter::TextInput | FocusEventFilter::TextChanged => "input",
            FocusEventFilter::VirtualKeyDown => "keydown",
            FocusEventFilter::VirtualKeyUp => "keyup",
            _ => "click",
        },
        // Window-filter events dispatch by broadcast in `AzStartup_dispatchEvent` using these names.
        EventFilter::Window(w) => match w {
            WindowEventFilter::Resized => "resize",
            WindowEventFilter::Scroll => "scroll",
            // `MouseOver` maps to DOM `mouseover` (entry); movement maps to `MouseMove`.
            WindowEventFilter::MouseOver => "mouseover",
            WindowEventFilter::MouseMove => "mousemove",
            WindowEventFilter::MouseDown | WindowEventFilter::LeftMouseDown => "mousedown",
            WindowEventFilter::MouseUp | WindowEventFilter::LeftMouseUp => "mouseup",
            WindowEventFilter::RightMouseUp => "contextmenu",
            WindowEventFilter::MouseEnter => "mouseenter",
            WindowEventFilter::MouseLeave => "mouseleave",
            WindowEventFilter::TextInput => "input",
            WindowEventFilter::VirtualKeyDown => "keydown",
            WindowEventFilter::VirtualKeyUp => "keyup",
            WindowEventFilter::FocusReceived => "focus",
            WindowEventFilter::FocusLost => "blur",
            // Pointer-lock events synthesized by the JS loader from `pointerlockchange` and locked
            // `pointermove` deltas; names must match `azEvNameToKind` in `loader_js.rs`.
            WindowEventFilter::RawMouseMotion => "rawmousemotion",
            WindowEventFilter::PointerLockChange => "pointerlockchange",
            _ => "click",
        },
        _ => "click",
    }
}


const RESET_CSS: &str = r#"
*, *::before, *::after { box-sizing: border-box; margin: 0; padding: 0; }
html, body { width: 100%; height: 100%; }
.az-transient-window[data-open="false"] { display: none; }
"#;

/// Light-dismiss JS listener for `<transient-window>` matching `common::transient` rules
/// (`dismiss=outside|outside-only|escape`).
const TRANSIENT_DISMISS_JS: &str = r#"
(function(){
  function openPopups(){return Array.prototype.slice.call(document.querySelectorAll('.az-transient-window[data-open="true"]'));}
  function close(el){el.setAttribute('data-open','false');el.style.display='none';el.dispatchEvent(new CustomEvent('az-dismissed',{bubbles:true}));}
  document.addEventListener('pointerdown',function(e){
    openPopups().forEach(function(el){
      var dm=el.getAttribute('data-dismiss');if(dm!=='outside'&&dm!=='outside-only')return;
      if(el.contains(e.target))return;
      var anchor=el.parentElement;
      if(anchor&&anchor.contains(e.target)){
        var n=e.target,inOther=false;
        while(n&&n!==anchor){if(n.classList&&n.classList.contains('az-transient-window')){inOther=true;break;}n=n.parentElement;}
        if(!inOther)return;
      }
      close(el);
    });
  },true);
  document.addEventListener('keydown',function(e){
    if(e.key!=='Escape')return;
    openPopups().forEach(function(el){var d=el.getAttribute('data-dismiss');if(d==='outside'||d==='escape')close(el);});
  });
})();
"#;
