//! `"system"` icon pack loading freedesktop theme SVGs into live DOM subtrees at startup.
//!
//! Resolves `SystemStyle::linux.icon_theme`, substitutes GTK symbolic `#bebebe`, `.ColorScheme-*`
//! rules, `currentColor`, and `<use>` references against the detected palette tint, and registers
//! icons under `"system"` (accessible bare as `arrow-right` or qualified as `system:arrow-right`).

use azul_core::icon::IconProviderHandle;
use azul_css::{props::basic::color::ColorU, system::SystemStyle};

use crate::desktop::platform_settings::PlatformEnv;

/// Standard widget indicator icons probed at startup (kept minimal to limit startup I/O and SVG parsing).
const WANTED: &[&str] = &[
    // Indicators: submenu arrows, drop-down chevrons, tree expanders,
    // spinner steppers. Four shapes cover all of them.
    "arrow-up",
    "arrow-down",
    "arrow-left",
    "arrow-right",
    // A menu's checked mark and a checkbox's tick.
    "checkmark",
    "dialog-ok",
    // Close affordances: a toast's dismiss, an alert's x, a CSD close button.
    "window-close",
    "dialog-close",
    // Navigation, for back/forward affordances.
    "go-previous",
    "go-next",
    // Steppers on a number input.
    "list-add",
    "list-remove",
    // A search field's magnifier and a hamburger.
    "edit-find",
    "application-menu",
    // CSD window controls -- the most visible icons in the window.
    "window-minimize",
    "window-maximize",
    "window-restore",
];

/// Default nominal pixel size for `scalable` / `symbolic` directories without an explicit numeric size.
const SCALABLE_NOMINAL_PX: u32 = 16;

/// Returns candidate icon directories paired with their nominal pixel size (most specific first).
fn icon_theme_dirs(theme: &str, home: &str) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    for root in [
        alloc::format!("{home}/.local/share/icons"),
        alloc::format!("{home}/.icons"),
        "/usr/share/icons".to_string(),
        "/usr/local/share/icons".to_string(),
    ] {
        // Search both `{theme}/actions/{size}` (Breeze) and `{theme}/{size}/actions` (Adwaita),
        // including `symbolic` and `scalable` (Mint-Y only ships SVGs under `actions/symbolic`).
        for (size, nominal) in [
            ("16", 16),
            ("16x16", 16),
            ("22", 22),
            ("22x22", 22),
            ("24", 24),
            ("24x24", 24),
            ("symbolic", SCALABLE_NOMINAL_PX),
            ("scalable", SCALABLE_NOMINAL_PX),
        ] {
            out.push((alloc::format!("{root}/{theme}/actions/{size}"), nominal));
            out.push((alloc::format!("{root}/{theme}/{size}/actions"), nominal));
        }
    }
    out
}

/// GNOME/Adwaita fallback icon names for freedesktop/Breeze canonical names in [`WANTED`].
fn icon_name_aliases(name: &str) -> &'static [&'static str] {
    match name {
        "arrow-up" => &["go-up", "pan-up"],
        "arrow-down" => &["go-down", "pan-down"],
        "arrow-left" => &["go-previous", "pan-start", "pan-left"],
        "arrow-right" => &["go-next", "pan-end", "pan-right"],
        "checkmark" => &["object-select", "emblem-ok", "checkbox-checked"],
        "dialog-ok" => &["emblem-ok", "object-select", "gtk-ok"],
        "dialog-close" => &["window-close", "gtk-close"],
        "application-menu" => &["open-menu", "view-more", "gtk-menu"],
        "edit-find" => &["system-search"],
        "window-restore" => &["view-restore"],
        _ => &[],
    }
}

/// Where the icons of one theme are looked for: its `Inherits=` chain and, for each theme of the chain, those of its
/// directories (`icon_theme_dirs`) that exist, in the order of the search.
///
/// Made once for all the icons of the pack. Each icon used to make its own: the chain again (the `index.theme` files read
/// again) and the 64 directories of every theme of it opened for two file names each, of which a theme has two or three
/// (a failed open each: thousands of them before the first frame, 40-80 ms on a Linux runner).
struct ThemeSearch {
    /// One entry for each theme of the chain, the theme itself first: its existing directories with their nominal sizes.
    dirs: Vec<Vec<(String, u32)>>,
}

impl ThemeSearch {
    fn new(theme: &str, home: &str) -> Self {
        // Walk the full breadth-first `Inherits=` chain (bounded and cycle-checked) because child
        // themes like Mint-Y-Sand rely on secondary ancestors like Adwaita.
        let mut chain = alloc::vec![theme.to_string()];
        let mut seen = alloc::vec![theme.to_ascii_lowercase()];
        let mut cursor = 0usize;
        while cursor < chain.len() && chain.len() < 16 {
            let step = chain[cursor].clone();
            cursor += 1;
            for parent in icon_theme_parents(&step, home) {
                let key = parent.to_ascii_lowercase();
                if seen.contains(&key) {
                    continue;
                }
                seen.push(key);
                chain.push(parent);
            }
        }
        let dirs = chain
            .iter()
            .map(|step| {
                icon_theme_dirs(step, home)
                    .into_iter()
                    .filter(|(dir, _)| std::path::Path::new(dir).is_dir())
                    .collect()
            })
            .collect();
        Self { dirs }
    }

    /// `(svg_bytes, nominal_px, is_symbolic)` of the icon `name` across the chain; `is_symbolic`
    /// controls placeholder palette substitution in `recolour_symbolic_palette`.
    fn read(&self, name: &str) -> Option<(Vec<u8>, u32, bool)> {
        // The canonical name first, everywhere, before any alias: a theme that
        // ships `checkmark` must win over one further down the chain that only
        // has `object-select`.
        for candidate in core::iter::once(name).chain(icon_name_aliases(name).iter().copied()) {
            for dirs in &self.dirs {
                for (dir, nominal) in dirs {
                    // Probe both `<name>.svg` and `<name>-symbolic.svg` (symbolic flag if filename or dir is symbolic).
                    for file in [
                        alloc::format!("{dir}/{candidate}.svg"),
                        alloc::format!("{dir}/{candidate}-symbolic.svg"),
                    ] {
                        if let Ok(bytes) = std::fs::read(&file) {
                            let symbolic =
                                file.ends_with("-symbolic.svg") || dir.contains("/symbolic");
                            return Some((bytes, *nominal, symbolic));
                        }
                    }
                }
            }
        }
        None
    }
}

/// Every entry of a theme's `Inherits=` line, in order.
fn icon_theme_parents(theme: &str, home: &str) -> Vec<String> {
    for root in [
        alloc::format!("{home}/.local/share/icons"),
        alloc::format!("{home}/.icons"),
        "/usr/share/icons".to_string(),
        "/usr/local/share/icons".to_string(),
    ] {
        let Ok(text) = std::fs::read_to_string(alloc::format!("{root}/{theme}/index.theme")) else {
            continue;
        };
        for line in text.lines() {
            if let Some(rest) = line.trim().strip_prefix("Inherits=") {
                return rest
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(alloc::string::ToString::to_string)
                    .collect();
            }
        }
    }
    Vec::new()
}

/// The first entry of a theme's `Inherits=` line, if it has one.
#[allow(dead_code)]
fn icon_theme_parent(theme: &str, home: &str) -> Option<String> {
    for root in [
        alloc::format!("{home}/.local/share/icons"),
        "/usr/share/icons".to_string(),
    ] {
        let Ok(text) = std::fs::read_to_string(alloc::format!("{root}/{theme}/index.theme")) else {
            continue;
        };
        for line in text.lines() {
            if let Some(rest) = line.trim().strip_prefix("Inherits=") {
                if let Some(first) = rest.split(',').next() {
                    let first = first.trim();
                    if !first.is_empty() && first != theme {
                        return Some(first.to_string());
                    }
                }
            }
        }
    }
    None
}

/// Recursion depth limit when inlining `<use href="#id">` references in untrusted theme SVGs.
const MAX_REFERENCE_DEPTH: usize = 8;

/// Pre-resolves SVG references so the resulting markup renders standalone as a DOM subtree:
/// - Inlines `<use href="#id">` up to [`MAX_REFERENCE_DEPTH`]
/// - Rewrites `.ColorScheme-Text` to `tint` while keeping semantic classes (`NegativeText`, etc.)
/// - Replaces unclassed `currentColor` with `tint` and strips classed `currentColor` inline attrs
/// - Leaves `url(#gradient)` intact for DOM gradient rendering (`SvgNodeData`).
fn resolve_svg_references(svg: &[u8], tint: ColorU) -> Vec<u8> {
    let Ok(text) = core::str::from_utf8(svg) else {
        return svg.to_vec();
    };
    let hex = hex_of(tint);
    let classes = color_scheme_classes(text, &hex);
    let inlined = inline_use_elements(text, MAX_REFERENCE_DEPTH);
    let recoloured = rewrite_color_scheme_rules(&inlined, &classes);
    resolve_current_color(&recoloured, &classes, &hex).into_bytes()
}

/// Rewrites `.ColorScheme-* { color: ... }` rules to `fill` rules (with `ColorScheme-Text` set
/// to `tint`), keeping CSS rules intact so `:hover`/`:focus` overrides work via cascade.
fn rewrite_color_scheme_rules(text: &str, classes: &[(String, String)]) -> String {
    let mut out = text.to_string();
    for (name, value) in classes {
        // Rewrite the first `.<name> { ... color: <old> ... }` block in place.
        let Some(class_at) = out.find(&alloc::format!(".{name}")) else {
            continue;
        };
        let Some(brace) = out[class_at..].find('{') else {
            continue;
        };
        let block_start = class_at + brace;
        let Some(color_at) = out[block_start..].find("color:") else {
            continue;
        };
        let decl_start = block_start + color_at;
        let after = &out[decl_start + "color:".len()..];
        let decl_end = decl_start + "color:".len() + after.find(';').unwrap_or(after.len());
        out.replace_range(decl_start..decl_end, &alloc::format!("fill:{value}"));
    }
    out
}

/// GTK symbolic foreground placeholder (`#bebebe`), substituted with `tint` for symbolic trees
/// only; semantic colors (`#4e9a06`, `#f57900`, `#cc0000`) and full-color icons stay intact.
const SYMBOLIC_FOREGROUND: &str = "#bebebe";

fn recolour_symbolic_palette(svg: &[u8], tint: ColorU) -> Vec<u8> {
    let Ok(text) = core::str::from_utf8(svg) else {
        return svg.to_vec();
    };
    let hex = hex_of(tint);
    // Case-insensitively, because `#BEBEBE` is the same placeholder.
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest
        .to_ascii_lowercase()
        .find(SYMBOLIC_FOREGROUND)
    {
        out.push_str(&rest[..at]);
        out.push_str(&hex);
        rest = &rest[at + SYMBOLIC_FOREGROUND.len()..];
    }
    out.push_str(rest);
    out.into_bytes()
}

fn hex_of(c: ColorU) -> String {
    alloc::format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

/// Extracts `.ColorScheme-*` class colors from `<style>`, repointing `ColorScheme-Text` to `tint_hex`
/// while preserving semantic colors such as `NegativeText`.
fn color_scheme_classes(text: &str, tint_hex: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(dot) = rest.find(".ColorScheme-") {
        rest = &rest[dot + 1..];
        let Some(brace) = rest.find('{') else { break };
        let name = rest[..brace].trim().to_string();
        let Some(color_at) = rest[brace..].find("color:") else {
            continue;
        };
        let after = &rest[brace + color_at + "color:".len()..];
        let end = after.find(';').unwrap_or(after.len());
        let value = after[..end].trim().to_string();
        let value = if name == "ColorScheme-Text" {
            tint_hex.to_string()
        } else {
            value
        };
        out.push((name, value));
    }
    out
}

/// Resolves `currentColor` per element based on its `class` (falling back to `tint_hex`).
fn resolve_current_color(text: &str, classes: &[(String, String)], tint_hex: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        rest = &rest[open..];
        let end = rest.find('>').map_or(rest.len(), |e| e + 1);
        let (tag, after) = rest.split_at(end);
        if element_color(tag, classes).is_some() {
            // Strip inline `currentColor` so the class rule controls paint and `:hover` can override it.
            out.push_str(&strip_current_color_declarations(tag));
        } else {
            // Unclassed element: substitute `currentColor` with the palette tint directly.
            out.push_str(&tag.replace("currentColor", tint_hex));
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Drop `fill:currentColor` / `fill="currentColor"` (and the stroke forms)
/// from one element's markup, leaving its class rule to supply the paint.
fn strip_current_color_declarations(tag: &str) -> String {
    let mut out = tag.to_string();
    for property in ["fill", "stroke"] {
        for spelling in [
            alloc::format!("{property}:currentColor;"),
            alloc::format!("{property}:currentColor"),
            alloc::format!("{property}=\"currentColor\""),
            alloc::format!("{property}='currentColor'"),
        ] {
            out = out.replace(&spelling, "");
        }
    }
    out
}

/// Returns the color resolved from an element's `class` attribute.
fn element_color(tag: &str, classes: &[(String, String)]) -> Option<String> {
    let class_at = tag.find("class=")?;
    let after = &tag[class_at + "class=".len()..];
    let quote = after.chars().next()?;
    let rest = after.get(1..)?;
    let end = rest.find(quote)?;
    let names = &rest[..end];
    names
        .split_whitespace()
        .find_map(|n| classes.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone()))
}

/// Inlines `<use href="#id">` elements up to `depth` levels while the full SVG document is in scope.
fn inline_use_elements(text: &str, depth: usize) -> String {
    if depth == 0 || !text.contains("<use") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut substituted = false;
    while let Some(at) = rest.find("<use") {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.find('>').map_or(rest.len(), |e| e + 1);
        let (tag, after) = rest.split_at(end);
        match referenced_id(tag).and_then(|id| element_with_id(text, &id)) {
            Some(target) => {
                out.push_str(&target);
                substituted = true;
            }
            // Drop dangling `<use>` references.
            None => {}
        }
        rest = after;
    }
    out.push_str(rest);
    if substituted {
        // The injected element may itself contain a `<use>`.
        return inline_use_elements(&out, depth - 1);
    }
    out
}

/// The `#id` a `<use>` tag points at, from `href` or `xlink:href`.
fn referenced_id(tag: &str) -> Option<String> {
    for key in ["xlink:href=", "href="] {
        let Some(at) = tag.find(key) else { continue };
        let after = &tag[at + key.len()..];
        let quote = after.chars().next()?;
        let rest = after.get(1..)?;
        let end = rest.find(quote)?;
        if let Some(id) = rest[..end].strip_prefix('#') {
            return Some(id.to_string());
        }
    }
    None
}

/// Extracts the full XML subtree for `id` using tag-depth scanning (assumes theme XML is well-formed).
fn element_with_id(text: &str, id: &str) -> Option<String> {
    let needle = alloc::format!("id=\"{id}\"");
    let at = text.find(&needle)?;
    let start = text[..at].rfind('<')?;
    let rest = &text[start..];
    let first_end = rest.find('>')?;
    // Self-closing: the element IS the tag.
    if rest[..first_end].ends_with('/') {
        return Some(rest[..=first_end].to_string());
    }
    let tag_name: String = rest[1..]
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == ':' || *c == '-')
        .collect();
    let open = alloc::format!("<{tag_name}");
    let close = alloc::format!("</{tag_name}>");
    let mut depth = 1usize;
    let mut cursor = first_end + 1;
    while depth > 0 {
        let next_open = rest[cursor..].find(&open).map(|i| cursor + i);
        let next_close = rest[cursor..].find(&close).map(|i| cursor + i)?;
        match next_open {
            Some(o) if o < next_close => {
                depth += 1;
                cursor = o + open.len();
            }
            _ => {
                depth -= 1;
                cursor = next_close + close.len();
            }
        }
    }
    Some(rest[..cursor].to_string())
}

/// Loads desktop theme icons into the `"system"` pack (best-effort; missing themes leave callers with built-in glyphs).
pub fn register_system_icons(
    provider: &mut IconProviderHandle,
    style: &SystemStyle,
    env: &PlatformEnv,
) {
    let Some(theme) = style.linux.icon_theme.as_option() else {
        return;
    };
    let theme = theme.as_str();
    // The tint: what the desktop paints its own foreground with.
    let tint = style
        .colors
        .text
        .into_option()
        .unwrap_or(ColorU::new_rgb(0, 0, 0));

    let (icons, from_cache) = rendered_icons(theme, tint, env.home().unwrap_or_default());
    let mut registered = 0usize;
    for (name, markup) in icons {
        let Some(dom) = icon_dom(&markup) else {
            continue;
        };
        azul_layout::icon::register_dom_icon(provider, "system", &name, dom);
        registered += 1;
    }

    crate::plog_debug!(
        "[system-icons] icon theme '{}': registered {}/{} into the \"system\" pack{}",
        theme,
        registered,
        WANTED.len(),
        if from_cache { " (cached)" } else { "" }
    );
}

/// Refreshes `"system"` pack icons on a live provider when theme or tint changes (`rendered_icons` cache makes no-op calls cheap).
pub(crate) fn refresh_system_icons(
    provider: &azul_core::icon::SharedIconProvider,
    style: &SystemStyle,
    env: &PlatformEnv,
) {
    let Some(theme) = style.linux.icon_theme.as_option() else {
        return;
    };
    let tint = style
        .colors
        .text
        .into_option()
        .unwrap_or(ColorU::new_rgb(0, 0, 0));
    let (icons, from_cache) =
        rendered_icons(theme.as_str(), tint, env.home().unwrap_or_default());
    if from_cache {
        // Cache hit on `(theme, tint)`: keep existing registered icons without flushing caches.
        return;
    }
    let mut count = 0usize;
    for (name, markup) in icons {
        let Some(dom) = icon_dom(&markup) else {
            continue;
        };
        provider.register_icon(
            "system",
            &name,
            azul_core::refany::RefAny::new(azul_layout::icon::DomIconData::new(dom)),
        );
        count += 1;
    }
    crate::plog_debug!(
        "[system-icons] theme changed to '{}': re-registered {} icons",
        theme.as_str(),
        count
    );
}

/// Prepared `(name, resolved_svg_markup)` spliced as a live `<svg>` DOM subtree so DPI scaling and CSS `:hover` work.
type PreparedIcon = (String, String);

/// Prepares and caches the icon pack keyed by `(icon_theme, tint)` so theme/palette switches invalidate cleanly.
fn rendered_icons(theme: &str, tint: ColorU, home: &str) -> (Vec<PreparedIcon>, bool) {
    use std::sync::Mutex;

    type Key = (String, [u8; 4]);
    static CACHE: Mutex<Option<(Key, Vec<PreparedIcon>)>> = Mutex::new(None);

    let key: Key = (theme.to_string(), [tint.r, tint.g, tint.b, tint.a]);
    let mut guard = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((cached_key, icons)) = guard.as_ref() {
        if *cached_key == key {
            return (icons.clone(), true);
        }
    }

    // Resolve titlebar-close through the SVG pipeline so `.ColorScheme-Text` / `currentColor` convert to `fill`.
    let close_glyph = String::from_utf8(resolve_svg_references(
        titlebar_close_glyph(tint).as_bytes(),
        tint,
    ))
    .unwrap_or_else(|_| titlebar_close_glyph(tint));
    let mut out: Vec<PreparedIcon> = vec![("titlebar-close".to_string(), close_glyph)];
    let search = ThemeSearch::new(theme, home);
    for name in WANTED {
        let Some((svg, _nominal_px, symbolic)) = search.read(name) else {
            continue;
        };
        // Substitute symbolic `#bebebe` placeholder before resolving `.ColorScheme-*` / `currentColor`.
        let svg = if symbolic {
            recolour_symbolic_palette(&svg, tint)
        } else {
            svg
        };
        let resolved = resolve_svg_references(&svg, tint);
        let Ok(markup) = String::from_utf8(resolved) else {
            continue;
        };
        out.push(((*name).to_string(), markup));
    }
    *guard = Some((key, out.clone()));
    (out, false)
}

/// Neutral cross glyph for the titlebar close button using `.ColorScheme-Text` (theme `window-close`
/// is a red document-close icon, whereas window controls supply red via hover fill).
fn titlebar_close_glyph(tint: ColorU) -> String {
    alloc::format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
  <defs><style>.ColorScheme-Text {{ color:{}; }}</style></defs>
  <path class="ColorScheme-Text" style="fill:currentColor"
        d="M 4.8,4 L 8,7.2 L 11.2,4 L 12,4.8 L 8.8,8 L 12,11.2 L 11.2,12 L 8,8.8 L 4.8,12 L 4,11.2 L 7.2,8 L 4,4.8 Z"/>
</svg>"##,
        hex_of(tint)
    )
}

/// Parses SVG markup into a live DOM subtree (scalable at any DPI and restylable by CSS `:hover`).
fn icon_dom(markup: &str) -> Option<azul_core::dom::Dom> {
    let parsed = azul_layout::xml::parse_xml(markup).ok()?;
    Some(unwrap_icon_document(azul_layout::xml::dom_from_parsed_xml(parsed)))
}

/// Strips single-child `<html>`/`<body>` wrappers from parsed SVG DOM while preserving accumulated
/// `<style>` CSS (avoids `<body>`'s 8 px UA margin inside icon slots).
fn unwrap_icon_document(dom: azul_core::dom::Dom) -> azul_core::dom::Dom {
    use azul_core::dom::NodeType;

    let mut cur = dom;
    let mut css = core::mem::take(&mut cur.css);
    loop {
        let wrapper = matches!(cur.root.get_node_type(), NodeType::Html | NodeType::Body);
        if !wrapper || cur.children.len() != 1 {
            break;
        }
        let mut inner = cur.children.as_ref()[0].clone();
        // The stylesheets accumulate outermost-first, which is cascade order:
        // a rule the document declared is overridden by one the subtree
        // declares, exactly as it was before the wrapper came off.
        if !inner.css.is_empty() {
            let mut merged = css.as_ref().to_vec();
            merged.extend(inner.css.as_ref().iter().cloned());
            css = merged.into();
        }
        inner.css = azul_css::css::CssVec::from_vec(Vec::new());
        cur = inner;
    }
    cur.css = css;
    cur
}

#[cfg(test)]
mod tests {
    use super::*;

    const TINT: ColorU = ColorU {
        r: 0x12,
        g: 0x34,
        b: 0x56,
        a: 255,
    };

    fn resolved(svg: &str) -> String {
        String::from_utf8(resolve_svg_references(svg.as_bytes(), TINT)).unwrap()
    }

    /// Breeze icons use `fill="currentColor"` with `.ColorScheme-Text` rules.
    /// Resolve references in the CSS rule rather than baking an inline `fill`,
    /// which would override `:hover` class styles.
    #[test]
    fn the_tint_lands_in_the_class_rule_not_on_the_element() {
        let text = resolved(
            r#"<svg><style>.ColorScheme-Text { color:#eff0f1; }</style>
            <path d="M0 0" class="ColorScheme-Text" fill="currentColor"/></svg>"#,
        );
        assert!(
            text.contains("fill:#123456"),
            "the class rule carries the tint, as a FILL: {text}"
        );
        assert!(
            text.contains(r#"class="ColorScheme-Text""#),
            "and the element keeps the class that selects it: {text}"
        );
        assert!(
            !text.contains("currentColor"),
            "no unresolved currentColor may survive: {text}"
        );
        assert!(
            !text.contains(r##"fill="#123456""##),
            "the colour must NOT be baked onto the element - that is what makes it unrestylable: \
             {text}"
        );
    }

    /// Preserve distinct classes (e.g., `ColorScheme-Text` and
    /// `ColorScheme-NegativeText`) so each keeps its own color.
    #[test]
    fn each_class_keeps_its_own_colour() {
        let text = resolved(
            r#"<svg><defs><style>
                .ColorScheme-Text { color:#eff0f1; }
                .ColorScheme-NegativeText { color:#da4453; }
            </style></defs>
            <path id="a" class="ColorScheme-Text" style="fill:currentColor"/>
            <path id="b" class="ColorScheme-NegativeText" style="fill:currentColor"/>
            </svg>"#,
        );
        assert!(
            text.contains("fill:#123456"),
            "the Text class takes the tint: {text}"
        );
        assert!(
            text.contains("fill:#da4453"),
            "the NegativeText class keeps its authored red: {text}"
        );
        // Both elements keep the class that selects them.
        assert!(text.contains(r#"class="ColorScheme-Text""#));
        assert!(text.contains(r#"class="ColorScheme-NegativeText""#));
    }

    /// Elements without a class still resolve `currentColor` instead of
    /// falling back to SVG's default opaque black.
    #[test]
    fn an_unclassed_element_falls_back_to_the_tint() {
        let text = resolved(r#"<svg><path style="fill:currentColor"/></svg>"#);
        assert!(text.contains("#123456"), "{text}");
    }

    /// `<use href="#id">` is pre-resolved: the DOM path models the node but
    /// has no document to look the target up in.
    #[test]
    fn a_use_element_is_replaced_by_what_it_points_at() {
        let text = resolved(
            r##"<svg><defs><path id="shape" d="M1 2"/></defs><use href="#shape"/></svg>"##,
        );
        assert_eq!(
            text.matches("M1 2").count(),
            2,
            "the referenced path must be injected at the use site: {text}"
        );
        assert!(!text.contains("<use"), "no unresolved <use> may survive");
    }

    /// Dangling or cyclic `<use>` references must be dropped cleanly without looping.
    #[test]
    fn a_dangling_or_self_referential_use_terminates() {
        let dangling = resolved(r##"<svg><use href="#nope"/></svg>"##);
        assert!(!dangling.contains("<use"), "{dangling}");

        // Self-reference: bounded by MAX_REFERENCE_DEPTH rather than hanging.
        let cyclic = resolved(r##"<svg><g id="a"><use href="#a"/></g></svg>"##);
        assert!(cyclic.contains("<svg"), "must still return markup");
    }

    /// Gradient definitions stay intact so the DOM renderer can resolve them.
    #[test]
    fn gradient_references_are_left_for_the_dom_renderer() {
        let text = resolved(
            r##"<svg><defs><linearGradient id="g"><stop stop-color="#f00"/></linearGradient></defs>
            <rect fill="url(#g)"/></svg>"##,
        );
        assert!(text.contains("url(#g)"), "the reference survives: {text}");
        assert!(
            text.contains("linearGradient"),
            "and so does its definition: {text}"
        );
    }

    /// Theme SVGs parse into live DOM shape subtrees rather than bitmaps,
    /// enabling CSS `:hover` restyling and display scaling.
    #[test]
    fn a_theme_svg_becomes_a_dom_with_shape_nodes() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16">
          <defs><style>.ColorScheme-Text { color:#232629; }</style></defs>
          <path style="fill:currentColor" class="ColorScheme-Text"
                d="M 2,2 L 14,2 L 14,14 L 2,14 Z"/>
        </svg>"##;
        let resolved = resolve_svg_references(svg, ColorU::new_rgb(0xff, 0x00, 0x00));
        let markup = String::from_utf8(resolved).expect("utf8");
        let dom = icon_dom(&markup).expect("a well-formed icon parses");

        fn walk(node: &azul_core::dom::Dom, svgs: &mut usize, paths: &mut usize) {
            match node.root.get_node_type() {
                azul_core::dom::NodeType::Svg => *svgs += 1,
                azul_core::dom::NodeType::SvgPath => *paths += 1,
                _ => {}
            }
            for child in node.children.as_ref() {
                walk(child, svgs, paths);
            }
        }
        let (mut svgs, mut paths) = (0, 0);
        walk(&dom, &mut svgs, &mut paths);
        assert_eq!(svgs, 1, "the <svg> survives as a node");
        assert_eq!(paths, 1, "and so does its shape");
    }

    /// The titlebar close glyph is a neutral cross using foreground color
    /// rather than the red `window-close` action icon; hover fill provides the red.
    #[test]
    fn the_titlebar_close_glyph_is_neutral_and_takes_the_tint() {
        let glyph = titlebar_close_glyph(TINT);
        assert!(
            glyph.contains("#123456"),
            "the glyph takes the palette tint: {glyph}"
        );
        assert!(
            !glyph.to_ascii_lowercase().contains("da4453"),
            "and carries NO red of its own - the red is the button's hover fill: {glyph}"
        );
        assert!(
            glyph.contains("ColorScheme-Text"),
            "it is classed like every theme icon, so the same tinting and the same :hover \
             restyling reach it: {glyph}"
        );
        // Read the registered markup directly so `currentColor` resolution matches
        // what the icon pack actually ships.
        let (icons, _) = rendered_icons("definitely-not-a-real-theme", TINT, "/nonexistent-home");
        let (_, registered) = icons
            .iter()
            .find(|(name, _)| name == "titlebar-close")
            .expect("the glyph is registered");
        assert!(
            !registered.contains("currentColor"),
            "the registered glyph must carry a resolved fill, not an unresolved `currentColor` \
             that paints nothing: {registered}"
        );
        assert!(
            registered.contains("fill:#123456") || registered.contains("fill=\"#123456\""),
            "and that fill is the palette tint: {registered}"
        );
        assert!(icon_dom(registered).is_some(), "the glyph must parse");
    }

    /// The theme action icon remains registered under its own name.
    #[test]
    fn the_titlebar_glyph_is_registered_beside_the_theme_icons() {
        let (icons, _) = rendered_icons("definitely-not-a-real-theme", TINT, "/nonexistent-home");
        assert!(
            icons.iter().any(|(name, _)| name == "titlebar-close"),
            "even a session with no icon theme at all gets the window control"
        );
        assert!(
            !icons.iter().any(|(name, _)| name == "window-close"),
            "while the theme's own icons are absent, as there is no theme"
        );
    }

    /// Non-UTF8 bytes are not an SVG we can rewrite; hand them back untouched
    /// rather than panicking on the startup path.
    #[test]
    fn invalid_utf8_is_passed_through() {
        let bytes = [0xff, 0xfe, 0x00];
        assert_eq!(
            resolve_svg_references(&bytes, ColorU::new_rgb(1, 2, 3)),
            bytes.to_vec()
        );
    }

    /// Searches per-size freedesktop directories with user themes ahead of system themes.
    #[test]
    fn the_search_path_prefers_user_themes_and_covers_the_size_dirs() {
        let dirs = icon_theme_dirs("breeze-dark", "/home/user");
        assert!(dirs
            .iter()
            .any(|(d, _)| d.ends_with("/breeze-dark/actions/16")));
        assert!(dirs
            .iter()
            .any(|(d, _)| d.ends_with("/breeze-dark/actions/scalable")));
        let first_system = dirs.iter().position(|(d, _)| d.starts_with("/usr/share"));
        let first_user = dirs.iter().position(|(d, _)| d.contains("/.local/share"));
        if let (Some(sys), Some(user)) = (first_system, first_user) {
            assert!(user < sys, "a user-installed theme must be searched first");
        }
    }

    /// Preserves the nominal freedesktop directory size so icons do not lay out
    /// at their oversampled bitmap size.
    #[test]
    fn every_size_directory_reports_the_size_it_is_named_after() {
        for (dir, nominal) in icon_theme_dirs("breeze", "/home/user") {
            // Support both `{theme}/actions/16` (Breeze) and `{theme}/16x16/actions`
            // (Adwaita) by picking the non-category segment as the nominal size.
            let mut tail = dir.rsplit('/');
            let last = tail.next().unwrap_or("");
            let prev = tail.next().unwrap_or("");
            let size_seg = if last == "actions" { prev } else { last };
            match size_seg {
                "scalable" | "symbolic" => assert_eq!(
                    nominal, SCALABLE_NOMINAL_PX,
                    "a scalable/symbolic icon has no stated size; the indicator default stands in"
                ),
                px => assert_eq!(
                    px.trim_end_matches(|c: char| !c.is_ascii_digit())
                        .split('x')
                        .next()
                        .and_then(|n| n.parse::<u32>().ok()),
                    Some(nominal),
                    "{dir} must report {px}, not {nominal}"
                ),
            }
        }
    }

    /// Every entry in [`WANTED`] must resolve in GNOME-lineage themes rather than
    /// falling back to the app icon.
    #[test]
    fn the_gnome_spellings_are_reachable_for_every_breeze_name() {
        for name in [
            "arrow-up",
            "arrow-down",
            "checkmark",
            "application-menu",
            "dialog-close",
        ] {
            assert!(
                !icon_name_aliases(name).is_empty(),
                "{name} is a Breeze spelling with no GNOME alias - it will not resolve on Mint, \
                 Ubuntu or Fedora"
            );
        }
        // The aliases are real freedesktop names, not invented ones.
        assert!(icon_name_aliases("arrow-up").contains(&"go-up"));
        assert!(icon_name_aliases("checkmark").contains(&"object-select"));
        assert!(icon_name_aliases("application-menu").contains(&"open-menu"));
    }

    /// Covers both SVG locations across themes: `actions/symbolic` (e.g., Mint-Y,
    /// where `actions/{16,22,24}` are PNG-only) and `{theme}/{size}x{size}/actions`.
    #[test]
    fn the_search_covers_both_directory_nestings_and_the_symbolic_trees() {
        let dirs: Vec<String> = icon_theme_dirs("Mint-Y", "/home/user")
            .into_iter()
            .map(|(d, _)| d)
            .collect();
        let has = |suffix: &str| dirs.iter().any(|d| d.ends_with(suffix));
        assert!(has("/Mint-Y/actions/16"), "Breeze-style sized actions dir");
        assert!(
            has("/Mint-Y/actions/symbolic"),
            "Mint-Y keeps its SVGs here"
        );
        assert!(has("/Mint-Y/symbolic/actions"), "Adwaita-style nesting");
        assert!(has("/Mint-Y/scalable/actions"), "Adwaita-style scalable");
        assert!(has("/Mint-Y/16x16/actions"), "Adwaita-style size dir");
    }
    /// GTK symbolic icons use `#bebebe` as the placeholder foreground color
    /// (per `gtk-encode-symbolic-svg`, alongside `#4e9a06`/`#f57900`/`#cc0000`
    /// for success/warning/error) and must be recolored to the desktop foreground.
    #[test]
    fn a_symbolic_icons_placeholder_foreground_becomes_the_desktops_colour() {
        // Mint-Y's window-minimize-symbolic.svg, cut down to the one path.
        let svg = r##"<svg height="16" width="16"><path d="M4 10v1h8v-1z"                       style="text-indent:0;fill:#bebebe;fill-opacity:1"                       fill="gray"/></svg>"##;
        let out =
            String::from_utf8(recolour_symbolic_palette(svg.as_bytes(), TINT)).unwrap();
        assert!(
            !out.contains("#bebebe"),
            "the placeholder must not survive: {out}"
        );
        assert!(
            out.contains(&hex_of(TINT)),
            "the desktop's foreground must be what the glyph paints with: {out}"
        );
    }

    /// Semantic status colors (`#4e9a06`/`#f57900`/`#cc0000`) are kept intact
    /// because Azul has no separate palette entries for them.
    #[test]
    fn the_semantic_placeholders_keep_the_colours_their_author_chose() {
        let svg = r##"<svg><path style="fill:#cc0000"/><path style="fill:#4e9a06"/></svg>"##;
        let out =
            String::from_utf8(recolour_symbolic_palette(svg.as_bytes(), TINT)).unwrap();
        assert!(out.contains("#cc0000") && out.contains("#4e9a06"), "{out}");
    }

    /// Non-symbolic full-color icons keep `#bebebe` unchanged; only icons marked
    /// symbolic by `ThemeSearch::read` are recolored.
    #[test]
    fn the_recolouring_is_not_part_of_reference_resolution() {
        let out = resolved(r##"<svg><path style="fill:#bebebe"/></svg>"##);
        assert!(out.contains("#bebebe"), "{out}");
    }

    /// Icons are DOM subtrees, not full `<html><body>` documents whose UA
    /// 8px `<body>` margin shifts small glyphs off-center inside window controls.
    #[test]
    fn an_icon_is_its_own_root_not_a_document_body() {
        use azul_core::dom::NodeType;
        let dom = icon_dom(&titlebar_close_glyph(TINT)).expect("the close glyph parses");
        assert!(
            !matches!(dom.root.get_node_type(), NodeType::Html | NodeType::Body),
            "the icon kept a document wrapper: {:?}",
            dom.root.get_node_type()
        );
    }

    /// A home directory of its own with the icon themes the test lays out under `.local/share/icons`.
    struct FakeHome(std::path::PathBuf);

    impl FakeHome {
        fn new(label: &str) -> Self {
            let root = std::env::temp_dir().join(format!("azul-system-icons-{}-{label}", std::process::id()));
            std::fs::create_dir_all(&root).expect("a directory for the test");
            Self(root)
        }

        fn home(&self) -> &str {
            self.0.to_str().expect("a UTF-8 path")
        }

        /// `<home>/.local/share/icons/<relative>` with `content`.
        fn file(&self, relative: &str, content: &str) {
            let path = self.0.join(".local/share/icons").join(relative);
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("directories for the file");
            std::fs::write(path, content).expect("the file");
        }
    }

    impl Drop for FakeHome {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The search of a theme finds what the search of every icon for itself found: the canonical name before any alias, in
    /// the first theme that has it, the symbolic file of a directory, the theme's own file before the parent's.
    #[test]
    fn the_search_of_a_theme_keeps_the_order_of_the_search_of_an_icon() {
        let fake = FakeHome::new("order");
        // `Child` inherits `Parent` (and a theme that is not installed). It has the canonical `checkmark` in a size directory
        // of the other nesting, the parent has the canonical name too and the alias `go-up` of `arrow-up`.
        fake.file("Child/index.theme", "[Icon Theme]\nInherits=Parent,Missing\n");
        fake.file("Child/actions/16/checkmark.svg", "<svg id=\"child-checkmark\"/>");
        fake.file("Parent/index.theme", "[Icon Theme]\n");
        fake.file("Parent/16x16/actions/checkmark.svg", "<svg id=\"parent-checkmark\"/>");
        fake.file("Parent/16x16/actions/object-select.svg", "<svg id=\"parent-alias\"/>");
        fake.file("Parent/symbolic/actions/go-up-symbolic.svg", "<svg id=\"parent-go-up\"/>");
        let search = ThemeSearch::new("Child", fake.home());

        let (bytes, nominal, symbolic) = search.read("checkmark").expect("the canonical name is there");
        assert_eq!(String::from_utf8(bytes).unwrap(), "<svg id=\"child-checkmark\"/>", "the theme's own file first");
        assert_eq!((nominal, symbolic), (16, false));

        // In one theme the canonical name beats an alias that is there too (`object-select` is in the same directory).
        let (bytes, ..) = ThemeSearch::new("Parent", fake.home()).read("checkmark").expect("the parent has it");
        assert_eq!(String::from_utf8(bytes).unwrap(), "<svg id=\"parent-checkmark\"/>");

        // `arrow-up` is nowhere by that name: the alias `go-up` is found in a symbolic directory, and says so.
        let (bytes, nominal, symbolic) = search.read("arrow-up").expect("the alias is there");
        assert_eq!(String::from_utf8(bytes).unwrap(), "<svg id=\"parent-go-up\"/>");
        assert_eq!((nominal, symbolic), (SCALABLE_NOMINAL_PX, true));

        assert!(search.read("window-restore").is_none(), "an icon no theme has is none");
    }

    /// The directories of a theme that are not there are not looked into: the chain holds the existing ones, in the order of
    /// `icon_theme_dirs`, and a theme with none holds none.
    #[test]
    fn the_search_of_a_theme_holds_only_the_directories_that_exist() {
        let fake = FakeHome::new("exist");
        fake.file("Solo/index.theme", "[Icon Theme]\n");
        fake.file("Solo/scalable/actions/list-add.svg", "<svg/>");
        fake.file("Solo/actions/16/list-remove.svg", "<svg/>");
        let search = ThemeSearch::new("Solo", fake.home());
        assert_eq!(search.dirs.len(), 1, "no parents");
        let names: Vec<&str> = search.dirs[0].iter().map(|(dir, _)| dir.rsplit("Solo/").next().unwrap_or("")).collect();
        assert_eq!(names, ["actions/16", "scalable/actions"], "only the two that exist, the order of the search");

        let none = ThemeSearch::new("Nothing-Installed", fake.home());
        assert_eq!(none.dirs, vec![Vec::<(String, u32)>::new()], "the theme itself, no directory");
        assert!(none.read("list-add").is_none());
    }
}
