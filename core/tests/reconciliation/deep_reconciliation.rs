// Hierarchical DOM reconciliation tests exercising `reconcile_dom` with real
// `NodeHierarchyItem` trees from `convert_dom_into_compact_dom`: nested mount/unmount,
// nth-of-type disambiguation, parent-key recursion, resize detection, and keyed updates.

use azul_core::{
    callbacks::CoreCallback,
    diff::{reconcile_dom, NodeIdentityConfig},
    dom::{Dom, DomId, NodeData},
    events::{ComponentEventFilter, EventData, EventFilter, EventType, LifecycleReason},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    id::NodeId,
    refany::{OptionRefAny, RefAny},
    styled_dom::{convert_dom_into_compact_dom, NodeHierarchyItem},
    task::Instant,
    OrderedMap,
};

// `reconcile_dom` checks `EventFilter::Component(...)` presence via `has_mount_callback`,
// not function pointer identity, so `0` is a valid sentinel for `CoreCallback.cb`.
fn noop_core_callback() -> CoreCallback {
    CoreCallback {
        cb: 0usize,
        ctx: OptionRefAny::None,
    }
}

fn lifecycle_cb(filter: ComponentEventFilter) -> impl Fn(NodeData) -> NodeData {
    move |mut nd: NodeData| {
        nd.add_callback(
            EventFilter::Component(filter),
            RefAny::new(0u32),
            noop_core_callback(),
        );
        nd
    }
}

fn flatten(dom: Dom) -> (Vec<NodeData>, Vec<NodeHierarchyItem>) {
    let compact = convert_dom_into_compact_dom(dom);
    let node_data: Vec<NodeData> = compact.node_data.internal;
    let hierarchy: Vec<NodeHierarchyItem> = compact
        .node_hierarchy
        .internal
        .into_iter()
        .map(NodeHierarchyItem::from)
        .collect();
    (node_data, hierarchy)
}

fn zero_layout(n: usize) -> OrderedMap<NodeId, LogicalRect> {
    let mut m = OrderedMap::default();
    for i in 0..n {
        m.insert(NodeId::new(i), LogicalRect::zero());
    }
    m
}

// Nested mount and unmount

#[test]
fn deep_nested_mount_produces_mount_events_for_each_new_node() {
    // Old: empty wrapper; New: same wrapper with two children, each wired up
    // for AfterMount. We expect two SyntheticEvent{Mount,..} entries targeted
    // at the two new child NodeIds.
    let old_dom = Dom::create_from_data(NodeData::create_div());

    let mount_cb = lifecycle_cb(ComponentEventFilter::AfterMount);
    let new_dom = Dom::create_from_data(NodeData::create_div())
        .with_child(Dom::create_from_data(mount_cb(
            NodeData::create_text_do_not_use_without_block_level_wrapper("inner1"),
        )))
        .with_child(Dom::create_from_data(mount_cb(
            NodeData::create_text_do_not_use_without_block_level_wrapper("inner2"),
        )));

    let (old_nd, old_hier) = flatten(old_dom);
    let (new_nd, new_hier) = flatten(new_dom);

    let result = reconcile_dom(
        &old_nd,
        &new_nd,
        &old_hier,
        &new_hier,
        &zero_layout(old_nd.len()),
        &zero_layout(new_nd.len()),
        DomId::ROOT_ID,
        Instant::now(),
        NodeIdentityConfig::default(),
    );

    let mount_events: Vec<_> = result
        .events
        .iter()
        .filter(|e| e.event_type == EventType::Mount)
        .collect();
    assert_eq!(
        mount_events.len(),
        2,
        "expected one Mount event per newly-inserted child node, got {}",
        mount_events.len()
    );
    for ev in mount_events {
        let EventData::Lifecycle(data) = &ev.data else {
            panic!(
                "mount event must carry EventData::Lifecycle, got {:?}",
                ev.data
            );
        };
        assert_eq!(data.reason, LifecycleReason::InitialMount);
    }
}

#[test]
fn deep_nested_unmount_fires_for_removed_subtree_root_only() {
    // Only the removable child has a BeforeUnmount callback (the grandchild has none),
    // verifying the unmount walker checks `has_unmount_callback`.
    let unmount_cb = lifecycle_cb(ComponentEventFilter::BeforeUnmount);
    let old_dom = Dom::create_from_data(NodeData::create_div()).with_child(
        Dom::create_from_data(unmount_cb(NodeData::create_div())).with_child(
            Dom::create_from_data(
                NodeData::create_text_do_not_use_without_block_level_wrapper("leaf"),
            ),
        ),
    );
    let new_dom = Dom::create_from_data(NodeData::create_div());

    let (old_nd, old_hier) = flatten(old_dom);
    let (new_nd, new_hier) = flatten(new_dom);

    let result = reconcile_dom(
        &old_nd,
        &new_nd,
        &old_hier,
        &new_hier,
        &zero_layout(old_nd.len()),
        &zero_layout(new_nd.len()),
        DomId::ROOT_ID,
        Instant::now(),
        NodeIdentityConfig::default(),
    );

    let unmounts: Vec<_> = result
        .events
        .iter()
        .filter(|e| e.event_type == EventType::Unmount)
        .collect();
    assert_eq!(
        unmounts.len(),
        1,
        "exactly one node had an unmount callback"
    );
    let EventData::Lifecycle(data) = &unmounts[0].data else {
        panic!("unmount event must carry EventData::Lifecycle");
    };
    assert_eq!(data.reason, LifecycleReason::Unmount);
}

// nth-of-type disambiguation

#[test]
fn nth_of_type_distinguishes_siblings_of_same_type() {
    // Parent with two identical divs. If the DOM shrinks to one div, the
    // first div should be matched (nth-of-type = 0) and the second should
    // unmount. A hierarchy-blind match would pair them arbitrarily.
    let unmount_cb = lifecycle_cb(ComponentEventFilter::BeforeUnmount);

    let old_dom = Dom::create_from_data(NodeData::create_div())
        .with_child(Dom::create_from_data(unmount_cb(NodeData::create_div())))
        .with_child(Dom::create_from_data(unmount_cb(NodeData::create_div())));
    let new_dom = Dom::create_from_data(NodeData::create_div())
        .with_child(Dom::create_from_data(unmount_cb(NodeData::create_div())));

    let (old_nd, old_hier) = flatten(old_dom);
    let (new_nd, new_hier) = flatten(new_dom);

    let result = reconcile_dom(
        &old_nd,
        &new_nd,
        &old_hier,
        &new_hier,
        &zero_layout(old_nd.len()),
        &zero_layout(new_nd.len()),
        DomId::ROOT_ID,
        Instant::now(),
        NodeIdentityConfig::default(),
    );

    // Exactly one of the two old children should unmount; the other should
    // survive as a node_move.
    let unmounts: Vec<_> = result
        .events
        .iter()
        .filter(|e| e.event_type == EventType::Unmount)
        .collect();
    assert_eq!(
        unmounts.len(),
        1,
        "one of the two identical siblings must unmount"
    );

    // The survivor should be the first old child (index 1 in old tree: root=0,
    // first child=1, second child=2), matching index 1 in the new tree.
    assert!(
        result
            .node_moves
            .iter()
            .any(|m| m.old_node_id == NodeId::new(1) && m.new_node_id == NodeId::new(1)),
        "first sibling (nth-of-type 0) must match the surviving child: {:?}",
        result.node_moves
    );
}

// Parent-key recursion

#[test]
fn identical_leaves_under_different_parents_do_not_match() {
    // Identical text leaves under `<div class="X">` and `<div class="Y">` stay distinct
    // because parent-key recursion in `calculate_reconciliation_key` includes the parent's
    // class. Swapping or matching keeps a 1:1 pairing without mount/unmount churn or spurious
    // `Update` events (`matched_by_rec_key` remains false for Tier 2 matches).
    let mount_cb = lifecycle_cb(ComponentEventFilter::AfterMount);

    let build = || -> Dom {
        Dom::create_from_data(NodeData::create_div())
            .with_child(
                Dom::create_from_data(NodeData::create_div())
                    .with_class("X".into())
                    .with_child(Dom::create_from_data(mount_cb(
                        NodeData::create_text_do_not_use_without_block_level_wrapper("leaf"),
                    ))),
            )
            .with_child(
                Dom::create_from_data(NodeData::create_div())
                    .with_class("Y".into())
                    .with_child(Dom::create_from_data(mount_cb(
                        NodeData::create_text_do_not_use_without_block_level_wrapper("leaf"),
                    ))),
            )
    };

    let (old_nd, old_hier) = flatten(build());
    let (new_nd, new_hier) = flatten(build());

    let result = reconcile_dom(
        &old_nd,
        &new_nd,
        &old_hier,
        &new_hier,
        &zero_layout(old_nd.len()),
        &zero_layout(new_nd.len()),
        DomId::ROOT_ID,
        Instant::now(),
        NodeIdentityConfig::default(),
    );

    // No mounts: identical frames match perfectly.
    let mounts: Vec<_> = result
        .events
        .iter()
        .filter(|e| e.event_type == EventType::Mount)
        .collect();
    assert_eq!(
        mounts.len(),
        0,
        "identical frames must not produce any Mount events: {:?}",
        mounts.iter().map(|e| e.target).collect::<Vec<_>>()
    );

    // Every node must map to the same NodeId on both sides — this proves the
    // parent-key-aware match kept leaves paired with the correct parent.
    for mv in &result.node_moves {
        assert_eq!(
            mv.old_node_id, mv.new_node_id,
            "identical frames: expected 1:1 NodeId mapping, got {mv:?}"
        );
    }
}

// Layout-change detection: Resize fires when bounds differ

#[test]
fn deep_resize_event_fires_when_bounds_change_on_matched_node() {
    // Structurally identical DOMs, but the child's layout rect differs
    // between frames. Resize should fire iff the child has NodeResized.
    let resize_cb = lifecycle_cb(ComponentEventFilter::NodeResized);

    let build = |label: &str| -> Dom {
        Dom::create_from_data(NodeData::create_div()).with_child(Dom::create_from_data(resize_cb(
            NodeData::create_text_do_not_use_without_block_level_wrapper(label),
        )))
    };

    let (old_nd, old_hier) = flatten(build("content"));
    let (new_nd, new_hier) = flatten(build("content"));

    // Child is NodeId(1) on both sides (root=0, child=1).
    let mut old_layout = zero_layout(old_nd.len());
    let mut new_layout = zero_layout(new_nd.len());
    old_layout.insert(
        NodeId::new(1),
        LogicalRect::new(
            LogicalPosition::new(0.0, 0.0),
            LogicalSize::new(100.0, 20.0),
        ),
    );
    new_layout.insert(
        NodeId::new(1),
        LogicalRect::new(
            LogicalPosition::new(0.0, 0.0),
            LogicalSize::new(200.0, 20.0),
        ),
    );

    let result = reconcile_dom(
        &old_nd,
        &new_nd,
        &old_hier,
        &new_hier,
        &old_layout,
        &new_layout,
        DomId::ROOT_ID,
        Instant::now(),
        NodeIdentityConfig::default(),
    );

    let resizes: Vec<_> = result
        .events
        .iter()
        .filter(|e| e.event_type == EventType::Resize)
        .collect();
    assert_eq!(resizes.len(), 1, "bounds changed on exactly one node");

    let resize = resizes[0];
    assert_eq!(
        resize.target.node.into_crate_internal(),
        Some(NodeId::new(1)),
        "resize must target the child node"
    );
    let EventData::Lifecycle(data) = &resize.data else {
        panic!("resize must carry Lifecycle data");
    };
    assert_eq!(data.reason, LifecycleReason::Resize);
    assert_eq!(data.current_bounds.size.width, 200.0);
    assert_eq!(
        data.previous_bounds.map(|r| r.size.width),
        Some(100.0),
        "previous_bounds must carry the OLD width, not the new one"
    );
}

// Keyed update: Tier 1 match with changed content fires Update

#[test]
fn keyed_update_fires_on_content_change() {
    // Same key with changed text: Tier 1 sets `matched_by_rec_key = true`, which is
    // required to emit `Update` (preventing regression to keyless Tier 2 matching).
    let make = |text: &str| -> Dom {
        Dom::create_from_data(NodeData::create_div()).with_child(Dom::create_from_data(
            lifecycle_cb(ComponentEventFilter::Updated)(
                NodeData::create_text_do_not_use_without_block_level_wrapper(text).with_key(42u64),
            ),
        ))
    };

    let (old_nd, old_hier) = flatten(make("v1"));
    let (new_nd, new_hier) = flatten(make("v2"));

    let result = reconcile_dom(
        &old_nd,
        &new_nd,
        &old_hier,
        &new_hier,
        &zero_layout(old_nd.len()),
        &zero_layout(new_nd.len()),
        DomId::ROOT_ID,
        Instant::now(),
        NodeIdentityConfig::default(),
    );

    let updates: Vec<_> = result
        .events
        .iter()
        .filter(|e| e.event_type == EventType::Update)
        .collect();
    assert_eq!(
        updates.len(),
        1,
        "keyed node with content change must fire exactly one Update"
    );

    assert!(
        result
            .events
            .iter()
            .all(|e| e.event_type != EventType::Mount && e.event_type != EventType::Unmount),
        "keyed match must not produce mount/unmount churn: {:?}",
        result
            .events
            .iter()
            .map(|e| e.event_type)
            .collect::<Vec<_>>()
    );
}

// Chrome injection: wrapping the user root preserves existing node identity

/// User document mirroring the shape `inject_software_menubar` leaves on Linux:
/// `0 html, 1 div.menubar, 2 "File", 3 body, 4 div.page, 5 div.button, 6 "Press me", 7 div.status, 8 counter`.
fn user_document(counter: &str) -> Dom {
    Dom::create_html()
        .with_child(
            Dom::create_div()
                .with_class("menubar".into())
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                    "File",
                )),
        )
        .with_child(
            Dom::create_body().with_child(
                Dom::create_div()
                    .with_class("page".into())
                    .with_child(
                        Dom::create_div().with_class("button".into()).with_child(
                            Dom::create_text_do_not_use_without_block_level_wrapper("Press me"),
                        ),
                    )
                    .with_child(
                        Dom::create_div().with_class("status".into()).with_child(
                            Dom::create_text_do_not_use_without_block_level_wrapper(counter),
                        ),
                    ),
            ),
        )
}

/// Client-side titlebar prepended by `csd::wrap_user_dom_with_decorations`:
/// 13 nodes plus the wrapping `<html>` (14 chrome nodes total).
fn csd_titlebar() -> Dom {
    let mut titlebar = Dom::create_div().with_class("titlebar".into());
    for label in ["icon", "title", "spacer", "min", "max", "close"] {
        titlebar = titlebar.with_child(
            Dom::create_div()
                .with_class("titlebar-button".into())
                .with_child(Dom::create_text_do_not_use_without_block_level_wrapper(
                    label,
                )),
        );
    }
    titlebar
}

#[test]
fn csd_chrome_wrapper_keeps_every_user_node_matched() {
    // Injecting window chrome re-parents the 9 user nodes (shifted by 14 chrome nodes)
    // rather than replacing them, so only chrome nodes mount and focus/scroll/FLIP state
    // survive across the re-parenting.
    const CHROME_NODES: usize = 14;

    let (old_nd, old_hier) = flatten(user_document("callbacks fired: 3"));
    let (new_nd, new_hier) = flatten(
        Dom::create_html()
            .with_child(csd_titlebar())
            .with_child(user_document("callbacks fired: 4")),
    );

    assert_eq!(old_nd.len(), 9, "the user document is nine nodes");
    assert_eq!(
        new_nd.len(),
        old_nd.len() + CHROME_NODES,
        "chrome injection adds exactly the wrapper plus the titlebar"
    );

    let result = reconcile_dom(
        &old_nd,
        &new_nd,
        &old_hier,
        &new_hier,
        &zero_layout(old_nd.len()),
        &zero_layout(new_nd.len()),
        DomId::ROOT_ID,
        Instant::now(),
        NodeIdentityConfig::default(),
    );

    let map: std::collections::BTreeMap<usize, usize> = result
        .node_moves
        .iter()
        .map(|m| (m.old_node_id.index(), m.new_node_id.index()))
        .collect();

    // 1. Chrome nodes are new and must not claim old user nodes (in particular,
    //    the injected `<html>` wrapper must not claim the user's old `<html>` root).
    for chrome in 0..CHROME_NODES {
        assert!(
            !map.values().any(|&new| new == chrome),
            "chrome node {chrome} is freshly injected and must not claim an old \
             user node; old -> new = {map:?}",
        );
    }

    // 2. Every user node survives, shifted by the chrome it now sits below.
    for (old, node) in old_nd.iter().enumerate() {
        assert_eq!(
            map.get(&old).copied(),
            Some(old + CHROME_NODES),
            "user node {old} ({:?}) must survive the chrome wrapper as new node \
             {}; old -> new = {map:?}",
            node.get_node_type(),
            old + CHROME_NODES,
        );
    }
}
