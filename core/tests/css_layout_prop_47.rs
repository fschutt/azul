//! Integration tests verifying that layout properties (`display`, `width`, `height`) from
//! inline `with_css` rules and component CSS descendant selectors apply to target nodes.

use azul_core::{
    dom::{Dom, NodeId},
    styled_dom::StyledDom,
};

#[test]
fn inline_css_layout_props_apply_to_owner() {
    // body[0]
    //   div[1]  with_css("display:flex; width:200px; height:50px; background:red")
    let dom = Dom::create_body().with_child(
        Dom::create_div().with_css("display: flex; width: 200px; height: 50px; background: red"),
    );
    let styled_dom = StyledDom::create_from_dom(dom);

    let cache = styled_dom.get_css_property_cache();
    let nd = styled_dom.node_data.as_container();
    let sn = styled_dom.styled_nodes.as_container();
    let id = NodeId::new(1);
    let st = &sn[id].styled_node_state;

    let display = cache.get_display(&nd[id], &id, st).cloned();
    let width = cache.get_width(&nd[id], &id, st).cloned();
    let height = cache.get_height(&nd[id], &id, st).cloned();
    let bg = cache.get_background_content(&nd[id], &id, st).cloned();

    eprintln!(
        "[layout-prop test] node1: display={:?} width={:?} height={:?} bg.is_some={}",
        display,
        width,
        height,
        bg.is_some()
    );

    // Paint prop is the control (known to work).
    assert!(bg.is_some(), "background should apply to owner (control)");
    // The actual question — layout props from the same inline rule:
    assert!(display.is_some(), "display:flex must apply to owner node");
    assert!(width.is_some(), "width:200px must apply to owner node");
    assert!(height.is_some(), "height:50px must apply to owner node");
}

/// Verifies that `add_component_css` descendant selectors (`.menu-item`) style child elements
/// inside the container rather than matching only the owner node.
#[test]
fn component_css_descendant_selectors_apply_in_subtree() {
    use azul_core::dom::{IdOrClass, IdOrClassVec};

    let item =
        Dom::create_div().with_ids_and_classes(IdOrClassVec::from_vec(vec![IdOrClass::Class(
            "menu-item".into(),
        )]));
    let mut container = Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_vec(vec![IdOrClass::Class(
            "menu-container".into(),
        )]))
        .with_child(item);
    let (css, _errs) = azul_css::parser2::new_from_str(
        ".menu-container { min-width: 160px } .menu-item { display: flex; padding: 8px }",
    );
    container.add_component_css(css);
    let dom = Dom::create_body().with_child(container);
    let styled_dom = StyledDom::create_from_dom(dom);

    // nodes: body[0], container[1], item[2]
    let cache = styled_dom.get_css_property_cache();
    let nd = styled_dom.node_data.as_container();
    let sn = styled_dom.styled_nodes.as_container();
    let c = NodeId::new(1);
    let it = NodeId::new(2);
    let container_minwidth = cache
        .get_min_width(&nd[c], &c, &sn[c].styled_node_state)
        .cloned();
    let item_display = cache
        .get_display(&nd[it], &it, &sn[it].styled_node_state)
        .cloned();

    eprintln!(
        "[component-css test] container.min_width={container_minwidth:?} \
         item.display={item_display:?}"
    );
    assert!(
        container_minwidth.is_some(),
        ".menu-container min-width must apply to the container (owner)"
    );
    let item_is_flex = matches!(&item_display, Some(v) if format!("{v:?}").contains("Flex"));
    assert!(
        item_is_flex,
        ".menu-item display:flex must apply to the DESCENDANT item (got {item_display:?})"
    );
}
