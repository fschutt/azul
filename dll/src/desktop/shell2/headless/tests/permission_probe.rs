//! Tests that permission-bearing nodes (such as `GeolocationProbe`) subscribe capabilities
//! under their own `NodeId` rather than an off-by-one sibling index.
#![cfg(target_os = "linux")]

use super::*;

/// `body(0) > [div(1), GeolocationProbe(2)]`.
extern "C" fn probe_layout(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    Dom::create_body()
        .with_child(Dom::create_div())
        .with_child(Dom::create_geolocation_probe(
            azul_core::geolocation::GeolocationProbeConfig::default(),
        ))
}

#[test]
fn a_geolocation_probe_subscribes_under_its_own_node_id() {
    let state = Arc::new(RefCell::new(RefAny::new(())));
    let mut window = make_window_with(&state, probe_layout);
    window.regenerate_layout().expect("a layout pass");
    let _ = window.common.take_regeneration();

    let lw = window.common.layout_window.as_ref().expect("layout window");
    let (dom, index) = lw
        .layout_results
        .iter()
        .find_map(|(dom_id, result)| {
            result
                .styled_dom
                .node_data
                .as_ref()
                .iter()
                .position(|nd| {
                    matches!(
                        nd.get_node_type(),
                        azul_core::dom::NodeType::GeolocationProbe(_)
                    )
                })
                .map(|index| (*dom_id, index))
        })
        .expect("premise: the probe is laid out");
    let entry = lw
        .permission_manager
        .statuses
        .get(&azul_layout::managers::permission::Capability::Geolocation)
        .expect("the probe subscribed geolocation");
    assert_eq!(entry.refcount, 1, "one probe, one subscription");
    assert_eq!(
        entry.last_subscriber,
        Some(azul_core::dom::DomNodeId {
            dom,
            node: azul_core::styled_dom::NodeHierarchyItemId::from_crate_internal(Some(
                azul_core::dom::NodeId::new(index)
            )),
        }),
        "the subscription names the probe (node {index}), not the node before it"
    );
}
