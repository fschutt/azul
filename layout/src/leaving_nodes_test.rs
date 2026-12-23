//! A field that goes with a rebuild is told so, in a view as in the page of the window.

use std::collections::BTreeMap;

use azul_core::{
    callbacks::{VirtualViewCallback, VirtualViewCallbackInfo, VirtualViewReturn},
    dom::{Dom, DomId, DomNodeId, NodeId, TabIndex},
    events::{ComponentEventFilter, EventFilter, EventType, FocusEventFilter},
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    refany::RefAny,
    resources::RendererResources,
    styled_dom::{NodeHierarchyItemId, StyledDom},
    task::Instant,
    FastBTreeSet,
};
use rust_fontconfig::FcFontCache;

use crate::{callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState};

/// What the view shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shows {
    /// A label and a field below it.
    Field,
    /// The field with another label above it.
    FieldAfterMore,
    /// The label alone.
    Label,
}

extern "C" fn unheard(_data: RefAny, _info: crate::callbacks::CallbackInfo) -> azul_core::callbacks::Update {
    azul_core::callbacks::Update::DoNothing
}

fn label(key: &str) -> Dom {
    Dom::create_div().with_key(key).with_css("height: 20px;")
}

/// A box that takes the keyboard and wants to hear when it goes and when the typing is over.
fn field() -> Dom {
    Dom::create_div()
        .with_key("field")
        .with_css("height: 20px;")
        .with_tab_index(TabIndex::Auto)
        .with_callback(
            EventFilter::Focus(FocusEventFilter::FocusLost),
            RefAny::new(()),
            unheard as usize,
        )
        .with_callback(
            EventFilter::Component(ComponentEventFilter::BeforeUnmount),
            RefAny::new(()),
            unheard as usize,
        )
}

extern "C" fn content(mut data: RefAny, _info: VirtualViewCallbackInfo) -> VirtualViewReturn {
    let shows = data.downcast_ref::<Shows>().map_or(Shows::Label, |shows| *shows);
    let page = Dom::create_div().with_child(label("first"));
    let page = match shows {
        Shows::Field => page.with_child(field()),
        Shows::FieldAfterMore => page.with_child(label("second")).with_child(field()),
        Shows::Label => page,
    };
    let window = LogicalRect::new(LogicalPosition::zero(), LogicalSize::new(300.0, 300.0));
    VirtualViewReturn::with_dom(page, window, window)
}

/// A window whose page is one view that shows [`Shows::Field`], with the focus in the field.
struct Typing {
    lw: LayoutWindow,
    shows: RefAny,
    field: DomNodeId,
}

fn typing_in_a_view() -> Typing {
    let shows = RefAny::new(Shows::Field);
    let mut page = Dom::create_body().with_child(
        Dom::create_virtual_view(shows.clone(), VirtualViewCallback::create(content))
            .with_css("width: 300px; height: 300px;"),
    );
    let page = StyledDom::create(&mut page, azul_css::css::Css::empty());
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut state = FullWindowState::default();
    state.size.dimensions = LogicalSize::new(300.0, 300.0);
    lw.current_window_state = state.clone();
    lw.layout_new_generation(
        page,
        &state,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the page lays out");
    let (host, view) = lw.virtual_view_manager.all_view_keys()[0];
    let dom = lw
        .virtual_view_manager
        .get_nested_dom_id(host, view)
        .expect("the document of the view");
    let field = field_in(&lw, dom).expect("the view shows the field");
    lw.focus_manager.set_focused_node(Some(field));
    lw.pending_unmount_invocations.clear();
    Typing { lw, shows, field }
}

/// The node of `dom` that hears `FocusLost`.
fn field_in(lw: &LayoutWindow, dom: DomId) -> Option<DomNodeId> {
    let nodes = lw.layout_results.get(&dom)?.styled_dom.node_data.as_ref();
    let index = nodes.iter().position(|node| {
        node.get_callbacks()
            .as_ref()
            .iter()
            .any(|handler| handler.event == EventFilter::Focus(FocusEventFilter::FocusLost))
    })?;
    Some(DomNodeId {
        dom,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(index))),
    })
}

impl Typing {
    fn show(&mut self, shows: Shows) {
        if let Some(mut now) = self.shows.downcast_mut::<Shows>() {
            *now = shows;
        }
        let (host, view) = self.lw.virtual_view_manager.all_view_keys()[0];
        let mut views = FastBTreeSet::new();
        views.insert(view);
        self.lw.queue_virtual_view_updates(BTreeMap::from([(host, views)]));
        let state = self.lw.current_window_state.clone();
        let rendered = self.lw.process_pending_virtual_view_updates(
            &state,
            &RendererResources::default(),
            &ExternalSystemCallbacks::rust_internal(),
        );
        assert_eq!(rendered.len(), 1, "the view was rendered again");
    }

    /// What waits for the shell, by the event and the node it is about.
    fn told(&self) -> Vec<(EventType, DomNodeId)> {
        let waiting = self.lw.pending_unmount_invocations.iter();
        waiting.map(|(_, event)| (event.event_type, event.target)).collect()
    }
}

#[test]
fn a_field_that_vanishes_from_a_view_hears_that_it_lost_the_focus() {
    let mut typing = typing_in_a_view();
    typing.show(Shows::Label);
    assert_eq!(typing.lw.focus_manager.get_focused_node(), None);
    assert_eq!(
        typing.told(),
        vec![(EventType::Unmount, typing.field), (EventType::Blur, typing.field)],
        "from the node it was, once each"
    );
    assert!(
        typing.lw.focus_manager.focus_lost_to_unmount.is_empty(),
        "nothing is left for the page of the window, where the index is another node"
    );
}

#[test]
fn a_field_that_only_moved_in_its_view_keeps_the_focus_and_hears_nothing() {
    let mut typing = typing_in_a_view();
    typing.show(Shows::FieldAfterMore);
    let field = field_in(&typing.lw, typing.field.dom);
    assert_ne!(field, Some(typing.field), "a label came in above it");
    assert_eq!(typing.lw.focus_manager.get_focused_node().copied(), field);
    assert_eq!(typing.told(), Vec::new());
}

#[test]
fn a_view_that_goes_with_its_host_tells_the_nodes_it_showed() {
    let mut typing = typing_in_a_view();
    let mut page = Dom::create_body().with_child(label("no view"));
    let mut page = StyledDom::create(&mut page, azul_css::css::Css::empty());
    let _ = typing.lw.begin_reconciliation(DomId::ROOT_ID, &mut page, Instant::now());
    assert_eq!(typing.lw.focus_manager.get_focused_node(), None);
    assert_eq!(
        typing.told(),
        vec![(EventType::Unmount, typing.field), (EventType::Blur, typing.field)]
    );
}
