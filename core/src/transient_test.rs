#[allow(unused_imports)]
pub use super::*;
#[cfg(test)]
mod extract_tests {
    use super::*;
    use crate::{
        dom::{Dom, NodeData, NodeType},
        styled_dom::StyledDom,
    };

    /// Extracted DOM holds only the popup's content, re-rooted as a plain block.
    #[test]
    fn extracts_exactly_the_subtree_re_rooted_as_a_div() {
        let popup = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
            TransientWindowConfig::opened(),
        )))
        .with_child(Dom::create_p_with_text("inside"));
        let full = Dom::create_body()
            .with_child(Dom::create_p_with_text("outside"))
            .with_child(Dom::create_div().with_child(popup));
        let styled = StyledDom::create_from_dom(full);

        // body=0, p=1, text=2, div=3, transient=4, p=5, text=6
        let nodes = styled.node_data.as_container();
        let tw = nodes
            .linear_iter()
            .find(|n| {
                matches!(
                    nodes.get(*n).map(NodeData::get_node_type),
                    Some(NodeType::TransientWindow(_))
                )
            })
            .expect("the transient node");

        let out = extract_subtree_as_dom(&styled, tw).expect("extracts");
        assert!(
            matches!(out.root.get_node_type(), NodeType::Div),
            "the popup's own root must be a plain container in its window"
        );
        // root + p + text = 3 nodes; "outside" must not be among them.
        let out_styled = StyledDom::create_from_dom(out);
        let texts: Vec<String> = out_styled
            .node_data
            .as_ref()
            .iter()
            .filter_map(|n| match n.get_node_type() {
                NodeType::Text(t) => Some(t.as_str().to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, vec!["inside".to_string()]);
    }

    /// Rejects non-`TransientWindow` roots so callers cannot extract arbitrary nodes.
    #[test]
    fn refuses_a_non_transient_root() {
        let styled = StyledDom::create_from_dom(Dom::create_body().with_child(Dom::create_div()));
        assert!(extract_subtree_as_dom(&styled, crate::id::NodeId::new(1)).is_none());
    }

    /// Preserves scoped `Dom::with_css` styles and inherited ancestor properties in the extracted subtree.
    #[test]
    fn resolved_style_travels_with_the_extracted_subtree() {
        use azul_css::props::{
            basic::{ColorU, PixelValue},
            layout::LayoutWidth,
            property::{CssProperty, CssPropertyType},
            style::StyleTextColor,
        };

        let popup = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
            TransientWindowConfig::opened(),
        )))
        .with_child(Dom::create_div().with_css("width: 240px;"));
        let full = Dom::create_body()
            .with_css("color: #123456;") // inherited by the popup root from outside the subtree
            .with_child(Dom::create_div().with_child(popup));
        let styled = StyledDom::create_from_dom(full);

        let nodes = styled.node_data.as_container();
        let tw = nodes
            .linear_iter()
            .find(|n| {
                matches!(
                    nodes.get(*n).map(NodeData::get_node_type),
                    Some(NodeType::TransientWindow(_))
                )
            })
            .expect("the transient node");
        let out = extract_subtree_as_dom(&styled, tw).expect("extracts");

        // The popup's root inherited the body's color.
        let root_color = out
            .root
            .style
            .iter_inline_properties()
            .find_map(|(p, _)| match p {
                CssProperty::TextColor(c) => c.get_property().copied(),
                _ => None,
            });
        assert_eq!(
            root_color,
            Some(StyleTextColor {
                inner: ColorU {
                    r: 0x12,
                    g: 0x34,
                    b: 0x56,
                    a: 255
                }
            }),
            "the root must carry what it inherited from outside the subtree"
        );

        // The child's own `width: 240px` came along as a matched author rule.
        let child = out.children.as_ref().first().expect("the sized child");
        let width = child
            .root
            .style
            .iter_inline_properties()
            .find_map(|(p, _)| match p {
                CssProperty::Width(w) => w.get_property().cloned(),
                _ => None,
            });
        assert_eq!(
            width,
            Some(LayoutWidth::Px(PixelValue::px(240.0))),
            "a scoped `with_css` rule must survive extraction"
        );
        assert!(
            child
                .root
                .style
                .iter_inline_properties()
                .all(|(p, _)| p.get_type() != CssPropertyType::TextColor),
            "a non-root node carries only its OWN matched rules; inheritance is re-derived"
        );
    }
}

/// The copy of a popup's subtree answers what the parent's cascade answers.
#[cfg(test)]
mod baked_style_tests {
    use azul_css::{
        css::{rule_priority, Css, CssDeclaration, CssPath, CssPathSelector, CssRuleBlock},
        dynamic_selector::CssPropertyWithConditions,
        props::{layout::LayoutMarginBottom, property::CssProperty},
    };

    use super::*;
    use crate::{
        dom::{Dom, NodeData, NodeType},
        id::NodeId,
        styled_dom::{StyledDom, StyledNodeState},
    };

    /// A component sheet on a `*` path: `margin-bottom: <px>px` at `priority`, as `widgets::widget_p`
    /// attaches its paragraph reset (AUTHOR priority).
    fn margin_sheet(px: isize, priority: u8) -> Css {
        Css {
            rules: vec![CssRuleBlock {
                path: CssPath {
                    selectors: vec![CssPathSelector::Global].into(),
                },
                declarations: vec![CssDeclaration::Static(CssProperty::const_margin_bottom(
                    LayoutMarginBottom::const_px(px),
                ))]
                .into(),
                conditions: Vec::new().into(),
                priority,
            }]
            .into(),
            ..Css::default()
        }
    }

    /// The resolved `margin-bottom` of `node` of `styled`.
    fn margin_bottom(styled: &StyledDom, node: usize) -> f32 {
        let id = NodeId::new(node);
        let nodes = styled.node_data.as_container();
        styled.get_css_property_cache().calc_margin_bottom(
            &nodes[id],
            &id,
            &StyledNodeState::default(),
            0.0,
        )
    }

    /// `body > popup > p`, the paragraph carrying a component sheet that says `sheet` px at `priority` and,
    /// when `own` is given, its own inline `margin-bottom`. Returns what the page's cascade says of the
    /// paragraph and what the cascade says of it in the copy made for a popup window.
    fn page_and_copy(own: Option<isize>, sheet: isize, priority: u8) -> (f32, f32) {
        let mut paragraph = Dom::create_p().with_component_css(margin_sheet(sheet, priority));
        if let Some(px) = own {
            paragraph = paragraph.with_css_props(
                vec![CssPropertyWithConditions::simple(CssProperty::const_margin_bottom(
                    LayoutMarginBottom::const_px(px),
                ))]
                .into(),
            );
        }
        let popup = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
            TransientWindowConfig::opened(),
        )))
        .with_child(paragraph);
        let page = StyledDom::create_from_dom(Dom::create_body().with_child(popup));
        // body = 0, popup = 1, paragraph = 2
        let in_page = margin_bottom(&page, 2);
        let copy = extract_subtree_as_dom(&page, NodeId::new(1)).expect("the popup's content");
        let copy = StyledDom::create_from_dom(copy);
        // the root (the popup, a block now) = 0, paragraph = 1
        (in_page, margin_bottom(&copy, 1))
    }

    /// THE bug: a widget's paragraph reset (AUTHOR priority) beat the margin its skin sets on the node itself
    /// (inline), in the copy only - a dialog's title band came out 12 px nearer its content in a popup window than in the
    /// page, and the overlay measured from the copy was 12 px short of the panel laid out in the page.
    #[test]
    fn a_sheet_rule_below_inline_priority_does_not_beat_the_nodes_own_declaration_in_the_copy() {
        let (in_page, in_copy) = page_and_copy(Some(12), 0, rule_priority::AUTHOR);
        assert!((in_page - 12.0).abs() < 0.01, "the page: the node's own 12 px: {in_page}");
        assert!((in_copy - 12.0).abs() < 0.01, "the copy answers the same: {in_copy}");
    }

    /// At the node's own priority the node's own declaration wins, in the page and in the copy.
    #[test]
    fn a_sheet_rule_at_inline_priority_does_not_beat_the_nodes_own_declaration_in_the_copy() {
        let (in_page, in_copy) = page_and_copy(Some(12), 0, rule_priority::INLINE);
        assert!((in_page - 12.0).abs() < 0.01, "the page: {in_page}");
        assert!((in_copy - 12.0).abs() < 0.01, "the copy: {in_copy}");
    }

    /// A rule ABOVE inline priority (a theme at `WIDGETS` priority) overrules the node's own declaration, in the
    /// page and in the copy: baking it after the node's own rules keeps that.
    #[test]
    fn a_sheet_rule_above_inline_priority_beats_the_nodes_own_declaration_in_the_copy_too() {
        let (in_page, in_copy) = page_and_copy(Some(12), 3, rule_priority::WIDGETS);
        assert!((in_page - 3.0).abs() < 0.01, "the page: the theme's 3 px: {in_page}");
        assert!((in_copy - 3.0).abs() < 0.01, "the copy: {in_copy}");
    }

    /// The app's own `*` rules reach the copy: what `* { margin-bottom: 9px }` gives a block in the page it gives in the
    /// popup window (they are no node's matched properties, so the copy of a node never carried them).
    #[test]
    fn the_apps_star_rule_is_in_the_copy_too() {
        let (css, _) = azul_css::parser2::new_from_str("* { margin-bottom: 9px; }");
        let popup = Dom::create_from_data(NodeData::create_node(NodeType::TransientWindow(
            TransientWindowConfig::opened(),
        )))
        .with_child(Dom::create_div());
        let mut body = Dom::create_body().with_child(popup);
        let page = StyledDom::create(&mut body, css);
        // body = 0, popup = 1, div = 2
        let in_page = margin_bottom(&page, 2);
        let copy = extract_subtree_as_dom(&page, NodeId::new(1)).expect("the popup's content");
        let copy = StyledDom::create_from_dom(copy);
        // the root (the popup, a block now) = 0, div = 1
        let in_copy = margin_bottom(&copy, 1);
        assert!((in_page - 9.0).abs() < 0.01, "the page: {in_page}");
        assert!((in_copy - 9.0).abs() < 0.01, "the copy: {in_copy}");
    }

    /// A node that declares nothing itself has what the sheet says, as before.
    #[test]
    fn a_sheet_rule_is_what_the_copy_has_of_a_node_that_declares_nothing() {
        let (in_page, in_copy) = page_and_copy(None, 7, rule_priority::AUTHOR);
        assert!((in_page - 7.0).abs() < 0.01, "the page: {in_page}");
        assert!((in_copy - 7.0).abs() < 0.01, "the copy: {in_copy}");
    }
}
