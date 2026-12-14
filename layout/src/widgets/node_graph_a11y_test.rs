//! A node graph a screen reader can read and a keyboard can use: the graph, its nodes and their
//! ports are declared; a node is reached by the arrow keys and removed by Delete; a wire is made
//! by Enter on an output and Enter on an input, and cut by Delete on a port. The mouse's handlers
//! of a port (a click picks it up and connects, a middle click cuts) run as the engine fires them.

use azul_core::{
    a11y::AccessibilityState,
    dom::{DomId, DomNodeId, NodeId, TabIndex},
    styled_dom::{NodeHierarchyItemId, StyledDom},
    window::VirtualKeyCode as K,
};

use super::*;
use crate::widgets::roving::test_support as rv;

type Log = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

fn log() -> Log {
    std::sync::Arc::new(std::sync::Mutex::new(Vec::new()))
}

fn heard(log: &Log) -> Vec<String> {
    log.lock().expect("log").clone()
}

fn said(mut data: RefAny, what: String) {
    if let Some(log) = data.downcast_ref::<Log>() {
        log.lock().expect("log").push(what);
    }
}

extern "C" fn connected(
    data: RefAny,
    _: CallbackInfo,
    input: NodeGraphNodeId,
    input_index: usize,
    output: NodeGraphNodeId,
    output_index: usize,
) -> Update {
    said(
        data,
        format!("connected {}:{} <- {}:{}", input.inner, input_index, output.inner, output_index),
    );
    Update::DoNothing
}

extern "C" fn removed(data: RefAny, _: CallbackInfo, node: NodeGraphNodeId) -> Update {
    said(data, format!("removed {}", node.inner));
    Update::DoNothing
}

extern "C" fn input_cut(
    data: RefAny,
    _: CallbackInfo,
    node: NodeGraphNodeId,
    index: usize,
) -> Update {
    said(data, format!("input cut {}:{}", node.inner, index));
    Update::DoNothing
}

extern "C" fn output_cut(
    data: RefAny,
    _: CallbackInfo,
    node: NodeGraphNodeId,
    index: usize,
) -> Update {
    said(data, format!("output cut {}:{}", node.inner, index));
    Update::DoNothing
}

const PORT: InputOutputTypeId = InputOutputTypeId { inner: 10 };

fn kind(id: u64, name: &'static str) -> NodeTypeIdInfoMap {
    NodeTypeIdInfoMap {
        node_type_id: NodeTypeId { inner: id },
        node_type_info: NodeTypeInfo {
            is_root: false,
            node_type_name: AzString::from_const_str(name),
            inputs: vec![PORT].into(),
            outputs: vec![PORT].into(),
        },
    }
}

/// A graph of nodes with one input and one output of one data type each: node `n` (id `n + 1`)
/// is of type `kinds[n]` (1 Source, 2 Filter, 3 Sink) and stands at `at[n]`.
fn graph(kinds: &[u64], at: &[(f32, f32)], log: Option<&Log>) -> NodeGraph {
    let mut g = NodeGraph {
        node_types: vec![kind(1, "Source"), kind(2, "Filter"), kind(3, "Sink")].into(),
        input_output_types: vec![InputOutputTypeIdInfoMap {
            io_type_id: PORT,
            io_info: InputOutputInfo {
                data_type: AzString::from_const_str("signal"),
                color: ColorU { r: 1, g: 2, b: 3, a: 255 },
            },
        }]
        .into(),
        ..NodeGraph::default()
    };
    for (n, (k, (x, y))) in kinds.iter().zip(at.iter()).enumerate() {
        g.nodes.push(NodeIdNodeMap {
            node_id: NodeGraphNodeId { inner: n as u64 + 1 },
            node: NodeGraphNode {
                node_type: NodeTypeId { inner: *k },
                position: NodeGraphNodePosition { x: *x, y: *y },
                fields: NodeTypeFieldVec::new(),
                connect_in: InputConnectionVec::new(),
                connect_out: OutputConnectionVec::new(),
            },
        });
    }
    if let Some(log) = log {
        let data = RefAny::new(log.clone());
        g.callbacks = NodeGraphCallbacks {
            on_node_connected: OptionOnNodeConnected::Some(OnNodeConnected {
                refany: data.clone(),
                callback: OnNodeConnectedCallback { cb: connected, ctx: OptionRefAny::None },
            }),
            on_node_removed: OptionOnNodeRemoved::Some(OnNodeRemoved {
                refany: data.clone(),
                callback: OnNodeRemovedCallback { cb: removed, ctx: OptionRefAny::None },
            }),
            on_node_input_disconnected: OptionOnNodeInputDisconnected::Some(
                OnNodeInputDisconnected {
                    refany: data.clone(),
                    callback: OnNodeInputDisconnectedCallback {
                        cb: input_cut,
                        ctx: OptionRefAny::None,
                    },
                },
            ),
            on_node_output_disconnected: OptionOnNodeOutputDisconnected::Some(
                OnNodeOutputDisconnected {
                    refany: data,
                    callback: OnNodeOutputDisconnectedCallback {
                        cb: output_cut,
                        ctx: OptionRefAny::None,
                    },
                },
            ),
            ..NodeGraphCallbacks::default()
        };
    }
    g
}

/// Three nodes in view: a Source, a Filter and a Sink.
fn three(log: Option<&Log>) -> NodeGraph {
    graph(&[1, 2, 3], &[(10.0, 10.0), (300.0, 10.0), (10.0, 200.0)], log)
}

fn wire(g: &mut NodeGraph, input: u64, output: u64) {
    g.connect_input_output(
        NodeGraphNodeId { inner: input },
        0,
        NodeGraphNodeId { inner: output },
        0,
    )
    .expect("the ports are of one type");
}

fn node(idx: usize) -> DomNodeId {
    DomNodeId {
        dom: DomId::ROOT_ID,
        node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(idx))),
    }
}

/// The nodes of the graph's DOM by what they declare.
struct Parts {
    styled: StyledDom,
    graphs: Vec<usize>,
    boxes: Vec<usize>,
    deletes: Vec<usize>,
    inputs: Vec<usize>,
    outputs: Vec<usize>,
}

fn parts(dom: Dom) -> Parts {
    let styled = StyledDom::create_from_dom(dom);
    let (mut graphs, mut boxes, mut deletes, mut inputs, mut outputs) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let nodes = styled.node_data.as_container();
    for i in 0..nodes.len() {
        let Some(info) = nodes[NodeId::new(i)].get_accessibility_info() else {
            continue;
        };
        let name = info.accessibility_name.as_ref().map_or("", AzString::as_str);
        let word = info.description.as_ref().map_or("", AzString::as_str);
        match info.role {
            AccessibilityRole::Grouping if name == "azul-graph-label" => graphs.push(i),
            AccessibilityRole::Grouping => boxes.push(i),
            AccessibilityRole::PushButton if name == "azul-graph-delete" => deletes.push(i),
            AccessibilityRole::PushButton if word == "azul-graph-input" => inputs.push(i),
            AccessibilityRole::PushButton if word == "azul-graph-output" => outputs.push(i),
            _ => {}
        }
    }
    drop(nodes);
    Parts { styled, graphs, boxes, deletes, inputs, outputs }
}

fn name_of(p: &Parts, idx: usize) -> String {
    let nodes = p.styled.node_data.as_container();
    let info = nodes[NodeId::new(idx)].get_accessibility_info().expect("declared");
    info.accessibility_name.as_ref().map_or(String::new(), |n| n.as_str().to_string())
}

fn value_of(p: &Parts, idx: usize) -> Option<String> {
    let nodes = p.styled.node_data.as_container();
    let info = nodes[NodeId::new(idx)].get_accessibility_info().expect("declared");
    info.accessibility_value.as_ref().map(|v| v.as_str().to_string())
}

fn tab_of(styled: &StyledDom, idx: usize) -> Option<TabIndex> {
    styled.node_data.as_container()[NodeId::new(idx)].get_tab_index()
}

fn is_auto(t: Option<TabIndex>) -> bool {
    matches!(t, Some(TabIndex::Auto))
}

fn is_skipped(t: Option<TabIndex>) -> bool {
    matches!(t, Some(TabIndex::NoKeyboardFocus))
}

#[test]
fn the_graph_its_nodes_and_its_ports_are_declared() {
    let p = parts(three(None).dom());
    assert_eq!(p.graphs.len(), 1, "the graph is one group, named in the engine's word");
    assert_eq!(p.boxes.len(), 3);
    assert_eq!(
        p.boxes.iter().map(|b| name_of(&p, *b)).collect::<Vec<_>>(),
        vec!["Source", "Filter", "Sink"],
        "a node is named by its type"
    );
    assert_eq!(p.deletes.len(), 3, "a close button on each node, named by what it does");
    assert_eq!(p.inputs.len(), 3);
    assert_eq!(p.outputs.len(), 3);
    for port in p.inputs.iter().chain(&p.outputs) {
        assert_eq!(name_of(&p, *port), "signal", "a port is named by its data type");
    }
}

#[test]
fn a_port_says_which_nodes_it_is_wired_to() {
    let mut g = three(None);
    wire(&mut g, 2, 1);
    wire(&mut g, 3, 1);
    let p = parts(g.dom());
    assert_eq!(value_of(&p, p.outputs[0]).as_deref(), Some("Filter, Sink"));
    assert_eq!(value_of(&p, p.inputs[1]).as_deref(), Some("Source"));
    assert_eq!(value_of(&p, p.inputs[2]).as_deref(), Some("Source"));
    assert_eq!(value_of(&p, p.inputs[0]), None, "nothing feeds the source");
    assert_eq!(value_of(&p, p.outputs[1]), None, "the filter feeds nothing");
}

#[test]
fn the_names_a_port_lists_are_capped() {
    let mut g = graph(&[1, 2, 2, 2, 2, 2, 2, 2], &[(0.0, 0.0); 8], None);
    for input in 2..=8 {
        wire(&mut g, input, 1);
    }
    let index = GraphIndex::of(&g);
    let source = &g.nodes.as_ref()[0].node;
    let value = wired_to(&g, &index, source, InputOrOutput::Output(0)).expect("wired");
    let names: Vec<&str> = value.as_str().split(", ").collect();
    assert_eq!(names, vec!["Filter", "Filter", "Filter", "Filter", "Filter", "..."]);
}

#[test]
fn a_dangling_wire_names_nothing() {
    let mut g = three(None);
    g.nodes.as_mut()[0].node.connect_out.push(OutputConnection {
        output_index: 0,
        connects_to: vec![InputNodeAndIndex { node_id: NodeGraphNodeId { inner: 99 }, input_index: 0 }]
            .into(),
    });
    let index = GraphIndex::of(&g);
    let source = &g.nodes.as_ref()[0].node;
    assert!(wired_to(&g, &index, source, InputOrOutput::Output(0)).is_none());
}

#[test]
fn the_graph_has_one_node_stop_and_every_port_is_a_stop() {
    let p = parts(three(None).dom());
    assert!(is_auto(tab_of(&p.styled, p.boxes[0])), "the first node holds the stop");
    assert!(is_skipped(tab_of(&p.styled, p.boxes[1])));
    assert!(is_skipped(tab_of(&p.styled, p.boxes[2])));
    for port in p.inputs.iter().chain(&p.outputs) {
        assert!(is_auto(tab_of(&p.styled, *port)), "a port is reached by Tab");
    }
    let walk = rv::tab_walk(&p.styled, None, true, 7);
    assert_eq!(walk.first(), Some(&node(p.boxes[0])), "Tab enters the graph at its node");
    assert!(!walk.contains(&node(p.boxes[1])) && !walk.contains(&node(p.boxes[2])));
    for port in p.inputs.iter().chain(&p.outputs) {
        assert!(walk.contains(&node(*port)), "Tab reaches every port");
    }
}

#[test]
fn a_graph_culled_to_the_window_keeps_its_stop_on_a_node_it_built() {
    let g = graph(&[1, 2, 3], &[(10_000.0, 10_000.0), (10.0, 10.0), (300.0, 10.0)], None);
    let p = parts(g.dom_in_view(LogicalSize::new(800.0, 600.0)));
    assert_eq!(p.boxes.len(), 2, "the node nowhere near the window has no DOM");
    assert_eq!(name_of(&p, p.boxes[0]), "Filter");
    assert!(is_auto(tab_of(&p.styled, p.boxes[0])));
    assert!(is_skipped(tab_of(&p.styled, p.boxes[1])));
}

#[test]
fn the_arrow_keys_move_the_stop_from_node_to_node() {
    let p = parts(three(None).dom());
    let (_, changes) =
        rv::press(&p.styled, node(p.boxes[0]), K::Right, &[]).expect("a node has a key handler");
    assert_eq!(rv::focus_request(&changes), Some(node(p.boxes[1])));
    assert!(rv::prevented(&changes), "the arrow keys do not scroll the page");
    let mut styled = p.styled.clone();
    rv::apply_tab_index_writes(&mut styled, &changes);
    assert!(is_skipped(tab_of(&styled, p.boxes[0])));
    assert!(is_auto(tab_of(&styled, p.boxes[1])));
    assert!(is_skipped(tab_of(&styled, p.boxes[2])));

    let (_, end) = rv::press(&p.styled, node(p.boxes[0]), K::End, &[]).expect("handler");
    assert_eq!(rv::focus_request(&end), Some(node(p.boxes[2])));
    let (_, home) = rv::press(&p.styled, node(p.boxes[2]), K::Home, &[]).expect("handler");
    assert_eq!(rv::focus_request(&home), Some(node(p.boxes[0])));
    let (_, back) = rv::press(&p.styled, node(p.boxes[2]), K::Up, &[]).expect("handler");
    assert_eq!(rv::focus_request(&back), Some(node(p.boxes[1])));
}

#[test]
fn the_arrow_keys_stop_at_the_ends_and_leave_chords_to_the_app() {
    let p = parts(three(None).dom());
    let (_, at_start) = rv::press(&p.styled, node(p.boxes[0]), K::Left, &[]).expect("handler");
    assert_eq!(rv::focus_request(&at_start), None, "the first node has no node before it");
    let (_, at_end) = rv::press(&p.styled, node(p.boxes[2]), K::Right, &[]).expect("handler");
    assert_eq!(rv::focus_request(&at_end), None, "the last node has none after it");
    let (_, chord) =
        rv::press(&p.styled, node(p.boxes[0]), K::Right, &[K::LAlt]).expect("handler");
    assert_eq!(rv::focus_request(&chord), None);
    assert!(!rv::prevented(&chord), "Alt+arrow is the shell's");
}

#[test]
fn delete_on_a_node_removes_it() {
    let heard_by = log();
    let p = parts(three(Some(&heard_by)).dom());
    let (_, changes) =
        rv::press(&p.styled, node(p.boxes[1]), K::Delete, &[]).expect("a node has a key handler");
    assert_eq!(heard(&heard_by), vec!["removed 2".to_string()]);
    assert!(rv::prevented(&changes));
    let (_, other) = rv::press(&p.styled, node(p.boxes[2]), K::Back, &[]).expect("handler");
    assert!(rv::prevented(&other), "Backspace removes it too");
    assert_eq!(heard(&heard_by).last().map(String::as_str), Some("removed 3"));
}

#[test]
fn enter_on_an_output_and_enter_on_an_input_make_a_wire() {
    let heard_by = log();
    let p = parts(three(Some(&heard_by)).dom());
    let out = node(p.outputs[0]);
    let input = node(p.inputs[2]);

    let (_, first) = rv::press(&p.styled, out, K::Return, &[]).expect("a port has a key handler");
    assert!(rv::prevented(&first));
    assert_eq!(
        rv::announced_states(&first),
        vec![(out, vec![AccessibilityState::Selected])],
        "the picked-up port is told as selected"
    );
    assert!(heard(&heard_by).is_empty(), "one port is no wire");

    let (_, second) = rv::press(&p.styled, input, K::Space, &[]).expect("handler");
    assert_eq!(heard(&heard_by), vec!["connected 3:0 <- 1:0".to_string()]);
    assert_eq!(
        rv::announced_states(&second),
        vec![(out, vec![AccessibilityState::Unselected])],
        "and as not picked up once the wire is made"
    );
}

#[test]
fn the_wire_is_made_from_either_end() {
    let heard_by = log();
    let p = parts(three(Some(&heard_by)).dom());
    rv::press(&p.styled, node(p.inputs[1]), K::Return, &[]).expect("handler");
    rv::press(&p.styled, node(p.outputs[0]), K::Return, &[]).expect("handler");
    assert_eq!(heard(&heard_by), vec!["connected 2:0 <- 1:0".to_string()]);
}

#[test]
fn two_inputs_or_two_outputs_are_no_wire_and_let_go_of_the_pick() {
    let heard_by = log();
    let p = parts(three(Some(&heard_by)).dom());
    let first = node(p.outputs[0]);
    rv::press(&p.styled, first, K::Return, &[]).expect("handler");
    let (_, second) = rv::press(&p.styled, node(p.outputs[1]), K::Return, &[]).expect("handler");
    assert!(heard(&heard_by).is_empty());
    assert_eq!(
        rv::announced_states(&second),
        vec![(first, vec![AccessibilityState::Unselected])],
        "the first port is told as let go"
    );
    let (_, third) = rv::press(&p.styled, node(p.outputs[2]), K::Return, &[]).expect("handler");
    assert_eq!(
        rv::announced_states(&third),
        vec![(node(p.outputs[2]), vec![AccessibilityState::Selected])],
        "the next press starts a new pick"
    );
}

#[test]
fn escape_lets_go_of_the_pick() {
    let heard_by = log();
    let p = parts(three(Some(&heard_by)).dom());
    let out = node(p.outputs[0]);
    rv::press(&p.styled, out, K::Return, &[]).expect("handler");
    let (_, escape) = rv::press(&p.styled, out, K::Escape, &[]).expect("handler");
    assert!(rv::prevented(&escape), "the Escape was this port's");
    assert_eq!(rv::announced_states(&escape), vec![(out, vec![AccessibilityState::Unselected])]);
    let (_, next) = rv::press(&p.styled, node(p.inputs[2]), K::Return, &[]).expect("handler");
    assert!(heard(&heard_by).is_empty(), "the pick was cancelled, so this press picks up");
    assert_eq!(
        rv::announced_states(&next),
        vec![(node(p.inputs[2]), vec![AccessibilityState::Selected])]
    );
}

#[test]
fn escape_with_nothing_picked_is_left_to_the_window() {
    let p = parts(three(None).dom());
    let (_, escape) =
        rv::press(&p.styled, node(p.outputs[0]), K::Escape, &[]).expect("handler");
    assert!(!rv::prevented(&escape), "a dialog around the graph still closes");
    assert!(rv::announced_states(&escape).is_empty());
}

#[test]
fn a_wire_made_with_no_listener_still_ends_the_pick() {
    let p = parts(three(None).dom());
    rv::press(&p.styled, node(p.outputs[0]), K::Return, &[]).expect("handler");
    rv::press(&p.styled, node(p.inputs[2]), K::Return, &[]).expect("handler");
    let (_, next) = rv::press(&p.styled, node(p.outputs[1]), K::Return, &[]).expect("handler");
    assert_eq!(
        rv::announced_states(&next),
        vec![(node(p.outputs[1]), vec![AccessibilityState::Selected])],
        "the press after a wire starts a new pick"
    );
}

#[test]
fn delete_on_a_port_cuts_its_wires() {
    let heard_by = log();
    let p = parts(three(Some(&heard_by)).dom());
    let (_, a) = rv::press(&p.styled, node(p.inputs[1]), K::Delete, &[]).expect("handler");
    assert!(rv::prevented(&a));
    let (_, b) = rv::press(&p.styled, node(p.outputs[0]), K::Back, &[]).expect("handler");
    assert!(rv::prevented(&b));
    assert_eq!(
        heard(&heard_by),
        vec!["input cut 2:0".to_string(), "output cut 1:0".to_string()]
    );
}

#[test]
fn the_other_keys_of_a_port_are_left_alone() {
    let p = parts(three(None).dom());
    for key in [K::A, K::Tab, K::Down] {
        let (_, changes) = rv::press(&p.styled, node(p.inputs[0]), key, &[]).expect("handler");
        assert!(!rv::prevented(&changes), "{key:?}");
        assert!(rv::announced_states(&changes).is_empty(), "{key:?}");
    }
    let (_, chord) =
        rv::press(&p.styled, node(p.inputs[0]), K::Return, &[K::LControl]).expect("handler");
    assert!(!rv::prevented(&chord), "Ctrl+Enter is the app's");
}

#[test]
fn a_click_on_an_output_and_a_click_on_an_input_make_a_wire() {
    let heard_by = log();
    let p = parts(three(Some(&heard_by)).dom());
    let up = EventFilter::Hover(HoverEventFilter::LeftMouseUp);
    rv::fire(&p.styled, node(p.outputs[0]), up).expect("a port takes the click");
    assert!(heard(&heard_by).is_empty(), "one port is no wire");
    rv::fire(&p.styled, node(p.inputs[2]), up).expect("a port takes the click");
    assert_eq!(heard(&heard_by), vec!["connected 3:0 <- 1:0".to_string()]);
}

#[test]
fn a_click_and_a_key_press_pick_and_connect_one_wire() {
    let heard_by = log();
    let p = parts(three(Some(&heard_by)).dom());
    rv::fire(&p.styled, node(p.outputs[1]), EventFilter::Hover(HoverEventFilter::LeftMouseUp))
        .expect("a port takes the click");
    rv::press(&p.styled, node(p.inputs[2]), K::Return, &[]).expect("handler");
    assert_eq!(heard(&heard_by), vec!["connected 3:0 <- 2:0".to_string()], "the two ways share the pick");
}

#[test]
fn a_middle_click_cuts_the_wires_of_a_port() {
    let heard_by = log();
    let p = parts(three(Some(&heard_by)).dom());
    let middle = EventFilter::Hover(HoverEventFilter::MiddleMouseUp);
    rv::fire(&p.styled, node(p.inputs[1]), middle).expect("a port takes the middle click");
    rv::fire(&p.styled, node(p.outputs[0]), middle).expect("a port takes the middle click");
    assert_eq!(
        heard(&heard_by),
        vec!["input cut 2:0".to_string(), "output cut 1:0".to_string()]
    );
}
