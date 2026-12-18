//! Probe + law: ribbon tab labels with internal whitespace ("PAGE LAYOUT")
//! must never wrap, at ANY window width (live 2026-08-12: resizing narrower
//! broke "PAGE LAYOUT" onto a second line).
//!
//! Labels are `<p>`-wrapped text (the raw-text convention fix): the text
//! node itself carries no layout rect, so the detector reads the `<p>` box
//! and its text3 `UnifiedLayout` — the line count for wrap.

use std::sync::OnceLock;

use azul_core::{
    dom::{Dom, DomId, DomNodeId, NodeId, NodeType},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::NodeHierarchyItemId,
};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    widgets::ribbon::{
        Ribbon, RibbonAppButton, RibbonButton, RibbonColumn, RibbonGallery, RibbonGalleryCell,
        RibbonGroup, RibbonItem, RibbonTab, RibbonTabVec,
    },
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

fn font_cache() -> &'static FcFontCache {
    static CACHE: OnceLock<FcFontCache> = OnceLock::new();
    CACHE.get_or_init(FcFontCache::build)
}

fn layout_dom(dom: Dom, width: f32, height: f32) -> LayoutWindow {
    layout_dom_css(dom, "", width, height)
}

fn layout_dom_css(dom: Dom, css_str: &str, width: f32, height: f32) -> LayoutWindow {
    let (css, _) = azul_css::parser2::new_from_str(css_str);
    let mut dom = dom;
    let styled_dom = azul_core::styled_dom::StyledDom::create(&mut dom, css);

    let mut layout_window = LayoutWindow::new(font_cache().clone()).unwrap();
    let mut window_state = FullWindowState::default();
    window_state.size.dimensions = LogicalSize::new(width, height);
    layout_window.current_window_state = window_state.clone();
    let renderer_resources = RendererResources::default();
    let system_callbacks = ExternalSystemCallbacks::rust_internal();
    let mut debug_messages = Some(Vec::new());

    layout_window
        .layout_and_generate_display_list(
            styled_dom,
            &window_state,
            &renderer_resources,
            &system_callbacks,
            &mut debug_messages,
        )
        .unwrap();
    layout_window
}

fn class(name: &str) -> azul_core::dom::IdOrClassVec {
    vec![azul_core::dom::IdOrClass::Class(name.into())].into()
}

fn node_id(n: usize) -> DomNodeId {
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(n))),
    }
}

/// The azwriter ribbon: FILE app button + nine tabs; HOME carries the four
/// visible groups from the live screenshot. Desktop-only DOM + the pinned
/// static UI family, exactly like the live app.
fn azwriter_like_ribbon() -> Dom {
    let col = |labels: [&str; 3]| {
        RibbonItem::Column(labels.into_iter().fold(RibbonColumn::new(), |c, l| {
            c.with_item(RibbonItem::SmallButton(RibbonButton::new(
                "content_cut".into(),
                l.into(),
            )))
        }))
    };
    let cells: Vec<RibbonGalleryCell> = (0..4)
        .map(|i| {
            RibbonGalleryCell::new(
                Dom::create_text_do_not_use_without_block_level_wrapper("AaBbCcDc"),
                format!("Style {i}").into(),
            )
        })
        .collect();

    let tab = RibbonTab::new("HOME".into())
        .with_group(RibbonGroup::new("Clipboard".into()).with_item(col([
            "Cut",
            "Copy",
            "Format Painter",
        ])))
        .with_group(RibbonGroup::new("Font".into()).with_item(col(["Grow", "Shrink", "Clear"])))
        .with_group(RibbonGroup::new("Paragraph".into()).with_item(col([
            "Bullets",
            "Numbering",
            "Sort",
        ])))
        .with_group(
            RibbonGroup::new("Styles".into())
                .with_item(RibbonItem::Gallery(RibbonGallery::new(cells.into())))
                .with_fills_space(true),
        );

    let mut tabs = vec![tab];
    for label in [
        "INSERT",
        "DESIGN",
        "PAGE LAYOUT",
        "REFERENCES",
        "MAILINGS",
        "REVIEW",
        "VIEW",
    ] {
        tabs.push(RibbonTab::new(label.into()).with_group(
            RibbonGroup::new("Preview".into()).with_item(RibbonItem::LargeButton(
                RibbonButton::new("layers".into(), label.into()),
            )),
        ));
    }
    let mut ribbon = Ribbon::new(RibbonTabVec::from_vec(tabs))
        .with_app_button(RibbonAppButton::new("FILE".into()));
    {
        use azul_css::{
            dynamic_selector::CssPropertyWithConditions,
            props::{
                basic::font::{StyleFontFamily, StyleFontFamilyVec},
                property::CssProperty,
            },
        };
        // Start from what the bundle resolves (the field itself is `None` until
        // something overrides it), then store the result as an explicit override.
        let mut v = ribbon.style.resolved_container_style().as_ref().to_vec();
        v.push(CssPropertyWithConditions::simple(
            CssProperty::const_font_family(StyleFontFamilyVec::from_vec(vec![
                StyleFontFamily::System("Liberation Sans".into()),
            ])),
        ));
        ribbon.style.container_style =
            azul_css::dynamic_selector::OptionCssPropertyWithConditionsVec::Some(
                azul_css::dynamic_selector::CssPropertyWithConditionsVec::from_vec(v),
            );
    }
    Dom::create_body().with_child(ribbon.dom_desktop())
}

fn node_count(lw: &LayoutWindow) -> usize {
    lw.layout_results
        .get(&DomId::ROOT_ID)
        .map(|r| r.styled_dom.node_data.as_container().len())
        .unwrap_or(0)
}

fn text_of(lw: &LayoutWindow, i: usize) -> Option<String> {
    let result = lw.layout_results.get(&DomId::ROOT_ID)?;
    let node_data = result.styled_dom.node_data.as_container();
    match node_data[NodeId::new(i)].get_node_type() {
        NodeType::Text(s) => Some(s.as_ref().as_str().to_string()),
        _ => None,
    }
}

fn find_text(lw: &LayoutWindow, needle: &str) -> Option<usize> {
    (0..node_count(lw)).find(|i| text_of(lw, *i).as_deref() == Some(needle))
}

fn parent_of(lw: &LayoutWindow, i: usize) -> Option<usize> {
    let result = lw.layout_results.get(&DomId::ROOT_ID)?;
    let hier = result.styled_dom.node_hierarchy.as_container();
    hier[NodeId::new(i)].parent_id().map(|p| p.index())
}

#[derive(Debug)]
struct Rect {
    h: f32,
}

fn rect_of(lw: &LayoutWindow, i: usize) -> Option<Rect> {
    let r = lw.get_node_layout_rect(node_id(i))?;
    Some(Rect { h: r.size.height })
}

/// The `<p>` label box of a text node. Static screen text retains no
/// per-node `UnifiedLayout` (§3.2 memory campaign drops it), so a wrap is
/// detected at the BOX level: a wrapped label doubles the `<p>` height.
fn label_box(lw: &LayoutWindow, text_i: usize) -> Option<Rect> {
    let p = parent_of(lw, text_i)?;
    rect_of(lw, p)
}

const TAB_LABELS: &[&str] = &[
    "HOME",
    "INSERT",
    "DESIGN",
    "PAGE LAYOUT",
    "REFERENCES",
    "MAILINGS",
    "REVIEW",
    "VIEW",
];

/// LAW: at every window width, every ribbon tab label lays out on ONE line.
#[test]
fn tab_labels_never_wrap() {
    let wide = layout_dom(azwriter_like_ribbon(), 1400.0, 300.0);
    let base_h: Vec<f32> = TAB_LABELS
        .iter()
        .map(|l| {
            let i = find_text(&wide, l).unwrap_or_else(|| panic!("tab text {l} in DOM"));
            label_box(&wide, i).expect("tab label box").h
        })
        .collect();

    let mut w = 1400.0f32;
    while w >= 600.0 {
        let lw = layout_dom(azwriter_like_ribbon(), w, 300.0);
        for (k, l) in TAB_LABELS.iter().enumerate() {
            let i = find_text(&lw, l).unwrap_or_else(|| panic!("tab text {l} present @w={w}"));
            let r = label_box(&lw, i).unwrap_or_else(|| panic!("tab {l} box @w={w}"));
            assert!(
                r.h <= base_h[k] * 1.5,
                "tab '{l}' wrapped at w={w}: <p> height {:.2} vs one-line {:.2} — the live \
                 PAGE-LAYOUT symptom",
                r.h,
                base_h[k]
            );
        }
        w -= 7.0;
    }
}

/// NEGATIVE CONTROL for the wrap detector: a `<p>`-wrapped "PAGE LAYOUT"
/// squeezed into a 40px box CANNOT fit one line — the line counter must see
/// >= 2 lines. If this fails, the law above is vacuous (a detector that can
/// > never fire proves nothing).
#[test]
fn nc_squeezed_label_is_detected_as_wrapped() {
    // One-line reference.
    let wide = layout_dom_css(
        Dom::create_body().with_child(
            Dom::create_div()
                .with_ids_and_classes(class("row"))
                .with_child(Dom::create_p_with_text("PAGE LAYOUT")),
        ),
        ".row { display: flex; flex-direction: row; width: 400px; }",
        800.0,
        200.0,
    );
    let i = find_text(&wide, "PAGE LAYOUT").expect("wide label present");
    let one_line_h = label_box(&wide, i).expect("wide label box").h;

    // Squeezed: a DEFINITE 40px width on the <p> cannot fit one line; the
    // box must grow taller. (Styling goes through class selectors — string
    // css on the node is not part of this harness.)
    const NC_CSS: &str = "
        .row { display: flex; flex-direction: row; }
        .sq  { width: 40px; }
    ";
    let dom = Dom::create_body().with_child(
        Dom::create_div()
            .with_ids_and_classes(class("row"))
            .with_child(
                Dom::create_p()
                    .with_ids_and_classes(class("sq"))
                    .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                        "PAGE LAYOUT",
                    )),
            ),
    );
    let lw = layout_dom_css(dom, NC_CSS, 800.0, 200.0);
    let i = find_text(&lw, "PAGE LAYOUT").expect("squeezed label present");
    let r = label_box(&lw, i).expect("squeezed label box");
    println!("squeezed <p>: {r:?} (one-line h {one_line_h:.2})");
    let h = r.h;
    assert!(
        h > one_line_h * 1.5,
        "the wrap detector failed to see a forced wrap (h {h:.2} vs one-line {one_line_h:.2}) — \
         the one-line law would be vacuous"
    );
}
