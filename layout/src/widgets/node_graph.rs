//! Interactive node graph editor widget.
//!
//! Provides the [`NodeGraph`] widget for building visual node-based editors
//! (e.g. shader graphs, data-flow pipelines). Key types:
//!
//! - [`NodeGraph`] — top-level widget holding nodes, types, and callbacks
//! - [`NodeGraphNode`] — a single node with typed input/output connections and editable fields
//! - [`NodeTypeInfo`] / [`InputOutputInfo`] — metadata describing node types and their I/O ports
//! - [`NodeGraphCallbacks`] — user-provided callbacks for add, remove, drag, connect, etc.
//!
//! A wire between two nodes is five straight pieces (`wire_corners`): a drag moves and stretches them, and draws nothing anew.

use alloc::vec::Vec;
use core::fmt;

use azul_core::{
    a11y::{AccessibilityInfo, AccessibilityRole},
    callbacks::{CoreCallback, CoreCallbackData, Update},
    dom::{Dom, EventFilter, HoverEventFilter, IdOrClass, IdOrClass::Class, IdOrClassVec, TabIndex},
    events::FocusEventFilter,
    geom::{LogicalPosition, LogicalRect, LogicalSize, PhysicalSizeU32},
    menu::{Menu, MenuItem, StringMenuItem},
    refany::{OptionRefAny, RefAny},
    window::CursorPosition::InWindow,
};
use azul_css::css::BoxOrStatic;
#[allow(clippy::wildcard_imports)]
// widget/render module pulls in the css property/value types it builds with
use azul_css::{
    dynamic_selector::{CssPropertyWithConditions, CssPropertyWithConditionsVec},
    props::{
        basic::*,
        layout::*,
        property::{CssProperty, *},
        style::*,
    },
    *,
};

use crate::{
    callbacks::{Callback, CallbackInfo},
    widgets::{
        check_box::{CheckBox, CheckBoxOnToggleCallbackType, CheckBoxState},
        color_input::{ColorInput, ColorInputOnValueChangeCallbackType, ColorInputState},
        file_input::{FileInput, FileInputOnPathChangeCallbackType, FileInputState},
        number_input::{NumberInput, NumberInputOnFocusLostCallbackType, NumberInputState},
        text_input::{TextInput, TextInputOnFocusLostCallbackType, TextInputState},
    },
};

/// Interactive node graph editor widget with typed input/output connections.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct NodeGraph {
    /// Registered node template definitions available to instantiate.
    pub node_types: NodeTypeIdInfoMapVec,
    /// Registered socket data types and visual styling rules.
    pub input_output_types: InputOutputTypeIdInfoMapVec,
    /// Placed node instances keyed by `NodeGraphNodeId`.
    pub nodes: NodeIdNodeMapVec,
    /// Whether multiple independent root output nodes may coexist in the graph.
    pub allow_multiple_root_nodes: bool,
    /// Current pan offset of the node graph viewport canvas.
    pub offset: LogicalPosition,
    /// Visual styling theme applied to nodes, wires, and canvas.
    pub style: NodeGraphStyle,
    /// Callbacks invoked on graph node creation, deletion, dragging, editing, and wiring.
    pub callbacks: NodeGraphCallbacks,
    /// Label displayed in the "Add Node" context menu or button.
    pub add_node_str: AzString,
    /// Canvas zoom scale factor (`1.0` = 100%).
    pub scale_factor: f32,
}

impl Default for NodeGraph {
    fn default() -> Self {
        Self {
            node_types: NodeTypeIdInfoMapVec::from_const_slice(&[]),
            input_output_types: InputOutputTypeIdInfoMapVec::from_const_slice(&[]),
            nodes: NodeIdNodeMapVec::from_const_slice(&[]),
            allow_multiple_root_nodes: false,
            offset: LogicalPosition::zero(),
            style: NodeGraphStyle::Default,
            callbacks: NodeGraphCallbacks::default(),
            add_node_str: AzString::from_const_str(""),
            scale_factor: 1.0,
        }
    }
}

impl NodeGraph {
    /// Generates a new `NodeId` that is unique in the graph
    #[must_use]
    pub fn generate_unique_node_id(&self) -> NodeGraphNodeId {
        NodeGraphNodeId {
            inner: self
                .nodes
                .iter()
                .map(|i| i.node_id.inner)
                .max()
                .unwrap_or(0)
                .saturating_add(1),
        }
    }
}

/// Maps a `NodeTypeId` to its `NodeTypeInfo` metadata.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct NodeTypeIdInfoMap {
    /// Node template identifier key.
    pub node_type_id: NodeTypeId,
    /// Template schema, inputs, outputs, and title describing `node_type_id`.
    pub node_type_info: NodeTypeInfo,
}

impl_option!(
    NodeTypeIdInfoMap,
    OptionNodeTypeIdInfoMap,
    copy = false,
    [Debug, Clone]
);
impl_vec!(
    NodeTypeIdInfoMap,
    NodeTypeIdInfoMapVec,
    NodeTypeIdInfoMapVecDestructor,
    NodeTypeIdInfoMapVecDestructorType,
    NodeTypeIdInfoMapVecSlice,
    OptionNodeTypeIdInfoMap
);
impl_vec_clone!(
    NodeTypeIdInfoMap,
    NodeTypeIdInfoMapVec,
    NodeTypeIdInfoMapVecDestructor
);
impl_vec_mut!(NodeTypeIdInfoMap, NodeTypeIdInfoMapVec);
impl_vec_debug!(NodeTypeIdInfoMap, NodeTypeIdInfoMapVec);

/// Maps an `InputOutputTypeId` to its `InputOutputInfo` metadata.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct InputOutputTypeIdInfoMap {
    /// Socket data type identifier key.
    pub io_type_id: InputOutputTypeId,
    /// Display label and pin color describing `io_type_id`.
    pub io_info: InputOutputInfo,
}

impl_option!(
    InputOutputTypeIdInfoMap,
    OptionInputOutputTypeIdInfoMap,
    copy = false,
    [Debug, Clone]
);
impl_vec!(
    InputOutputTypeIdInfoMap,
    InputOutputTypeIdInfoMapVec,
    InputOutputTypeIdInfoMapVecDestructor,
    InputOutputTypeIdInfoMapVecDestructorType,
    InputOutputTypeIdInfoMapVecSlice,
    OptionInputOutputTypeIdInfoMap
);
impl_vec_clone!(
    InputOutputTypeIdInfoMap,
    InputOutputTypeIdInfoMapVec,
    InputOutputTypeIdInfoMapVecDestructor
);
impl_vec_mut!(InputOutputTypeIdInfoMap, InputOutputTypeIdInfoMapVec);
impl_vec_debug!(InputOutputTypeIdInfoMap, InputOutputTypeIdInfoMapVec);

/// Maps a `NodeGraphNodeId` to its `NodeGraphNode` data.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct NodeIdNodeMap {
    /// Unique identifier of the placed graph node instance.
    pub node_id: NodeGraphNodeId,
    /// Node instance state, position, field values, and connections.
    pub node: NodeGraphNode,
}

impl_option!(
    NodeIdNodeMap,
    OptionNodeIdNodeMap,
    copy = false,
    [Debug, Clone]
);
impl_vec!(
    NodeIdNodeMap,
    NodeIdNodeMapVec,
    NodeIdNodeMapVecDestructor,
    NodeIdNodeMapVecDestructorType,
    NodeIdNodeMapVecSlice,
    OptionNodeIdNodeMap
);
impl_vec_clone!(NodeIdNodeMap, NodeIdNodeMapVec, NodeIdNodeMapVecDestructor);
impl_vec_mut!(NodeIdNodeMap, NodeIdNodeMapVec);
impl_vec_debug!(NodeIdNodeMap, NodeIdNodeMapVec);

/// Visual styling preset for a `NodeGraph` widget.
#[derive(Debug, Copy, Clone)]
#[repr(C)]
pub enum NodeGraphStyle {
    /// Standard default node-graph theme.
    Default,
    // to be extended
}

/// User-provided callbacks for node graph interaction events.
#[derive(Default, Debug, Clone)]
#[repr(C)]
pub struct NodeGraphCallbacks {
    /// Optional callback invoked when a `node added` interaction happens in the `NodeGraph`.
    pub on_node_added: OptionOnNodeAdded,
    /// Optional callback invoked when a `node removed` interaction happens in the `NodeGraph`.
    pub on_node_removed: OptionOnNodeRemoved,
    /// Optional callback invoked when a `node dragged` interaction happens in the `NodeGraph`.
    pub on_node_dragged: OptionOnNodeDragged,
    /// Optional callback invoked when a `node graph dragged` interaction happens in the `NodeGraph`.
    pub on_node_graph_dragged: OptionOnNodeGraphDragged,
    /// Optional callback invoked when a `node connected` interaction happens in the `NodeGraph`.
    pub on_node_connected: OptionOnNodeConnected,
    /// Optional callback invoked when a `node input disconnected` interaction happens in the `NodeGraph`.
    pub on_node_input_disconnected: OptionOnNodeInputDisconnected,
    /// Optional callback invoked when a `node output disconnected` interaction happens in the `NodeGraph`.
    pub on_node_output_disconnected: OptionOnNodeOutputDisconnected,
    /// Optional callback invoked when a `node field edited` interaction happens in the `NodeGraph`.
    pub on_node_field_edited: OptionOnNodeFieldEdited,
}

/// Callback type invoked when a new node is created in a `NodeGraph` widget.
///
/// # Arguments
///
/// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * `info` - Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * `new_node_type` - `NodeTypeId` identifying the schema type of the node.
/// * `new_node_id` - Target `NodeGraphNodeId` identifying the affected node (for example `NodeGraphNodeId { inner: 0 }`).
/// * `new_node_position` - Canvas position `NodeGraphNodePosition` where the node was placed.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type OnNodeAddedCallbackType = extern "C" fn(
    refany: RefAny,
    info: CallbackInfo,
    new_node_type: NodeTypeId,
    new_node_id: NodeGraphNodeId,
    new_node_position: NodeGraphNodePosition,
) -> Update;
impl_widget_callback!(
    OnNodeAdded,
    OptionOnNodeAdded,
    OnNodeAddedCallback,
    OnNodeAddedCallbackType
);

/// Callback type invoked when a node is deleted from a `NodeGraph` widget.
///
/// # Arguments
///
/// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * `info` - Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * `node_id_to_remove` - Target `NodeGraphNodeId` identifying the affected node (for example `NodeGraphNodeId { inner: 0 }`).
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type OnNodeRemovedCallbackType =
    extern "C" fn(refany: RefAny, info: CallbackInfo, node_id_to_remove: NodeGraphNodeId) -> Update;
impl_widget_callback!(
    OnNodeRemoved,
    OptionOnNodeRemoved,
    OnNodeRemovedCallback,
    OnNodeRemovedCallbackType
);

/// Callback type invoked when the `NodeGraph` canvas viewport is panned.
///
/// # Arguments
///
/// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * `info` - Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * `drag_amount` - Cumulative drag delta `GraphDragAmount` recorded during the pointer drag.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type OnNodeGraphDraggedCallbackType =
    extern "C" fn(refany: RefAny, info: CallbackInfo, drag_amount: GraphDragAmount) -> Update;
impl_widget_callback!(
    OnNodeGraphDragged,
    OptionOnNodeGraphDragged,
    OnNodeGraphDraggedCallback,
    OnNodeGraphDraggedCallbackType
);

/// Callback type invoked when a node is dragged inside a `NodeGraph` widget.
///
/// # Arguments
///
/// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * `info` - Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * `node_dragged` - `NodeGraphNodeId` value passed to `OnNodeDraggedCallbackType` (passed as `NodeGraphNodeId`).
/// * `drag_amount` - Cumulative drag delta `NodeDragAmount` recorded during the pointer drag.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type OnNodeDraggedCallbackType = extern "C" fn(
    refany: RefAny,
    info: CallbackInfo,
    node_dragged: NodeGraphNodeId,
    drag_amount: NodeDragAmount,
) -> Update;
impl_widget_callback!(
    OnNodeDragged,
    OptionOnNodeDragged,
    OnNodeDraggedCallback,
    OnNodeDraggedCallbackType
);

/// Callback type invoked when an edge is connected between two sockets in a `NodeGraph` widget.
///
/// # Arguments
///
/// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * `info` - Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * `input` - `NodeGraphNodeId` value passed to `OnNodeConnectedCallbackType` (passed as `NodeGraphNodeId`).
/// * `input_index` - Zero-based slot or field index on the node (for example `0`).
/// * `output` - `NodeGraphNodeId` value passed to `OnNodeConnectedCallbackType` (passed as `NodeGraphNodeId`).
/// * `output_index` - Zero-based slot or field index on the node (for example `0`).
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type OnNodeConnectedCallbackType = extern "C" fn(
    refany: RefAny,
    info: CallbackInfo,
    input: NodeGraphNodeId,
    input_index: usize,
    output: NodeGraphNodeId,
    output_index: usize,
) -> Update;
impl_widget_callback!(
    OnNodeConnected,
    OptionOnNodeConnected,
    OnNodeConnectedCallback,
    OnNodeConnectedCallbackType
);

/// Callback type invoked when a connection is detached from an input socket in a `NodeGraph` widget.
///
/// # Arguments
///
/// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * `info` - Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * `input` - `NodeGraphNodeId` value passed to `OnNodeInputDisconnectedCallbackType` (passed as `NodeGraphNodeId`).
/// * `input_index` - Zero-based slot or field index on the node (for example `0`).
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type OnNodeInputDisconnectedCallbackType = extern "C" fn(
    refany: RefAny,
    info: CallbackInfo,
    input: NodeGraphNodeId,
    input_index: usize,
) -> Update;
impl_widget_callback!(
    OnNodeInputDisconnected,
    OptionOnNodeInputDisconnected,
    OnNodeInputDisconnectedCallback,
    OnNodeInputDisconnectedCallbackType
);

/// Callback type invoked when a connection is detached from an output socket in a `NodeGraph` widget.
///
/// # Arguments
///
/// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * `info` - Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * `output` - `NodeGraphNodeId` value passed to `OnNodeOutputDisconnectedCallbackType` (passed as `NodeGraphNodeId`).
/// * `output_index` - Zero-based slot or field index on the node (for example `0`).
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type OnNodeOutputDisconnectedCallbackType = extern "C" fn(
    refany: RefAny,
    info: CallbackInfo,
    output: NodeGraphNodeId,
    output_index: usize,
) -> Update;
impl_widget_callback!(
    OnNodeOutputDisconnected,
    OptionOnNodeOutputDisconnected,
    OnNodeOutputDisconnectedCallback,
    OnNodeOutputDisconnectedCallbackType
);

/// Callback type invoked when an editable field value changes inside a `NodeGraph` node.
///
/// # Arguments
///
/// * `refany` - Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * `info` - Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * `node_id` - Target `NodeGraphNodeId` identifying the affected node (for example `NodeGraphNodeId { inner: 0 }`).
/// * `field_id` - Zero-based slot or field index on the node (for example `0`).
/// * `node_type` - `NodeTypeId` identifying the schema type of the node.
/// * `new_value` - Updated field value `NodeTypeFieldValue` committed by the user.
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type OnNodeFieldEditedCallbackType = extern "C" fn(
    refany: RefAny,
    info: CallbackInfo,
    node_id: NodeGraphNodeId,
    field_id: usize,
    node_type: NodeTypeId,
    new_value: NodeTypeFieldValue,
) -> Update;
impl_widget_callback!(
    OnNodeFieldEdited,
    OptionOnNodeFieldEdited,
    OnNodeFieldEditedCallback,
    OnNodeFieldEditedCallbackType
);

// Host-invoker plumbing so managed-language closures can be registered for
// every node-graph event once the widget is exposed in api.json (the C API
// does not carry NodeGraph yet; the engine side is ready).
azul_core::impl_managed_callback! {
    wrapper:        OnNodeAddedCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: ON_NODE_ADDED_INVOKER,
    invoker_ty:     AzOnNodeAddedCallbackInvoker,
    thunk_fn:       az_on_node_added_callback_thunk,
    setter_fn:      AzApp_setOnNodeAddedCallbackInvoker,
    from_handle_fn: AzOnNodeAddedCallback_createFromHostHandle,
    from_handle_byref_fn: AzOnNodeAddedCallback_createFromHostHandleByref,
    extra_args:     [ new_node_type: NodeTypeId, new_node_id: NodeGraphNodeId, new_node_position: NodeGraphNodePosition ],
}

azul_core::impl_managed_callback! {
    wrapper:        OnNodeRemovedCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: ON_NODE_REMOVED_INVOKER,
    invoker_ty:     AzOnNodeRemovedCallbackInvoker,
    thunk_fn:       az_on_node_removed_callback_thunk,
    setter_fn:      AzApp_setOnNodeRemovedCallbackInvoker,
    from_handle_fn: AzOnNodeRemovedCallback_createFromHostHandle,
    from_handle_byref_fn: AzOnNodeRemovedCallback_createFromHostHandleByref,
    extra_args:     [ node_id_to_remove: NodeGraphNodeId ],
}

azul_core::impl_managed_callback! {
    wrapper:        OnNodeGraphDraggedCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: ON_NODE_GRAPH_DRAGGED_INVOKER,
    invoker_ty:     AzOnNodeGraphDraggedCallbackInvoker,
    thunk_fn:       az_on_node_graph_dragged_callback_thunk,
    setter_fn:      AzApp_setOnNodeGraphDraggedCallbackInvoker,
    from_handle_fn: AzOnNodeGraphDraggedCallback_createFromHostHandle,
    from_handle_byref_fn: AzOnNodeGraphDraggedCallback_createFromHostHandleByref,
    extra_args:     [ drag_amount: GraphDragAmount ],
}

azul_core::impl_managed_callback! {
    wrapper:        OnNodeDraggedCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: ON_NODE_DRAGGED_INVOKER,
    invoker_ty:     AzOnNodeDraggedCallbackInvoker,
    thunk_fn:       az_on_node_dragged_callback_thunk,
    setter_fn:      AzApp_setOnNodeDraggedCallbackInvoker,
    from_handle_fn: AzOnNodeDraggedCallback_createFromHostHandle,
    from_handle_byref_fn: AzOnNodeDraggedCallback_createFromHostHandleByref,
    extra_args:     [ node_dragged: NodeGraphNodeId, drag_amount: NodeDragAmount ],
}

azul_core::impl_managed_callback! {
    wrapper:        OnNodeConnectedCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: ON_NODE_CONNECTED_INVOKER,
    invoker_ty:     AzOnNodeConnectedCallbackInvoker,
    thunk_fn:       az_on_node_connected_callback_thunk,
    setter_fn:      AzApp_setOnNodeConnectedCallbackInvoker,
    from_handle_fn: AzOnNodeConnectedCallback_createFromHostHandle,
    from_handle_byref_fn: AzOnNodeConnectedCallback_createFromHostHandleByref,
    extra_args:     [ input: NodeGraphNodeId, input_index: usize, output: NodeGraphNodeId, output_index: usize ],
}

azul_core::impl_managed_callback! {
    wrapper:        OnNodeInputDisconnectedCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: ON_NODE_INPUT_DISCONNECTED_INVOKER,
    invoker_ty:     AzOnNodeInputDisconnectedCallbackInvoker,
    thunk_fn:       az_on_node_input_disconnected_callback_thunk,
    setter_fn:      AzApp_setOnNodeInputDisconnectedCallbackInvoker,
    from_handle_fn: AzOnNodeInputDisconnectedCallback_createFromHostHandle,
    from_handle_byref_fn: AzOnNodeInputDisconnectedCallback_createFromHostHandleByref,
    extra_args:     [ input: NodeGraphNodeId, input_index: usize ],
}

azul_core::impl_managed_callback! {
    wrapper:        OnNodeOutputDisconnectedCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: ON_NODE_OUTPUT_DISCONNECTED_INVOKER,
    invoker_ty:     AzOnNodeOutputDisconnectedCallbackInvoker,
    thunk_fn:       az_on_node_output_disconnected_callback_thunk,
    setter_fn:      AzApp_setOnNodeOutputDisconnectedCallbackInvoker,
    from_handle_fn: AzOnNodeOutputDisconnectedCallback_createFromHostHandle,
    from_handle_byref_fn: AzOnNodeOutputDisconnectedCallback_createFromHostHandleByref,
    extra_args:     [ output: NodeGraphNodeId, output_index: usize ],
}

azul_core::impl_managed_callback! {
    wrapper:        OnNodeFieldEditedCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: ON_NODE_FIELD_EDITED_INVOKER,
    invoker_ty:     AzOnNodeFieldEditedCallbackInvoker,
    thunk_fn:       az_on_node_field_edited_callback_thunk,
    setter_fn:      AzApp_setOnNodeFieldEditedCallbackInvoker,
    from_handle_fn: AzOnNodeFieldEditedCallback_createFromHostHandle,
    from_handle_byref_fn: AzOnNodeFieldEditedCallback_createFromHostHandleByref,
    extra_args:     [ node_id: NodeGraphNodeId, field_id: usize, node_type: NodeTypeId, new_value: NodeTypeFieldValue ],
}


/// Unique identifier for an input/output port type.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct InputOutputTypeId {
    /// Unique numeric identifier for a node socket data type.
    pub inner: u64,
}

impl_option!(
    InputOutputTypeId,
    OptionInputOutputTypeId,
    copy = false,
    [Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);
impl_vec!(
    InputOutputTypeId,
    InputOutputTypeIdVec,
    InputOutputTypeIdVecDestructor,
    InputOutputTypeIdVecDestructorType,
    InputOutputTypeIdVecSlice,
    OptionInputOutputTypeId
);
impl_vec_clone!(
    InputOutputTypeId,
    InputOutputTypeIdVec,
    InputOutputTypeIdVecDestructor
);
impl_vec_mut!(InputOutputTypeId, InputOutputTypeIdVec);
impl_vec_debug!(InputOutputTypeId, InputOutputTypeIdVec);

/// Unique identifier for a node type (e.g. "Add", "Multiply").
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct NodeTypeId {
    /// Unique numeric identifier distinguishing registered node template types in a `NodeGraph`.
    pub inner: u64,
}

/// Unique identifier for a node instance within the graph.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct NodeGraphNodeId {
    /// Unique numeric ID distinguishing individual nodes placed in a `NodeGraph`.
    pub inner: u64,
}

/// A single node with typed input/output connections and editable fields.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct NodeGraphNode {
    /// Template type ID defining this node's sockets and title.
    pub node_type: NodeTypeId,
    /// 2D canvas `(x, y)` coordinates of this node's top-left corner.
    pub position: NodeGraphNodePosition,
    /// Ordered editable parameter fields shown inside the node body.
    pub fields: NodeTypeFieldVec,
    /// Incoming wire connections attached to input sockets.
    pub connect_in: InputConnectionVec,
    /// Outgoing wire connections originating from output sockets.
    pub connect_out: OutputConnectionVec,
}

/// A key-value field on a node (e.g. a text input labelled "Name").
#[derive(Debug, Clone)]
#[repr(C)]
pub struct NodeTypeField {
    /// Parameter field label displayed inside the node.
    pub key: AzString,
    /// Current typed parameter value for this field.
    pub value: NodeTypeFieldValue,
}

impl_option!(
    NodeTypeField,
    OptionNodeTypeField,
    copy = false,
    [Debug, Clone]
);
impl_vec!(
    NodeTypeField,
    NodeTypeFieldVec,
    NodeTypeFieldVecDestructor,
    NodeTypeFieldVecDestructorType,
    NodeTypeFieldVecSlice,
    OptionNodeTypeField
);
impl_vec_clone!(NodeTypeField, NodeTypeFieldVec, NodeTypeFieldVecDestructor);
impl_vec_debug!(NodeTypeField, NodeTypeFieldVec);
impl_vec_mut!(NodeTypeField, NodeTypeFieldVec);

/// The value of a node field, determining which widget is rendered.
#[derive(Debug, Clone)]
#[repr(C, u8)]
pub enum NodeTypeFieldValue {
    /// Editable single-line string value inside a graph node.
    TextInput(AzString),
    /// Editable floating-point scalar inside a graph node.
    NumberInput(f32),
    /// Editable boolean toggle inside a graph node.
    CheckBox(bool),
    /// Editable RGBA `ColorU` swatch inside a graph node.
    ColorInput(ColorU),
    /// Editable optional file path string inside a graph node.
    FileInput(OptionString),
}

/// An input port's connections to one or more output ports on other nodes.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct InputConnection {
    /// Zero-based index of this input socket on the node.
    pub input_index: usize,
    /// Upstream `(node_id, output_index)` wire feeding this input socket.
    pub connects_to: OutputNodeAndIndexVec,
}

impl_option!(
    InputConnection,
    OptionInputConnection,
    copy = false,
    [Debug, Clone]
);
impl_vec!(
    InputConnection,
    InputConnectionVec,
    InputConnectionVecDestructor,
    InputConnectionVecDestructorType,
    InputConnectionVecSlice,
    OptionInputConnection
);
impl_vec_clone!(
    InputConnection,
    InputConnectionVec,
    InputConnectionVecDestructor
);
impl_vec_debug!(InputConnection, InputConnectionVec);
impl_vec_mut!(InputConnection, InputConnectionVec);

/// Reference to a specific output port on a node.
#[derive(Copy, Debug, Clone)]
#[repr(C)]
pub struct OutputNodeAndIndex {
    /// Identifier of the upstream node owning the connected output.
    pub node_id: NodeGraphNodeId,
    /// Zero-based output socket index on `node_id`.
    pub output_index: usize,
}

impl_option!(
    OutputNodeAndIndex,
    OptionOutputNodeAndIndex,
    copy = false,
    [Debug, Clone]
);
impl_vec!(
    OutputNodeAndIndex,
    OutputNodeAndIndexVec,
    OutputNodeAndIndexVecDestructor,
    OutputNodeAndIndexVecDestructorType,
    OutputNodeAndIndexVecSlice,
    OptionOutputNodeAndIndex
);
impl_vec_clone!(
    OutputNodeAndIndex,
    OutputNodeAndIndexVec,
    OutputNodeAndIndexVecDestructor
);
impl_vec_debug!(OutputNodeAndIndex, OutputNodeAndIndexVec);
impl_vec_mut!(OutputNodeAndIndex, OutputNodeAndIndexVec);

/// An output port's connections to one or more input ports on other nodes.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct OutputConnection {
    /// Zero-based index of the source output socket on this node.
    pub output_index: usize,
    /// Target `(node_id, input_index)` endpoints wired from this output socket.
    pub connects_to: InputNodeAndIndexVec,
}

impl_option!(
    OutputConnection,
    OptionOutputConnection,
    copy = false,
    [Debug, Clone]
);
impl_vec!(
    OutputConnection,
    OutputConnectionVec,
    OutputConnectionVecDestructor,
    OutputConnectionVecDestructorType,
    OutputConnectionVecSlice,
    OptionOutputConnection
);
impl_vec_clone!(
    OutputConnection,
    OutputConnectionVec,
    OutputConnectionVecDestructor
);
impl_vec_debug!(OutputConnection, OutputConnectionVec);
impl_vec_mut!(OutputConnection, OutputConnectionVec);

/// Reference to a specific input port on a node.
#[derive(Copy, Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct InputNodeAndIndex {
    /// Identifier of the downstream node owning the connected input.
    pub node_id: NodeGraphNodeId,
    /// Zero-based input socket index on `node_id`.
    pub input_index: usize,
}

impl_option!(
    InputNodeAndIndex,
    OptionInputNodeAndIndex,
    copy = false,
    [Debug, Clone]
);
impl_vec!(
    InputNodeAndIndex,
    InputNodeAndIndexVec,
    InputNodeAndIndexVecDestructor,
    InputNodeAndIndexVecDestructorType,
    InputNodeAndIndexVecSlice,
    OptionInputNodeAndIndex
);
impl_vec_clone!(
    InputNodeAndIndex,
    InputNodeAndIndexVec,
    InputNodeAndIndexVecDestructor
);
impl_vec_debug!(InputNodeAndIndex, InputNodeAndIndexVec);
impl_vec_mut!(InputNodeAndIndex, InputNodeAndIndexVec);

/// Metadata describing a node type and its I/O port configuration.
#[derive(Debug, Clone)]
#[repr(C)]
pub struct NodeTypeInfo {
    /// Whether this node type is a "root" type
    pub is_root: bool,
    /// Name of the node type
    pub node_type_name: AzString,
    /// List of inputs for this node
    pub inputs: InputOutputTypeIdVec,
    /// List of outputs for this node
    pub outputs: InputOutputTypeIdVec,
}

/// Display metadata for an input/output port type (name and color).
#[derive(Debug, Clone)]
#[repr(C)]
pub struct InputOutputInfo {
    /// Data type of this input / output
    pub data_type: AzString,
    /// Which color to use for the input / output
    pub color: ColorU,
}

/// Things only relevant to the display of the node in an interactive editor
/// - such as x and y position in the node graph, name, etc.
#[derive(Debug, Copy, Clone)]
#[repr(C)]
pub struct NodeGraphNodePosition {
    /// X Position of the node
    pub x: f32,
    /// Y Position of the node
    pub y: f32,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
#[repr(C)]
pub enum NodeGraphError {
    /// MIME type is not the same (for example: connection "spatialdata/point"
    /// with a node that expects "spatialdata/line")
    NodeMimeTypeMismatch,
    /// Invalid index when accessing a node in / output
    NodeInvalidIndex,
    /// The in-/ output matching encountered a non-existing hash to a node that doesn't exist
    NodeInvalidNode,
    /// Root node is missing from the graph tree
    NoRootNode,
}

impl fmt::Display for NodeGraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use self::NodeGraphError::{
            NoRootNode, NodeInvalidIndex, NodeInvalidNode, NodeMimeTypeMismatch,
        };
        match self {
            NodeMimeTypeMismatch => write!(f, "MIME type mismatch"),
            NodeInvalidIndex => write!(f, "Invalid node index"),
            NodeInvalidNode => write!(f, "Invalid node"),
            NoRootNode => write!(f, "No root node found"),
        }
    }
}

/// Amount (in logical pixels) the entire graph was dragged.
#[derive(Debug, Copy, Clone, PartialEq)]
#[repr(C)]
pub struct GraphDragAmount {
    /// Horizontal canvas pan delta in logical pixels.
    pub x: f32,
    /// Vertical canvas pan delta in logical pixels.
    pub y: f32,
}

/// Amount (in logical pixels) a single node was dragged.
#[derive(Debug, Copy, Clone, PartialEq)]
#[repr(C)]
pub struct NodeDragAmount {
    /// Horizontal node drag delta in canvas units.
    pub x: f32,
    /// Vertical node drag delta in canvas units.
    pub y: f32,
}

impl NodeGraph {
    /// Swaps `self` with an empty `NodeGraph` and returns the previous graph.
    #[must_use]
    pub fn swap_with_default(&mut self) -> Self {
        let mut default = Self::default();
        ::core::mem::swap(&mut default, self);
        default
    }

    /// Connects the current nodes input with another nodes output
    ///
    /// ## Inputs
    ///
    /// - `output_node_id`: The ID of the output node (index in the `NodeGraphs` internal `BTree`)
    /// - `output_index`: The index of the output *on the output node*
    /// - `input_node_id`: Same as `output_node_id`, but for the input node
    /// - `input_index`: Same as `output_index`, but for the input node
    ///
    /// ## Returns
    ///
    /// One of:
    ///
    /// - `NodeGraphError::NodeInvalidNode`: One of the input nodes does not exist
    /// - `NodeGraphError::NodeInvalidIndex`: One node has an invalid `output` or `input` index
    /// - `NodeGraphError::NodeMimeTypeMismatch`: The types of two connected `outputs` and `inputs`
    ///   aren't the same
    /// - `Ok(())`: The connection was established successfully.
    fn connect_input_output(
        &mut self,
        input_node_id: NodeGraphNodeId,
        input_index: usize,
        output_node_id: NodeGraphNodeId,
        output_index: usize,
    ) -> Result<(), NodeGraphError> {
        // Verify that the node type of the connection matches
        self.verify_nodetype_match(output_node_id, output_index, input_node_id, input_index)?;

        // connect input -> output
        if let Some(input_node) = self
            .nodes
            .as_mut()
            .iter_mut()
            .find(|i| i.node_id == input_node_id)
        {
            if let Some(position) = input_node
                .node
                .connect_in
                .as_ref()
                .iter()
                .position(|i| i.input_index == input_index)
            {
                input_node.node.connect_in.as_mut()[position]
                    .connects_to
                    .push(OutputNodeAndIndex {
                        node_id: output_node_id,
                        output_index,
                    });
            } else {
                input_node.node.connect_in.push(InputConnection {
                    input_index,
                    connects_to: vec![OutputNodeAndIndex {
                        node_id: output_node_id,
                        output_index,
                    }]
                    .into(),
                });
            }
        } else {
            return Err(NodeGraphError::NodeInvalidNode);
        }

        // connect output -> input
        if let Some(output_node) = self
            .nodes
            .as_mut()
            .iter_mut()
            .find(|i| i.node_id == output_node_id)
        {
            if let Some(position) = output_node
                .node
                .connect_out
                .as_ref()
                .iter()
                .position(|i| i.output_index == output_index)
            {
                output_node.node.connect_out.as_mut()[position]
                    .connects_to
                    .push(InputNodeAndIndex {
                        node_id: input_node_id,
                        input_index,
                    });
            } else {
                output_node.node.connect_out.push(OutputConnection {
                    output_index,
                    connects_to: vec![InputNodeAndIndex {
                        node_id: input_node_id,
                        input_index,
                    }]
                    .into(),
                });
            }
        } else {
            return Err(NodeGraphError::NodeInvalidNode);
        }

        Ok(())
    }

    /// Disconnect an input if it is connected to an output
    ///
    /// # Inputs
    ///
    /// - `input_node_id`: The ID of the input node (index in the `NodeGraphs` internal `BTree`)
    /// - `input_index`: The index of the input *on the input node*
    ///
    /// # Returns
    ///
    /// - `Err(NodeGraphError::NodeInvalidNode)`: The node at index `input_node_id` does not exist
    /// - `Err(NodeGraphError::NodeInvalidIndex)`: One node has an invalid `input` or `output` index
    /// - `Err(NodeGraphError::NodeMimeTypeMismatch)`: The types of two connected `input` and
    ///   `output` do not match
    /// - `Ok(())`: The disconnection completed successfully.
    fn disconnect_input(
        &mut self,
        input_node_id: NodeGraphNodeId,
        input_index: usize,
    ) -> Result<(), NodeGraphError> {
        let output_connections = {
            let input_node = self
                .nodes
                .as_ref()
                .iter()
                .find(|i| i.node_id == input_node_id)
                .ok_or(NodeGraphError::NodeInvalidNode)?;

            match input_node
                .node
                .connect_in
                .iter()
                .find(|i| i.input_index == input_index)
            {
                None => return Ok(()),
                Some(s) => s.connects_to.clone(),
            }
        };

        // for every output that this input was connected to...
        for OutputNodeAndIndex {
            node_id,
            output_index,
        } in output_connections.as_ref()
        {
            let output_node_id = *node_id;
            let output_index = *output_index;

            // verify that the node type of the connection matches
            self.verify_nodetype_match(output_node_id, output_index, input_node_id, input_index)?;

            // disconnect input -> output

            if let Some(input_node) = self
                .nodes
                .as_mut()
                .iter_mut()
                .find(|i| i.node_id == input_node_id)
            {
                if let Some(position) = input_node
                    .node
                    .connect_in
                    .iter()
                    .position(|i| i.input_index == input_index)
                {
                    input_node.node.connect_in.remove(position);
                }
            } else {
                return Err(NodeGraphError::NodeInvalidNode);
            }

            if let Some(output_node) = self
                .nodes
                .as_mut()
                .iter_mut()
                .find(|i| i.node_id == output_node_id)
            {
                if let Some(position) = output_node
                    .node
                    .connect_out
                    .iter()
                    .position(|i| i.output_index == output_index)
                {
                    output_node.node.connect_out.remove(position);
                }
            } else {
                return Err(NodeGraphError::NodeInvalidNode);
            }
        }

        Ok(())
    }

    /// Disconnect an output if it is connected to an input
    ///
    /// # Inputs
    ///
    /// - `output_node_id`: The ID of the output node (index in the `NodeGraphs` internal `BTree`)
    /// - `output_index`: The index of the output *on the output node*
    ///
    /// # Returns
    ///
    /// - `Err(NodeGraphError::NodeInvalidNode)`: The node at index `output_node_id` does not exist
    /// - `Err(NodeGraphError::NodeInvalidIndex)`: One node has an invalid `input` or `output` index
    /// - `Err(NodeGraphError::NodeMimeTypeMismatch)`: The types of two connected `input` and
    ///   `output` do not match
    /// - `Ok(())`: The disconnection completed successfully.
    fn disconnect_output(
        &mut self,
        output_node_id: NodeGraphNodeId,
        output_index: usize,
    ) -> Result<(), NodeGraphError> {
        let input_connections = {
            let output_node = self
                .nodes
                .as_ref()
                .iter()
                .find(|i| i.node_id == output_node_id)
                .ok_or(NodeGraphError::NodeInvalidNode)?;

            match output_node
                .node
                .connect_out
                .iter()
                .find(|i| i.output_index == output_index)
            {
                None => return Ok(()),
                Some(s) => s.connects_to.clone(),
            }
        };

        for InputNodeAndIndex {
            node_id,
            input_index,
        } in &input_connections
        {
            let input_node_id = *node_id;
            let input_index = *input_index;

            // verify that the node type of the connection matches
            self.verify_nodetype_match(output_node_id, output_index, input_node_id, input_index)?;

            if let Some(output_node) = self
                .nodes
                .as_mut()
                .iter_mut()
                .find(|i| i.node_id == output_node_id)
            {
                if let Some(position) = output_node
                    .node
                    .connect_out
                    .iter()
                    .position(|i| i.output_index == output_index)
                {
                    output_node.node.connect_out.remove(position);
                }
            } else {
                return Err(NodeGraphError::NodeInvalidNode);
            }

            if let Some(input_node) = self
                .nodes
                .as_mut()
                .iter_mut()
                .find(|i| i.node_id == input_node_id)
            {
                if let Some(position) = input_node
                    .node
                    .connect_in
                    .iter()
                    .position(|i| i.input_index == input_index)
                {
                    input_node.node.connect_in.remove(position);
                }
            } else {
                return Err(NodeGraphError::NodeInvalidNode);
            }
        }

        Ok(())
    }

    /// Verifies that the node types of two connections match
    fn verify_nodetype_match(
        &self,
        output_node_id: NodeGraphNodeId,
        output_index: usize,
        input_node_id: NodeGraphNodeId,
        input_index: usize,
    ) -> Result<(), NodeGraphError> {
        let output_node = self
            .nodes
            .iter()
            .find(|i| i.node_id == output_node_id)
            .ok_or(NodeGraphError::NodeInvalidNode)?;

        let output_node_type = self
            .node_types
            .iter()
            .find(|i| i.node_type_id == output_node.node.node_type)
            .ok_or(NodeGraphError::NodeInvalidNode)?;

        let output_type = output_node_type
            .node_type_info
            .outputs
            .as_ref()
            .get(output_index)
            .copied()
            .ok_or(NodeGraphError::NodeInvalidIndex)?;

        let input_node = self
            .nodes
            .iter()
            .find(|i| i.node_id == input_node_id)
            .ok_or(NodeGraphError::NodeInvalidNode)?;

        let input_node_type = self
            .node_types
            .iter()
            .find(|i| i.node_type_id == input_node.node.node_type)
            .ok_or(NodeGraphError::NodeInvalidNode)?;

        let input_type = input_node_type
            .node_type_info
            .inputs
            .as_ref()
            .get(input_index)
            .copied()
            .ok_or(NodeGraphError::NodeInvalidIndex)?;

        // Input / Output do not have the same TypeId
        if input_type != output_type {
            return Err(NodeGraphError::NodeMimeTypeMismatch);
        }

        Ok(())
    }

    /// Builds the full `NodeGraph` DOM eagerly (prefer `dom_in_view` for large graphs with hundreds of nodes).
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `NodeGraph::dom`.
    #[must_use]
    pub fn dom(self) -> Dom {
        crate::widgets::ua_layout::defaults_below_the_apps_css(self.dom_with_defaults())
    }

    /// [`Self::dom`] before the layout defaults of its root move below the app's css.
    fn dom_with_defaults(self) -> Dom {
        self.dom_in_view(LogicalSize::zero())
    }

    /// Builds the `NodeGraph` DOM culled to nodes and connections within or near `view_size` (falls back to full `dom` if `view_size` is non-positive).
    ///
    /// # Arguments
    ///
    /// * `view_size` - View size parameter (`LogicalSize`, for example `LogicalSize::new(320.0, 240.0)`).
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `NodeGraph::dom_in_view`.
    #[must_use]
    pub fn dom_in_view(self, view_size: LogicalSize) -> Dom {
        self.dom_in_view_as(view_size, pan_mode())
    }

    /// [`Self::dom_in_view`] with the graph's offset carried as `pan` says
    /// ([`PanMode`]); the dataset records it for the callbacks.
    #[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
    fn dom_in_view_as(self, view_size: LogicalSize, pan: PanMode) -> Dom {
        let view = ViewWindow::new(view_size);
        static NODEGRAPH_CLASS: &[IdOrClass] = &[Class(AzString::from_const_str("nodegraph"))];

        static NODEGRAPH_BACKGROUND: &[StyleBackgroundContent] = &[StyleBackgroundContent::Image(
            AzString::from_const_str("nodegraph-background"),
        )];

        static NODEGRAPH_NODES_CONTAINER_CLASS: &[IdOrClass] =
            &[Class(AzString::from_const_str("nodegraph-nodes-container"))];

        static NODEGRAPH_NODES_CONTAINER_PROPS: &[CssPropertyWithConditions] = &[
            CssPropertyWithConditions::simple(CssProperty::flex_grow(LayoutFlexGrow::const_new(1))),
            CssPropertyWithConditions::simple(CssProperty::position(LayoutPosition::Absolute)),
        ];

        let nodegraph_wrapper_props = vec![
            // A flex container: the `.nodegraph` box inside it declares `flex-grow: 1` and no size,
            // and every node and wire in it is absolutely placed. In a block wrapper the box is as
            // tall as its content, 0 px, and its `overflow: hidden` clips every node and wire. In a
            // flex container it fills the wrapper: `flex-grow` along the row, the default stretch
            // across it.
            CssPropertyWithConditions::simple(CssProperty::Display(LayoutDisplayValue::Exact(
                LayoutDisplay::Flex,
            ))),
            CssPropertyWithConditions::simple(CssProperty::overflow_x(LayoutOverflow::Hidden)),
            CssPropertyWithConditions::simple(CssProperty::overflow_y(LayoutOverflow::Hidden)),
            CssPropertyWithConditions::simple(CssProperty::flex_grow(LayoutFlexGrow::const_new(1))),
            CssPropertyWithConditions::simple(CssProperty::background_content(
                StyleBackgroundContentVec::from_const_slice(NODEGRAPH_BACKGROUND),
            )),
            CssPropertyWithConditions::simple(CssProperty::background_repeat(
                vec![StyleBackgroundRepeat::PatternRepeat].into(),
            )),
            CssPropertyWithConditions::simple(CssProperty::background_position(
                vec![StyleBackgroundPosition {
                    horizontal: BackgroundPositionHorizontal::Exact(PixelValue::const_px(0)),
                    vertical: BackgroundPositionVertical::Exact(PixelValue::const_px(0)),
                }]
                .into(),
            )),
        ];

        let nodegraph_props = vec![
            CssPropertyWithConditions::simple(CssProperty::overflow_x(LayoutOverflow::Hidden)),
            CssPropertyWithConditions::simple(CssProperty::overflow_y(LayoutOverflow::Hidden)),
            CssPropertyWithConditions::simple(CssProperty::flex_grow(LayoutFlexGrow::const_new(1))),
            CssPropertyWithConditions::simple(CssProperty::position(LayoutPosition::Relative)),
        ];

        let marker_prefix = next_marker_prefix();
        let connections_marker: AzString = format!("{}-connections", marker_prefix.as_str()).into();

        let index = GraphIndex::of(&self);
        let callbacks = self.callbacks.clone();
        let culled = view.map(|view| CulledDom::of(&self, &index, view));
        // The graph MOVES into the dataset - a render makes no copy of it -
        // and the build reads it back from there (`graph`, below).
        let node_graph_local_dataset = RefAny::new(NodeGraphLocalDataset {
            node_graph: self,
            index,
            last_input_or_output_clicked: None,
            active_node_being_dragged: None,
            marker_prefix: marker_prefix.clone(),
            callbacks,
            culled,
            graph_dragged: false,
            pan,
            picked_port: None,
        });
        // A second handle on the dataset, borrowed shared until the DOM is
        // built: the nodes' datasets take clones of the first handle, and
        // `render_node` reads the port types through them, shared too.
        let mut graph_handle = node_graph_local_dataset.clone();
        let Some(dataset) = graph_handle.downcast_ref::<NodeGraphLocalDataset>() else {
            // Not reached: the dataset was made just above, nothing borrows it.
            return Dom::create_div();
        };
        let graph = &dataset.node_graph;
        let index = &dataset.index;

        let context_menu = Menu::create(
            vec![MenuItem::String(
                StringMenuItem::create(graph.add_node_str.clone()).with_children(
                    graph.node_types
                        .iter()
                        .map(
                            |NodeTypeIdInfoMap {
                                 node_type_id,
                                 node_type_info,
                             }| {
                                let context_menu_local_dataset =
                                    RefAny::new(ContextMenuEntryLocalDataset {
                                        node_type: *node_type_id,
                                        // RefAny<NodeGraphLocalDataset>
                                        backref: node_graph_local_dataset.clone(),
                                    });

                                MenuItem::String(
                                    StringMenuItem::create(node_type_info.node_type_name.clone())
                                        .with_callback(
                                            context_menu_local_dataset,
                                            nodegraph_context_menu_click as usize,
                                        ),
                                )
                            },
                        )
                        .collect::<Vec<_>>()
                        .into(),
                ),
            )]
            .into(),
        );

        let mut first_node = true;
        let dom = Dom::create_div()
            .with_css_props(nodegraph_wrapper_props.into())
            .with_context_menu(context_menu)
            .with_children(
                vec![Dom::create_div()
                    .with_ids_and_classes(IdOrClassVec::from_const_slice(NODEGRAPH_CLASS))
                    .with_css_props(nodegraph_props.into())
                    // The graph is a group of nodes: its name is the engine's word.
                    .with_accessibility_info(AccessibilityInfo {
                        role: AccessibilityRole::Grouping,
                        accessibility_name: Some(AzString::tr("azul-graph-label")).into(),
                        ..Default::default()
                    })
                    .with_callbacks(
                        vec![
                            CoreCallbackData {
                                event: EventFilter::Hover(HoverEventFilter::MouseMove),
                                refany: node_graph_local_dataset.clone(),
                                callback: CoreCallback {
                                    cb: nodegraph_drag_graph_or_nodes as usize,
                                    ctx: OptionRefAny::None,
                                },
                            },
                            CoreCallbackData {
                                event: EventFilter::Hover(HoverEventFilter::LeftMouseUp),
                                refany: node_graph_local_dataset.clone(),
                                callback: CoreCallback {
                                    cb: nodegraph_unset_active_node as usize,
                                    ctx: OptionRefAny::None,
                                },
                            },
                        ]
                        .into(),
                    )
                    .with_children({
                        vec![
                            // connections
                            render_connections(
                                graph,
                                index,
                                connections_marker,
                                view.as_ref(),
                                pan,
                            ),
                            // nodes
                            graph.nodes
                                .iter()
                                .filter_map(|NodeIdNodeMap { node_id, node }| {
                                    let node_type_info =
                                        index.node_type(graph, node.node_type)?;
                                    // A node nowhere near the box gets no DOM.
                                    if let Some(view) = view.as_ref() {
                                        if !node_in_view(
                                            graph,
                                            &node_type_info.node_type_info,
                                            node,
                                            view,
                                        ) {
                                            return None;
                                        }
                                    }
                                    let node_local_dataset = NodeLocalDataset {
                                        node_id: *node_id,
                                        backref: node_graph_local_dataset.clone(),
                                    };

                                    // The first node with DOM holds the graph's one Tab stop; the arrow
                                    // keys move it from node to node.
                                    let stop = core::mem::take(&mut first_node);
                                    Some(render_node(
                                        node,
                                        offset_in_boxes(graph, pan),
                                        &node_type_info.node_type_info,
                                        node_local_dataset,
                                        graph.scale_factor,
                                        node_marker(&marker_prefix, *node_id),
                                        stop,
                                    ))
                                })
                                .collect::<Dom>()
                                .with_ids_and_classes(IdOrClassVec::from_const_slice(
                                    NODEGRAPH_NODES_CONTAINER_CLASS,
                                ))
                                .with_css_props(container_props(
                                    NODEGRAPH_NODES_CONTAINER_PROPS,
                                    graph,
                                    pan,
                                )),
                        ]
                        .into()
                    })]
                .into(),
            )
            .with_dataset(Some(node_graph_local_dataset).into())
            // The wrapper's marker: what the context-menu callback resolves
            // to place a new node relative to this graph's on-screen box.
            .with_marker(Some(marker_prefix).into());
        // The DOM is built: the dataset is the callbacks' to borrow.
        drop(dataset);
        dom
    }
}

/// Process-unique prefix for one `NodeGraph::dom()` render's marker strings.
/// The prefix (and every marker derived from it) is rebuilt together with the
/// dataset that stores it on each `layout()` pass, so lookups made through
/// the live dataset always match the live DOM. Minted by
/// [`crate::uuid::Uuid::short`], the process's mint for marker strings.
fn next_marker_prefix() -> AzString {
    format!("azul-nodegraph-{}", crate::uuid::Uuid::short().as_str()).into()
}

/// Marker string of one visual node: `{prefix}-node-{id}`.
fn node_marker(prefix: &AzString, node_id: NodeGraphNodeId) -> AzString {
    format!("{}-node-{:x}", prefix.as_str(), node_id.inner).into()
}

// dataset set on the top-level nodegraph node,
// containing all the state of the node graph
struct NodeGraphLocalDataset {
    node_graph: NodeGraph,
    /// Where the ids of `node_graph` stand in its lists, made once with the
    /// dataset: the callbacks move nodes and wire ports, they never add,
    /// remove or reorder a node or a type.
    index: GraphIndex,
    last_input_or_output_clicked: Option<(NodeGraphNodeId, InputOrOutput)>,
    /// The graph node currently being dragged. Its VISUAL node is resolved
    /// via `node_marker(&marker_prefix, id)` — no dataset handle needed.
    active_node_being_dragged: Option<NodeGraphNodeId>,
    /// Prefix of this render's marker strings (see `next_marker_prefix`):
    /// the wrapper carries `{prefix}`, the connections container
    /// `{prefix}-connections`, each visual node `{prefix}-node-{id}`.
    /// Replaces the old empty-marker-dataset type searches
    /// (`get_node_id_of_root_dataset`), which were ambiguous the moment two
    /// datasets of one type existed.
    marker_prefix: AzString,
    callbacks: NodeGraphCallbacks,
    /// What this render gave DOM to when it culled the graph to the box it is
    /// shown in ([`NodeGraph::dom_in_view`]), `None` for a graph rendered
    /// whole: a node or connection that a pan brings near the box and that is
    /// not in here has no DOM until the graph is built again at the offset the
    /// pan ended at ([`pan_needs_rebuild`]).
    culled: Option<CulledDom>,
    /// The graph itself (not a node) was dragged since the button went down.
    graph_dragged: bool,
    /// How this render carries the graph's offset ([`PanMode`]): what a pan
    /// and a node drag write, and what the end of a gesture hands back.
    pan: PanMode,
    /// The port a key picked up (`last_input_or_output_clicked`), so its state can be told as
    /// not picked up once it is connected or the pick is cancelled.
    picked_port: Option<azul_core::dom::DomNodeId>,
}

struct ContextMenuEntryLocalDataset {
    node_type: NodeTypeId,
    backref: RefAny, // RefAny<NodeGraphLocalDataset>
}

struct NodeLocalDataset {
    node_id: NodeGraphNodeId,
    backref: RefAny, // RefAny<NodeGraphLocalDataset>
}

#[derive(Debug, Copy, Clone)]
enum InputOrOutput {
    Input(usize),
    Output(usize),
}

struct NodeInputOutputLocalDataset {
    io_id: InputOrOutput,
    backref: RefAny, // RefAny<NodeLocalDataset>
}

struct NodeFieldLocalDataset {
    field_idx: usize,
    backref: RefAny, // RefAny<NodeLocalDataset>
}

#[derive(Copy, Clone)]
struct ConnectionLocalDataset {
    out_node_id: NodeGraphNodeId,
    out_idx: usize,
    in_node_id: NodeGraphNodeId,
    in_idx: usize,
    swap_vert: bool,
    swap_horz: bool,
    color: ColorU,
}

#[allow(clippy::float_cmp)] // intentional exact compare: change-detection / identity fast-path / cache-key match
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine
                                 // (one branch per case)
fn render_node(
    node: &NodeGraphNode,
    graph_offset: (f32, f32),
    node_info: &NodeTypeInfo,
    mut node_local_dataset: NodeLocalDataset,
    scale_factor: f32,
    visual_marker: AzString,
    tab_stop: bool,
) -> Dom {
    use azul_core::dom::{
        CssPropertyWithConditions, CssPropertyWithConditionsVec, Dom, DomVec, IdOrClass,
        IdOrClass::Class, IdOrClassVec,
    };
    #[allow(clippy::wildcard_imports)]
    // widget/render module pulls in the css property/value types it builds with
    use azul_css::*;

    const STRING_9416190750059025162: AzString = AzString::from_const_str("Material Icons");
    const STRING_16146701490593874959: AzString = AzString::from_const_str("system:ui");
    const STYLE_BACKGROUND_CONTENT_524016094839686509_ITEMS: &[StyleBackgroundContent] =
        &[StyleBackgroundContent::Color(ColorU {
            r: 34,
            g: 34,
            b: 34,
            a: 255,
        })];
    const STYLE_BACKGROUND_CONTENT_10430246856047584562_ITEMS: &[StyleBackgroundContent] =
        &[StyleBackgroundContent::LinearGradient(LinearGradient {
            direction: Direction::FromTo(DirectionCorners {
                dir_from: DirectionCorner::Left,
                dir_to: DirectionCorner::Right,
            }),
            extend_mode: ExtendMode::Clamp,
            stops: NormalizedLinearColorStopVec::from_const_slice(
                LINEAR_COLOR_STOP_4373556077110009258_ITEMS,
            ),
        })];
    const STYLE_BACKGROUND_CONTENT_11535310356736632656_ITEMS: &[StyleBackgroundContent] =
        &[StyleBackgroundContent::RadialGradient(RadialGradient {
            shape: Shape::Ellipse,
            extend_mode: ExtendMode::Clamp,
            position: StyleBackgroundPosition {
                horizontal: BackgroundPositionHorizontal::Left,
                vertical: BackgroundPositionVertical::Top,
            },
            size: RadialGradientSize::FarthestCorner,
            stops: NormalizedLinearColorStopVec::from_const_slice(
                LINEAR_COLOR_STOP_15596411095679453272_ITEMS,
            ),
        })];
    const STYLE_BACKGROUND_CONTENT_11936041127084538304_ITEMS: &[StyleBackgroundContent] =
        &[StyleBackgroundContent::LinearGradient(LinearGradient {
            direction: Direction::FromTo(DirectionCorners {
                dir_from: DirectionCorner::Right,
                dir_to: DirectionCorner::Left,
            }),
            extend_mode: ExtendMode::Clamp,
            stops: NormalizedLinearColorStopVec::from_const_slice(
                LINEAR_COLOR_STOP_4373556077110009258_ITEMS,
            ),
        })];
    const STYLE_BACKGROUND_CONTENT_15813232491335471489_ITEMS: &[StyleBackgroundContent] =
        &[StyleBackgroundContent::Color(ColorU {
            r: 0,
            g: 0,
            b: 0,
            a: 85,
        })];
    const STYLE_BACKGROUND_CONTENT_17648039690071193942_ITEMS: &[StyleBackgroundContent] =
        &[StyleBackgroundContent::LinearGradient(LinearGradient {
            direction: Direction::FromTo(DirectionCorners {
                dir_from: DirectionCorner::Top,
                dir_to: DirectionCorner::Bottom,
            }),
            extend_mode: ExtendMode::Clamp,
            stops: NormalizedLinearColorStopVec::from_const_slice(
                LINEAR_COLOR_STOP_7397113864565941600_ITEMS,
            ),
        })];
    const STYLE_TRANSFORM_347117342922946953_ITEMS: &[StyleTransform] =
        &[StyleTransform::Translate(StyleTransformTranslate2D {
            x: PixelValue::const_px(200),
            y: PixelValue::const_px(100),
        })];
    // The close button (22 px with its border) starts at the left padding edge of the node, 11 px
    // from its left side. 218 px further, it covers 229 to 251: the right end of the 250 px wide node.
    const STYLE_TRANSFORM_14683950870521466298_ITEMS: &[StyleTransform] =
        &[StyleTransform::Translate(StyleTransformTranslate2D {
            x: PixelValue::const_px(218),
            y: PixelValue::const_px(-10),
        })];
    const STYLE_FONT_FAMILY_8122988506401935406_ITEMS: &[StyleFontFamily] =
        &[StyleFontFamily::System(STRING_16146701490593874959)];
    const STYLE_FONT_FAMILY_11383897783350685780_ITEMS: &[StyleFontFamily] =
        &[StyleFontFamily::System(STRING_9416190750059025162)];
    const LINEAR_COLOR_STOP_4373556077110009258_ITEMS: &[NormalizedLinearColorStop] = &[
        NormalizedLinearColorStop {
            offset_px: FloatValue::const_new(0),
            offset: PercentageValue::const_new(20),
            color: ColorOrSystem::color(ColorU {
                r: 0,
                g: 0,
                b: 0,
                a: 204,
            }),
        },
        NormalizedLinearColorStop {
            offset_px: FloatValue::const_new(0),
            offset: PercentageValue::const_new(100),
            color: ColorOrSystem::color(ColorU {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            }),
        },
    ];
    const LINEAR_COLOR_STOP_7397113864565941600_ITEMS: &[NormalizedLinearColorStop] = &[
        NormalizedLinearColorStop {
            offset_px: FloatValue::const_new(0),
            offset: PercentageValue::const_new(0),
            color: ColorOrSystem::color(ColorU {
                r: 229,
                g: 57,
                b: 53,
                a: 255,
            }),
        },
        NormalizedLinearColorStop {
            offset_px: FloatValue::const_new(0),
            offset: PercentageValue::const_new(100),
            color: ColorOrSystem::color(ColorU {
                r: 227,
                g: 93,
                b: 91,
                a: 255,
            }),
        },
    ];
    const LINEAR_COLOR_STOP_15596411095679453272_ITEMS: &[NormalizedLinearColorStop] = &[
        NormalizedLinearColorStop {
            offset_px: FloatValue::const_new(0),
            offset: PercentageValue::const_new(0),
            color: ColorOrSystem::color(ColorU {
                r: 47,
                g: 49,
                b: 54,
                a: 255,
            }),
        },
        NormalizedLinearColorStop {
            offset_px: FloatValue::const_new(0),
            offset: PercentageValue::const_new(50),
            color: ColorOrSystem::color(ColorU {
                r: 47,
                g: 49,
                b: 54,
                a: 255,
            }),
        },
        NormalizedLinearColorStop {
            offset_px: FloatValue::const_new(0),
            offset: PercentageValue::const_new(100),
            color: ColorOrSystem::color(ColorU {
                r: 32,
                g: 34,
                b: 37,
                a: 255,
            }),
        },
    ];

    const CSS_MATCH_10339190304804100510_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .node_output_wrapper
        CssPropertyWithConditions::simple(CssProperty::Display(LayoutDisplayValue::Exact(
            LayoutDisplay::Flex,
        ))),
        CssPropertyWithConditions::simple(CssProperty::FlexDirection(
            LayoutFlexDirectionValue::Exact(LayoutFlexDirection::Column),
        )),
        CssPropertyWithConditions::simple(CssProperty::Left(LayoutLeftValue::Exact(LayoutLeft {
            inner: PixelValue::const_px(0),
        }))),
        CssPropertyWithConditions::simple(CssProperty::OverflowX(LayoutOverflowValue::Exact(
            LayoutOverflow::Visible,
        ))),
        CssPropertyWithConditions::simple(CssProperty::OverflowY(LayoutOverflowValue::Exact(
            LayoutOverflow::Visible,
        ))),
        CssPropertyWithConditions::simple(CssProperty::Position(LayoutPositionValue::Exact(
            LayoutPosition::Absolute,
        ))),
    ];
    const CSS_MATCH_10339190304804100510: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_10339190304804100510_PROPERTIES);

    const CSS_MATCH_11452431279102104133_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .node_input_connection_label
        CssPropertyWithConditions::simple(CssProperty::FontFamily(StyleFontFamilyVecValue::Exact(
            StyleFontFamilyVec::from_const_slice(STYLE_FONT_FAMILY_8122988506401935406_ITEMS),
        ))),
        CssPropertyWithConditions::simple(CssProperty::FontSize(StyleFontSizeValue::Exact(
            StyleFontSize {
                inner: PixelValue::const_px(12),
            },
        ))),
        CssPropertyWithConditions::simple(CssProperty::Height(LayoutHeightValue::Exact(
            LayoutHeight::Px(PixelValue::const_px(15)),
        ))),
        CssPropertyWithConditions::simple(CssProperty::TextAlign(StyleTextAlignValue::Exact(
            StyleTextAlign::Right,
        ))),
        CssPropertyWithConditions::simple(CssProperty::Width(LayoutWidthValue::Exact(
            LayoutWidth::Px(PixelValue::const_px(100)),
        ))),
    ];
    const CSS_MATCH_11452431279102104133: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_11452431279102104133_PROPERTIES);

    const CSS_MATCH_1173826950760010563_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .node_configuration_field_value:focus
        CssPropertyWithConditions::simple(CssProperty::BorderTopColor(
            StyleBorderTopColorValue::Exact(StyleBorderTopColor {
                inner: ColorU {
                    r: 0,
                    g: 131,
                    b: 176,
                    a: 119,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderRightColor(
            StyleBorderRightColorValue::Exact(StyleBorderRightColor {
                inner: ColorU {
                    r: 0,
                    g: 131,
                    b: 176,
                    a: 119,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderLeftColor(
            StyleBorderLeftColorValue::Exact(StyleBorderLeftColor {
                inner: ColorU {
                    r: 0,
                    g: 131,
                    b: 176,
                    a: 119,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderBottomColor(
            StyleBorderBottomColorValue::Exact(StyleBorderBottomColor {
                inner: ColorU {
                    r: 0,
                    g: 131,
                    b: 176,
                    a: 119,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderTopStyle(
            StyleBorderTopStyleValue::Exact(StyleBorderTopStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderRightStyle(
            StyleBorderRightStyleValue::Exact(StyleBorderRightStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderLeftStyle(
            StyleBorderLeftStyleValue::Exact(StyleBorderLeftStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderBottomStyle(
            StyleBorderBottomStyleValue::Exact(StyleBorderBottomStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderTopWidth(
            LayoutBorderTopWidthValue::Exact(LayoutBorderTopWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderRightWidth(
            LayoutBorderRightWidthValue::Exact(LayoutBorderRightWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderLeftWidth(
            LayoutBorderLeftWidthValue::Exact(LayoutBorderLeftWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderBottomWidth(
            LayoutBorderBottomWidthValue::Exact(LayoutBorderBottomWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        // .node_configuration_field_value
        CssPropertyWithConditions::simple(CssProperty::AlignItems(LayoutAlignItemsValue::Exact(
            LayoutAlignItems::Center,
        ))),
        CssPropertyWithConditions::simple(CssProperty::BackgroundContent(
            StyleBackgroundContentVecValue::Exact(StyleBackgroundContentVec::from_const_slice(
                STYLE_BACKGROUND_CONTENT_524016094839686509_ITEMS,
            )),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderTopColor(
            StyleBorderTopColorValue::Exact(StyleBorderTopColor {
                inner: ColorU {
                    r: 54,
                    g: 57,
                    b: 63,
                    a: 255,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderRightColor(
            StyleBorderRightColorValue::Exact(StyleBorderRightColor {
                inner: ColorU {
                    r: 54,
                    g: 57,
                    b: 63,
                    a: 255,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderLeftColor(
            StyleBorderLeftColorValue::Exact(StyleBorderLeftColor {
                inner: ColorU {
                    r: 54,
                    g: 57,
                    b: 63,
                    a: 255,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderBottomColor(
            StyleBorderBottomColorValue::Exact(StyleBorderBottomColor {
                inner: ColorU {
                    r: 54,
                    g: 57,
                    b: 63,
                    a: 255,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderTopStyle(
            StyleBorderTopStyleValue::Exact(StyleBorderTopStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderRightStyle(
            StyleBorderRightStyleValue::Exact(StyleBorderRightStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderLeftStyle(
            StyleBorderLeftStyleValue::Exact(StyleBorderLeftStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderBottomStyle(
            StyleBorderBottomStyleValue::Exact(StyleBorderBottomStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderTopWidth(
            LayoutBorderTopWidthValue::Exact(LayoutBorderTopWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderRightWidth(
            LayoutBorderRightWidthValue::Exact(LayoutBorderRightWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderLeftWidth(
            LayoutBorderLeftWidthValue::Exact(LayoutBorderLeftWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderBottomWidth(
            LayoutBorderBottomWidthValue::Exact(LayoutBorderBottomWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::FlexGrow(LayoutFlexGrowValue::Exact(
            LayoutFlexGrow {
                inner: FloatValue::const_new(1),
            },
        ))),
        CssPropertyWithConditions::simple(CssProperty::TextAlign(StyleTextAlignValue::Exact(
            StyleTextAlign::Left,
        ))),
    ];
    const CSS_MATCH_1173826950760010563: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_1173826950760010563_PROPERTIES);

    const CSS_MATCH_1198521124955124418_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .node_configuration_field_label
        CssPropertyWithConditions::simple(CssProperty::AlignItems(LayoutAlignItemsValue::Exact(
            LayoutAlignItems::Center,
        ))),
        CssPropertyWithConditions::simple(CssProperty::FlexGrow(LayoutFlexGrowValue::Exact(
            LayoutFlexGrow {
                inner: FloatValue::const_new(1),
            },
        ))),
        CssPropertyWithConditions::simple(CssProperty::MaxWidth(LayoutMaxWidthValue::Exact(
            LayoutMaxWidth {
                inner: PixelValue::const_px(120),
            },
        ))),
        CssPropertyWithConditions::simple(CssProperty::PaddingLeft(LayoutPaddingLeftValue::Exact(
            LayoutPaddingLeft {
                inner: PixelValue::const_px(10),
            },
        ))),
        CssPropertyWithConditions::simple(CssProperty::TextAlign(StyleTextAlignValue::Exact(
            StyleTextAlign::Left,
        ))),
    ];
    const CSS_MATCH_1198521124955124418: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_1198521124955124418_PROPERTIES);

    const CSS_MATCH_12038890904436132038_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .node_output_connection_label_wrapper
        CssPropertyWithConditions::simple(CssProperty::BackgroundContent(
            StyleBackgroundContentVecValue::Exact(StyleBackgroundContentVec::from_const_slice(
                STYLE_BACKGROUND_CONTENT_10430246856047584562_ITEMS,
            )),
        )),
        CssPropertyWithConditions::simple(CssProperty::PaddingLeft(LayoutPaddingLeftValue::Exact(
            LayoutPaddingLeft {
                inner: PixelValue::const_px(5),
            },
        ))),
    ];
    const CSS_MATCH_12038890904436132038: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_12038890904436132038_PROPERTIES);

    const CSS_MATCH_12400244273289328300_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .node_output_container
        CssPropertyWithConditions::simple(CssProperty::Display(LayoutDisplayValue::Exact(
            LayoutDisplay::Flex,
        ))),
        CssPropertyWithConditions::simple(CssProperty::FlexDirection(
            LayoutFlexDirectionValue::Exact(LayoutFlexDirection::Row),
        )),
        CssPropertyWithConditions::simple(CssProperty::MarginTop(LayoutMarginTopValue::Exact(
            LayoutMarginTop {
                inner: PixelValue::const_px(10),
            },
        ))),
    ];
    const CSS_MATCH_12400244273289328300: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_12400244273289328300_PROPERTIES);

    const CSS_MATCH_14906563417280941890_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .outputs
        CssPropertyWithConditions::simple(CssProperty::FlexGrow(LayoutFlexGrowValue::Exact(
            LayoutFlexGrow {
                inner: FloatValue::const_new(0),
            },
        ))),
        CssPropertyWithConditions::simple(CssProperty::OverflowX(LayoutOverflowValue::Exact(
            LayoutOverflow::Visible,
        ))),
        CssPropertyWithConditions::simple(CssProperty::OverflowY(LayoutOverflowValue::Exact(
            LayoutOverflow::Visible,
        ))),
        CssPropertyWithConditions::simple(CssProperty::Position(LayoutPositionValue::Exact(
            LayoutPosition::Relative,
        ))),
        CssPropertyWithConditions::simple(CssProperty::Width(LayoutWidthValue::Exact(
            LayoutWidth::Px(PixelValue::const_px(0)),
        ))),
    ];
    const CSS_MATCH_14906563417280941890: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_14906563417280941890_PROPERTIES);

    const CSS_MATCH_16946967739775705757_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .inputs
        CssPropertyWithConditions::simple(CssProperty::FlexGrow(LayoutFlexGrowValue::Exact(
            LayoutFlexGrow {
                inner: FloatValue::const_new(0),
            },
        ))),
        CssPropertyWithConditions::simple(CssProperty::OverflowX(LayoutOverflowValue::Exact(
            LayoutOverflow::Visible,
        ))),
        CssPropertyWithConditions::simple(CssProperty::OverflowY(LayoutOverflowValue::Exact(
            LayoutOverflow::Visible,
        ))),
        CssPropertyWithConditions::simple(CssProperty::Position(LayoutPositionValue::Exact(
            LayoutPosition::Relative,
        ))),
        CssPropertyWithConditions::simple(CssProperty::Width(LayoutWidthValue::Exact(
            LayoutWidth::Px(PixelValue::const_px(0)),
        ))),
    ];
    const CSS_MATCH_16946967739775705757: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_16946967739775705757_PROPERTIES);

    const CSS_MATCH_1739273067404038547_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .node_label
        CssPropertyWithConditions::simple(CssProperty::FontSize(StyleFontSizeValue::Exact(
            StyleFontSize {
                inner: PixelValue::const_px(18),
            },
        ))),
        CssPropertyWithConditions::simple(CssProperty::Height(LayoutHeightValue::Exact(
            LayoutHeight::Px(PixelValue::const_px(50)),
        ))),
        CssPropertyWithConditions::simple(CssProperty::PaddingLeft(LayoutPaddingLeftValue::Exact(
            LayoutPaddingLeft {
                inner: PixelValue::const_px(5),
            },
        ))),
        CssPropertyWithConditions::simple(CssProperty::PaddingTop(LayoutPaddingTopValue::Exact(
            LayoutPaddingTop {
                inner: PixelValue::const_px(10),
            },
        ))),
    ];
    const CSS_MATCH_1739273067404038547: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_1739273067404038547_PROPERTIES);

    const CSS_MATCH_2008162367868363199_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .node_output_connection_label
        CssPropertyWithConditions::simple(CssProperty::FontFamily(StyleFontFamilyVecValue::Exact(
            StyleFontFamilyVec::from_const_slice(STYLE_FONT_FAMILY_8122988506401935406_ITEMS),
        ))),
        CssPropertyWithConditions::simple(CssProperty::FontSize(StyleFontSizeValue::Exact(
            StyleFontSize {
                inner: PixelValue::const_px(12),
            },
        ))),
        CssPropertyWithConditions::simple(CssProperty::Height(LayoutHeightValue::Exact(
            LayoutHeight::Px(PixelValue::const_px(15)),
        ))),
        CssPropertyWithConditions::simple(CssProperty::TextAlign(StyleTextAlignValue::Exact(
            StyleTextAlign::Left,
        ))),
        CssPropertyWithConditions::simple(CssProperty::Width(LayoutWidthValue::Exact(
            LayoutWidth::Px(PixelValue::const_px(100)),
        ))),
    ];
    const CSS_MATCH_2008162367868363199: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_2008162367868363199_PROPERTIES);

    const CSS_MATCH_2639191696846875011_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .node_configuration_field_container
        CssPropertyWithConditions::simple(CssProperty::FlexDirection(
            LayoutFlexDirectionValue::Exact(LayoutFlexDirection::Column),
        )),
        CssPropertyWithConditions::simple(CssProperty::PaddingTop(LayoutPaddingTopValue::Exact(
            LayoutPaddingTop {
                inner: PixelValue::const_px(3),
            },
        ))),
        CssPropertyWithConditions::simple(CssProperty::PaddingBottom(
            LayoutPaddingBottomValue::Exact(LayoutPaddingBottom {
                inner: PixelValue::const_px(3),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::PaddingLeft(LayoutPaddingLeftValue::Exact(
            LayoutPaddingLeft {
                inner: PixelValue::const_px(5),
            },
        ))),
        CssPropertyWithConditions::simple(CssProperty::PaddingRight(
            LayoutPaddingRightValue::Exact(LayoutPaddingRight {
                inner: PixelValue::const_px(5),
            }),
        )),
    ];
    const CSS_MATCH_2639191696846875011: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_2639191696846875011_PROPERTIES);

    // `.node_body`: a flex ROW of the inputs' column (0 px wide, its dots straddle the node's left
    // edge), the fields (all the room between) and the outputs' column (0 px wide, its dots straddle
    // the right edge). Without `display: flex` the three are stacked blocks: the outputs stand at
    // the inputs' side. The per-node `min-height` is added where the body is built.
    const CSS_MATCH_3354247437065914166_PROPERTIES: &[CssPropertyWithConditions] = &[
        CssPropertyWithConditions::simple(CssProperty::Display(LayoutDisplayValue::Exact(
            LayoutDisplay::Flex,
        ))),
        CssPropertyWithConditions::simple(CssProperty::FlexDirection(
            LayoutFlexDirectionValue::Exact(LayoutFlexDirection::Row),
        )),
        CssPropertyWithConditions::simple(CssProperty::Position(LayoutPositionValue::Exact(
            LayoutPosition::Relative,
        ))),
    ];

    const CSS_MATCH_4700400755767504372_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .node_input_connection_label_wrapper
        CssPropertyWithConditions::simple(CssProperty::BackgroundContent(
            StyleBackgroundContentVecValue::Exact(StyleBackgroundContentVec::from_const_slice(
                STYLE_BACKGROUND_CONTENT_11936041127084538304_ITEMS,
            )),
        )),
        CssPropertyWithConditions::simple(CssProperty::PaddingRight(
            LayoutPaddingRightValue::Exact(LayoutPaddingRight {
                inner: PixelValue::const_px(5),
            }),
        )),
    ];
    const CSS_MATCH_4700400755767504372: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_4700400755767504372_PROPERTIES);

    const CSS_MATCH_705881630351954657_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .node_input_wrapper
        CssPropertyWithConditions::simple(CssProperty::Display(LayoutDisplayValue::Exact(
            LayoutDisplay::Flex,
        ))),
        CssPropertyWithConditions::simple(CssProperty::FlexDirection(
            LayoutFlexDirectionValue::Exact(LayoutFlexDirection::Column),
        )),
        CssPropertyWithConditions::simple(CssProperty::OverflowX(LayoutOverflowValue::Exact(
            LayoutOverflow::Visible,
        ))),
        CssPropertyWithConditions::simple(CssProperty::OverflowY(LayoutOverflowValue::Exact(
            LayoutOverflow::Visible,
        ))),
        CssPropertyWithConditions::simple(CssProperty::Position(LayoutPositionValue::Exact(
            LayoutPosition::Absolute,
        ))),
        CssPropertyWithConditions::simple(CssProperty::Right(LayoutRightValue::Exact(
            LayoutRight {
                inner: PixelValue::const_px(0),
            },
        ))),
    ];
    const CSS_MATCH_705881630351954657: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_705881630351954657_PROPERTIES);

    const CSS_MATCH_7395766480280098891_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .node_close_button
        CssPropertyWithConditions::simple(CssProperty::AlignItems(LayoutAlignItemsValue::Exact(
            LayoutAlignItems::Center,
        ))),
        CssPropertyWithConditions::simple(CssProperty::BackgroundContent(
            StyleBackgroundContentVecValue::Exact(StyleBackgroundContentVec::from_const_slice(
                STYLE_BACKGROUND_CONTENT_17648039690071193942_ITEMS,
            )),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderTopColor(
            StyleBorderTopColorValue::Exact(StyleBorderTopColor {
                inner: ColorU {
                    r: 255,
                    g: 255,
                    b: 255,
                    a: 153,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderRightColor(
            StyleBorderRightColorValue::Exact(StyleBorderRightColor {
                inner: ColorU {
                    r: 255,
                    g: 255,
                    b: 255,
                    a: 153,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderLeftColor(
            StyleBorderLeftColorValue::Exact(StyleBorderLeftColor {
                inner: ColorU {
                    r: 255,
                    g: 255,
                    b: 255,
                    a: 153,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderBottomColor(
            StyleBorderBottomColorValue::Exact(StyleBorderBottomColor {
                inner: ColorU {
                    r: 255,
                    g: 255,
                    b: 255,
                    a: 153,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderTopStyle(
            StyleBorderTopStyleValue::Exact(StyleBorderTopStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderRightStyle(
            StyleBorderRightStyleValue::Exact(StyleBorderRightStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderLeftStyle(
            StyleBorderLeftStyleValue::Exact(StyleBorderLeftStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderBottomStyle(
            StyleBorderBottomStyleValue::Exact(StyleBorderBottomStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderTopWidth(
            LayoutBorderTopWidthValue::Exact(LayoutBorderTopWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderRightWidth(
            LayoutBorderRightWidthValue::Exact(LayoutBorderRightWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderLeftWidth(
            LayoutBorderLeftWidthValue::Exact(LayoutBorderLeftWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderBottomWidth(
            LayoutBorderBottomWidthValue::Exact(LayoutBorderBottomWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BoxShadowLeft(StyleBoxShadowValue::Exact(
            BoxOrStatic::Static(&StyleBoxShadow {
                offset_x: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                offset_y: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                color: ColorU {
                    r: 229,
                    g: 57,
                    b: 53,
                    a: 255,
                },
                blur_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(2),
                },
                spread_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                clip_mode: BoxShadowClipMode::Outset,
            }),
        ))),
        CssPropertyWithConditions::simple(CssProperty::BoxShadowRight(StyleBoxShadowValue::Exact(
            BoxOrStatic::Static(&StyleBoxShadow {
                offset_x: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                offset_y: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                color: ColorU {
                    r: 229,
                    g: 57,
                    b: 53,
                    a: 255,
                },
                blur_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(2),
                },
                spread_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                clip_mode: BoxShadowClipMode::Outset,
            }),
        ))),
        CssPropertyWithConditions::simple(CssProperty::BoxShadowTop(StyleBoxShadowValue::Exact(
            BoxOrStatic::Static(&StyleBoxShadow {
                offset_x: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                offset_y: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                color: ColorU {
                    r: 229,
                    g: 57,
                    b: 53,
                    a: 255,
                },
                blur_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(2),
                },
                spread_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                clip_mode: BoxShadowClipMode::Outset,
            }),
        ))),
        CssPropertyWithConditions::simple(CssProperty::BoxShadowBottom(
            StyleBoxShadowValue::Exact(BoxOrStatic::Static(&StyleBoxShadow {
                offset_x: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                offset_y: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                color: ColorU {
                    r: 229,
                    g: 57,
                    b: 53,
                    a: 255,
                },
                blur_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(2),
                },
                spread_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                clip_mode: BoxShadowClipMode::Outset,
            })),
        )),
        CssPropertyWithConditions::simple(CssProperty::Cursor(StyleCursorValue::Exact(
            StyleCursor::Pointer,
        ))),
        CssPropertyWithConditions::simple(CssProperty::FontFamily(StyleFontFamilyVecValue::Exact(
            StyleFontFamilyVec::from_const_slice(STYLE_FONT_FAMILY_11383897783350685780_ITEMS),
        ))),
        CssPropertyWithConditions::simple(CssProperty::Height(LayoutHeightValue::Exact(
            LayoutHeight::Px(PixelValue::const_px(20)),
        ))),
        CssPropertyWithConditions::simple(CssProperty::Position(LayoutPositionValue::Exact(
            LayoutPosition::Absolute,
        ))),
        CssPropertyWithConditions::simple(CssProperty::TextAlign(StyleTextAlignValue::Exact(
            StyleTextAlign::Center,
        ))),
        CssPropertyWithConditions::simple(CssProperty::Transform(StyleTransformVecValue::Exact(
            StyleTransformVec::from_const_slice(STYLE_TRANSFORM_14683950870521466298_ITEMS),
        ))),
        CssPropertyWithConditions::simple(CssProperty::Width(LayoutWidthValue::Exact(
            LayoutWidth::Px(PixelValue::const_px(20)),
        ))),
    ];
    const CSS_MATCH_7395766480280098891: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_7395766480280098891_PROPERTIES);

    const CSS_MATCH_7432473243011547380_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .node_content_wrapper
        CssPropertyWithConditions::simple(CssProperty::BackgroundContent(
            StyleBackgroundContentVecValue::Exact(StyleBackgroundContentVec::from_const_slice(
                STYLE_BACKGROUND_CONTENT_15813232491335471489_ITEMS,
            )),
        )),
        CssPropertyWithConditions::simple(CssProperty::BoxShadowLeft(StyleBoxShadowValue::Exact(
            BoxOrStatic::Static(&StyleBoxShadow {
                offset_x: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                offset_y: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                color: ColorU {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 255,
                },
                blur_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(4),
                },
                spread_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                clip_mode: BoxShadowClipMode::Inset,
            }),
        ))),
        CssPropertyWithConditions::simple(CssProperty::BoxShadowRight(StyleBoxShadowValue::Exact(
            BoxOrStatic::Static(&StyleBoxShadow {
                offset_x: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                offset_y: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                color: ColorU {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 255,
                },
                blur_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(4),
                },
                spread_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                clip_mode: BoxShadowClipMode::Inset,
            }),
        ))),
        CssPropertyWithConditions::simple(CssProperty::BoxShadowTop(StyleBoxShadowValue::Exact(
            BoxOrStatic::Static(&StyleBoxShadow {
                offset_x: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                offset_y: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                color: ColorU {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 255,
                },
                blur_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(4),
                },
                spread_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                clip_mode: BoxShadowClipMode::Inset,
            }),
        ))),
        CssPropertyWithConditions::simple(CssProperty::BoxShadowBottom(
            StyleBoxShadowValue::Exact(BoxOrStatic::Static(&StyleBoxShadow {
                offset_x: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                offset_y: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                color: ColorU {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 255,
                },
                blur_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(4),
                },
                spread_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                clip_mode: BoxShadowClipMode::Inset,
            })),
        )),
        CssPropertyWithConditions::simple(CssProperty::FlexGrow(LayoutFlexGrowValue::Exact(
            LayoutFlexGrow {
                inner: FloatValue::const_new(1),
            },
        ))),
    ];
    const CSS_MATCH_7432473243011547380: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_7432473243011547380_PROPERTIES);

    const CSS_MATCH_9863994880298313101_PROPERTIES: &[CssPropertyWithConditions] = &[
        // .node_input_container
        CssPropertyWithConditions::simple(CssProperty::Display(LayoutDisplayValue::Exact(
            LayoutDisplay::Flex,
        ))),
        CssPropertyWithConditions::simple(CssProperty::FlexDirection(
            LayoutFlexDirectionValue::Exact(LayoutFlexDirection::Row),
        )),
        CssPropertyWithConditions::simple(CssProperty::MarginTop(LayoutMarginTopValue::Exact(
            LayoutMarginTop {
                inner: PixelValue::const_px(10),
            },
        ))),
    ];
    const CSS_MATCH_9863994880298313101: CssPropertyWithConditionsVec =
        CssPropertyWithConditionsVec::from_const_slice(CSS_MATCH_9863994880298313101_PROPERTIES);

    // `.node_graph_node`, the box of a node: what it declares before its
    // `transform` - the same for every node of every render, so it is a
    // constant the node's list starts from (its four shadows by reference:
    // boxed, each was an allocation per node and one more for every copy of
    // the property the cascade makes).
    const NODE_BOX_PROPERTIES: &[CssPropertyWithConditions] = &[
        CssPropertyWithConditions::simple(CssProperty::OverflowX(
            LayoutOverflowValue::Exact(LayoutOverflow::Visible)
        )),
        CssPropertyWithConditions::simple(CssProperty::Position(LayoutPositionValue::Exact(
            LayoutPosition::Relative,
        ))),
        CssPropertyWithConditions::simple(CssProperty::OverflowY(
            LayoutOverflowValue::Exact(LayoutOverflow::Visible)
        )),
        CssPropertyWithConditions::simple(CssProperty::BackgroundContent(
            StyleBackgroundContentVecValue::Exact(StyleBackgroundContentVec::from_const_slice(
                STYLE_BACKGROUND_CONTENT_11535310356736632656_ITEMS,
            )),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderTopColor(
            StyleBorderTopColorValue::Exact(StyleBorderTopColor {
                inner: ColorU {
                    r: 0,
                    g: 180,
                    b: 219,
                    a: 255,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderRightColor(
            StyleBorderRightColorValue::Exact(StyleBorderRightColor {
                inner: ColorU {
                    r: 0,
                    g: 180,
                    b: 219,
                    a: 255,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderLeftColor(
            StyleBorderLeftColorValue::Exact(StyleBorderLeftColor {
                inner: ColorU {
                    r: 0,
                    g: 180,
                    b: 219,
                    a: 255,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderBottomColor(
            StyleBorderBottomColorValue::Exact(StyleBorderBottomColor {
                inner: ColorU {
                    r: 0,
                    g: 180,
                    b: 219,
                    a: 255,
                },
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderTopStyle(
            StyleBorderTopStyleValue::Exact(StyleBorderTopStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderRightStyle(
            StyleBorderRightStyleValue::Exact(StyleBorderRightStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderLeftStyle(
            StyleBorderLeftStyleValue::Exact(StyleBorderLeftStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderBottomStyle(
            StyleBorderBottomStyleValue::Exact(StyleBorderBottomStyle {
                inner: BorderStyle::Solid,
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderTopWidth(
            LayoutBorderTopWidthValue::Exact(LayoutBorderTopWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderRightWidth(
            LayoutBorderRightWidthValue::Exact(LayoutBorderRightWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderLeftWidth(
            LayoutBorderLeftWidthValue::Exact(LayoutBorderLeftWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BorderBottomWidth(
            LayoutBorderBottomWidthValue::Exact(LayoutBorderBottomWidth {
                inner: PixelValue::const_px(1),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::BoxShadowLeft(StyleBoxShadowValue::Exact(BoxOrStatic::Static(&
            StyleBoxShadow {
                offset_x: PixelValueNoPercent { inner: PixelValue::const_px(0) }, offset_y: PixelValueNoPercent { inner: PixelValue::const_px(0) },
                color: ColorU {
                    r: 0,
                    g: 131,
                    b: 176,
                    a: 119,
                },
                blur_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(3),
                },
                spread_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                clip_mode: BoxShadowClipMode::Outset,
            },
        )))),
        CssPropertyWithConditions::simple(CssProperty::BoxShadowRight(StyleBoxShadowValue::Exact(BoxOrStatic::Static(&
            StyleBoxShadow {
                offset_x: PixelValueNoPercent { inner: PixelValue::const_px(0) }, offset_y: PixelValueNoPercent { inner: PixelValue::const_px(0) },
                color: ColorU {
                    r: 0,
                    g: 131,
                    b: 176,
                    a: 119,
                },
                blur_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(3),
                },
                spread_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                clip_mode: BoxShadowClipMode::Outset,
            },
        )))),
        CssPropertyWithConditions::simple(CssProperty::BoxShadowTop(StyleBoxShadowValue::Exact(BoxOrStatic::Static(&
            StyleBoxShadow {
                offset_x: PixelValueNoPercent { inner: PixelValue::const_px(0) }, offset_y: PixelValueNoPercent { inner: PixelValue::const_px(0) },
                color: ColorU {
                    r: 0,
                    g: 131,
                    b: 176,
                    a: 119,
                },
                blur_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(3),
                },
                spread_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                clip_mode: BoxShadowClipMode::Outset,
            },
        )))),
        CssPropertyWithConditions::simple(CssProperty::BoxShadowBottom(
            StyleBoxShadowValue::Exact(BoxOrStatic::Static(&StyleBoxShadow {
                offset_x: PixelValueNoPercent { inner: PixelValue::const_px(0) }, offset_y: PixelValueNoPercent { inner: PixelValue::const_px(0) },
                color: ColorU {
                    r: 0,
                    g: 131,
                    b: 176,
                    a: 119,
                },
                blur_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(3),
                },
                spread_radius: PixelValueNoPercent {
                    inner: PixelValue::const_px(0),
                },
                clip_mode: BoxShadowClipMode::Outset,
            })),
        )),
        CssPropertyWithConditions::simple(CssProperty::TextColor(StyleTextColorValue::Exact(
            StyleTextColor {
                inner: ColorU {
                    r: 255,
                    g: 255,
                    b: 255,
                    a: 255,
                },
            },
        ))),

        CssPropertyWithConditions::simple(CssProperty::Display(LayoutDisplayValue::Exact(
            LayoutDisplay::Block
        ))),
        CssPropertyWithConditions::simple(CssProperty::FontFamily(StyleFontFamilyVecValue::Exact(
            StyleFontFamilyVec::from_const_slice(STYLE_FONT_FAMILY_8122988506401935406_ITEMS),
        ))),
        CssPropertyWithConditions::simple(CssProperty::PaddingTop(LayoutPaddingTopValue::Exact(
            LayoutPaddingTop {
                inner: PixelValue::const_px(10),
            },
        ))),
        CssPropertyWithConditions::simple(CssProperty::PaddingBottom(
            LayoutPaddingBottomValue::Exact(LayoutPaddingBottom {
                inner: PixelValue::const_px(10),
            }),
        )),
        CssPropertyWithConditions::simple(CssProperty::PaddingLeft(LayoutPaddingLeftValue::Exact(
            LayoutPaddingLeft {
                inner: PixelValue::const_px(10),
            },
        ))),
        CssPropertyWithConditions::simple(CssProperty::PaddingRight(
            LayoutPaddingRightValue::Exact(LayoutPaddingRight {
                inner: PixelValue::const_px(10),
            }),
        )),
    ];
    // ...and what it declares after it: a width of 250 px including padding and border. The wires start and end at the
    // sides of this box (see `NODE_WIDTH`).
    const NODE_BOX_WIDTH: [CssPropertyWithConditions; 2] = [
        CssPropertyWithConditions::simple(CssProperty::const_box_sizing(LayoutBoxSizing::BorderBox)),
        CssPropertyWithConditions::simple(CssProperty::Width(LayoutWidthValue::Exact(
            LayoutWidth::Px(PixelValue::const_px(250)),
        ))),
    ];

    // NODE RENDER FUNCTION BEGIN

    let node_transform = StyleTransformTranslate2D {
        x: PixelValue::px(graph_offset.0 + node.position.x),
        y: PixelValue::px(graph_offset.1 + node.position.y),
    };

    // get names and colors for inputs / outputs
    let inputs = node_info
        .inputs
        .iter()
        .filter_map(|io_id| {
            let node_graph_ref = node_local_dataset
                .backref
                .downcast_ref::<NodeGraphLocalDataset>()?;
            let io_info = node_graph_ref
                .index
                .io_type(&node_graph_ref.node_graph, *io_id)?;
            Some((io_info.io_info.data_type.clone(), io_info.io_info.color))
        })
        .collect::<Vec<_>>();

    let outputs = node_info
        .outputs
        .iter()
        .filter_map(|io_id| {
            let node_graph_ref = node_local_dataset
                .backref
                .downcast_ref::<NodeGraphLocalDataset>()?;
            let io_info = node_graph_ref
                .index
                .io_type(&node_graph_ref.node_graph, *io_id)?;
            Some((io_info.io_info.data_type.clone(), io_info.io_info.color))
        })
        .collect::<Vec<_>>();

    // What each port is wired to, told as the port's value.
    let (inputs_wired, outputs_wired): (Vec<Option<AzString>>, Vec<Option<AzString>>) =
        match node_local_dataset
            .backref
            .downcast_ref::<NodeGraphLocalDataset>()
        {
            Some(g) => (
                (0..inputs.len())
                    .map(|i| wired_to(&g.node_graph, &g.index, node, InputOrOutput::Input(i)))
                    .collect(),
                (0..outputs.len())
                    .map(|o| wired_to(&g.node_graph, &g.index, node, InputOrOutput::Output(o)))
                    .collect(),
            ),
            None => (Vec::new(), Vec::new()),
        };

    // The body of the node: its constant properties and the room of its port rows. The dots stand
    // in absolutely placed wrappers, which give the body no height of their own: without this the
    // rows of the dots hang below the node's box (a row is `DIST_BETWEEN_NODES` of margin and a dot).
    let node_body_props = {
        let rows = inputs.len().max(outputs.len()) as isize;
        let row_px = (DIST_BETWEEN_NODES + CONNECTION_DOT_HEIGHT) as isize;
        let mut props = Vec::with_capacity(CSS_MATCH_3354247437065914166_PROPERTIES.len() + 1);
        props.extend_from_slice(CSS_MATCH_3354247437065914166_PROPERTIES);
        props.push(CssPropertyWithConditions::simple(CssProperty::const_min_height(
            LayoutMinHeight::const_px(rows * row_px),
        )));
        CssPropertyWithConditionsVec::from_vec(props)
    };

    let node_id = node_local_dataset.node_id;
    let node_local_dataset = RefAny::new(node_local_dataset);

    Dom::create_div()
    .with_css_props(vec![
        CssPropertyWithConditions::simple(CssProperty::Position(LayoutPositionValue::Exact(
            LayoutPosition::Absolute,
        ))),
    ].into())
    .with_children(vec![
        Dom::create_div()
        // A node is a group a key can reach: one Tab stop for the graph (the first node), the
        // arrow keys move it, Delete removes the node.
        .with_tab_index(if tab_stop { TabIndex::Auto } else { TabIndex::NoKeyboardFocus })
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::Grouping,
            accessibility_name: Some(node_info.node_type_name.clone()).into(),
            ..Default::default()
        })
        .with_callbacks(vec![
           CoreCallbackData {
               event: EventFilter::Hover(HoverEventFilter::LeftMouseDown),
               refany: node_local_dataset.clone(),
               callback: CoreCallback { cb: nodegraph_set_active_node as usize, ctx: OptionRefAny::None },
           },
           CoreCallbackData {
               event: EventFilter::Focus(FocusEventFilter::VirtualKeyDown),
               refany: node_local_dataset.clone(),
               callback: CoreCallback { cb: nodegraph_node_key as usize, ctx: OptionRefAny::None },
           },
        ].into())
        .with_css_props({
           // .node_graph_node: the constants, this node's transform, the width -
           // in the order the box has always declared them in
           let mut props = Vec::with_capacity(NODE_BOX_PROPERTIES.len() + 3);
           props.extend_from_slice(NODE_BOX_PROPERTIES);
           props.push(CssPropertyWithConditions::simple(CssProperty::Transform(StyleTransformVecValue::Exact(
               if scale_factor == 1.0 {
                    vec![
                         StyleTransform::Translate(node_transform)
                    ]
               } else {
                    vec![
                         StyleTransform::Translate(node_transform),
                         StyleTransform::ScaleX(PercentageValue::new(scale_factor * 100.0)),
                         StyleTransform::ScaleY(PercentageValue::new(scale_factor * 100.0)),
                    ]
               }.into()
           ))));
           props.extend(NODE_BOX_WIDTH);
           props.into()
        })
        .with_ids_and_classes({
           const IDS_AND_CLASSES_4480169002427296613: &[IdOrClass] =
               &[Class(AzString::from_const_str("node_graph_node"))];
           IdOrClassVec::from_const_slice(IDS_AND_CLASSES_4480169002427296613)
        })
        .with_children(DomVec::from_vec(vec![
           crate::widgets::widget_p_with_text(AzString::from_const_str("X"))
               .with_css_props(CSS_MATCH_7395766480280098891)
               // The button's name is what it does, not the letter it is drawn with.
               .with_accessibility_info(AccessibilityInfo {
                   role: AccessibilityRole::PushButton,
                   accessibility_name: Some(AzString::tr("azul-graph-delete")).into(),
                   ..Default::default()
               })
               .with_callbacks(vec![
                   CoreCallbackData {
                       event: EventFilter::Hover(HoverEventFilter::Click),
                       refany: node_local_dataset.clone(),
                       callback: CoreCallback { cb: nodegraph_delete_node as usize, ctx: OptionRefAny::None },
                   },
               ].into())
               .with_ids_and_classes({
                   const IDS_AND_CLASSES_7122017923389407516: &[IdOrClass] =
                       &[Class(AzString::from_const_str("node_close_button"))];
                   IdOrClassVec::from_const_slice(IDS_AND_CLASSES_7122017923389407516)
               }),
           crate::widgets::widget_p_with_text(node_info.node_type_name.clone())
               .with_css_props(CSS_MATCH_1739273067404038547)
               .with_ids_and_classes({
                   const IDS_AND_CLASSES_15777790571346582635: &[IdOrClass] =
                       &[Class(AzString::from_const_str("node_label"))];
                   IdOrClassVec::from_const_slice(IDS_AND_CLASSES_15777790571346582635)
               }),
           Dom::create_div()
               .with_css_props(node_body_props)
               .with_ids_and_classes({
                   const IDS_AND_CLASSES_5590500152394859708: &[IdOrClass] =
                       &[Class(AzString::from_const_str("node_body"))];
                   IdOrClassVec::from_const_slice(IDS_AND_CLASSES_5590500152394859708)
               })
               .with_children(DomVec::from_vec(vec![
                   Dom::create_div()
                       .with_css_props(CSS_MATCH_16946967739775705757)
                       .with_ids_and_classes({
                           const IDS_AND_CLASSES_3626404106673061698: &[IdOrClass] =
                               &[Class(AzString::from_const_str("inputs"))];
                           IdOrClassVec::from_const_slice(IDS_AND_CLASSES_3626404106673061698)
                       })
                       .with_children(DomVec::from_vec(vec![Dom::create_div()
                           .with_css_props(CSS_MATCH_705881630351954657)
                           .with_ids_and_classes({
                               const IDS_AND_CLASSES_12825690349660780627: &[IdOrClass] =
                                   &[Class(AzString::from_const_str("node_input_wrapper"))];
                               IdOrClassVec::from_const_slice(
                                   IDS_AND_CLASSES_12825690349660780627,
                               )
                           })
                           .with_children(DomVec::from_vec(
                               inputs
                               .into_iter()
                               .enumerate()
                               .map(|(io_id, (input_label, input_color))| {
                                   use self::InputOrOutput::Input;
                                   let port_name = input_label.clone();
                                   let port = RefAny::new(NodeInputOutputLocalDataset {
                                       io_id: Input(io_id),
                                       backref: node_local_dataset.clone(),
                                   });
                                   let wired = inputs_wired.get(io_id).cloned().flatten();

                                   Dom::create_div()
                                       .with_css_props(CSS_MATCH_9863994880298313101)
                                       .with_ids_and_classes({
                                           const IDS_AND_CLASSES_5020681879750641508:
                                               &[IdOrClass] = &[Class(AzString::from_const_str(
                                               "node_input_container",
                                           ))];
                                           IdOrClassVec::from_const_slice(
                                               IDS_AND_CLASSES_5020681879750641508,
                                           )
                                       })
                                       .with_children(DomVec::from_vec(vec![
                                           Dom::create_div()
                                               .with_css_props(
                                                   CSS_MATCH_4700400755767504372,
                                               )
                                               .with_ids_and_classes({
                                                   const IDS_AND_CLASSES_9154857442066749879:
                                                       &[IdOrClass] =
                                                       &[Class(AzString::from_const_str(
                                                           "node_input_connection_label_wrapper",
                                                       ))];
                                                   IdOrClassVec::from_const_slice(
                                                       IDS_AND_CLASSES_9154857442066749879,
                                                   )
                                               })
                                               .with_children(DomVec::from_vec(vec![crate::widgets::widget_p_with_text(
                                                   input_label,
                                               )
                                               .with_css_props(
                                                   CSS_MATCH_11452431279102104133,
                                               )
                                               .with_ids_and_classes({
                                                   const IDS_AND_CLASSES_16291496011772407931:
                                                       &[IdOrClass] =
                                                       &[Class(AzString::from_const_str(
                                                           "node_input_connection_label",
                                                       ))];
                                                   IdOrClassVec::from_const_slice(
                                                       IDS_AND_CLASSES_16291496011772407931,
                                                   )
                                               })])),
                                           Dom::create_div()
                                               .with_tab_index(TabIndex::Auto)
                                               .with_accessibility_info(port_info(port_name, "azul-graph-input", wired))
                                               .with_callbacks(vec![
                                                   CoreCallbackData {
                                                       event: EventFilter::Hover(HoverEventFilter::LeftMouseUp),
                                                       refany: port.clone(),
                                                       callback: CoreCallback { cb: nodegraph_input_output_connect as usize, ctx: OptionRefAny::None },
                                                   },
                                                   CoreCallbackData {
                                                       event: EventFilter::Hover(HoverEventFilter::MiddleMouseUp),
                                                       refany: port.clone(),
                                                       callback: CoreCallback { cb: nodegraph_input_output_disconnect as usize, ctx: OptionRefAny::None },
                                                   },
                                                   CoreCallbackData {
                                                       event: EventFilter::Focus(FocusEventFilter::VirtualKeyDown),
                                                       refany: port,
                                                       callback: CoreCallback { cb: nodegraph_port_key as usize, ctx: OptionRefAny::None },
                                                   },
                                               ].into())
                                               .with_css_props(CssPropertyWithConditionsVec::from_vec(vec![
                                                       // .node_input
                                                       CssPropertyWithConditions::simple(CssProperty::BackgroundContent(
                                                           StyleBackgroundContentVecValue::Exact(vec![StyleBackgroundContent::Color(input_color)].into()),
                                                       )),
                                                       CssPropertyWithConditions::simple(CssProperty::Cursor(StyleCursorValue::Exact(
                                                           StyleCursor::Pointer,
                                                       ))),
                                                       CssPropertyWithConditions::simple(CssProperty::Height(LayoutHeightValue::Exact(
                                                           LayoutHeight::Px(PixelValue::const_px(15),),
                                                       ))),
                                                       CssPropertyWithConditions::simple(CssProperty::Width(LayoutWidthValue::Exact(
                                                           LayoutWidth::Px(PixelValue::const_px(15),),
                                                       ))),
                                                   ])
                                               )
                                               .with_ids_and_classes({
                                                   const IDS_AND_CLASSES_2128818677168244823:
                                                       &[IdOrClass] = &[Class(
                                                       AzString::from_const_str("node_input"),
                                                   )];
                                                   IdOrClassVec::from_const_slice(
                                                       IDS_AND_CLASSES_2128818677168244823,
                                                   )
                                               }),
                                       ]))
                               }).collect()
                           ))
                       ])),
                   Dom::create_div()
                       .with_css_props(CSS_MATCH_7432473243011547380)
                       .with_ids_and_classes({
                           const IDS_AND_CLASSES_746059979773622802: &[IdOrClass] =
                               &[Class(AzString::from_const_str("node_content_wrapper"))];
                           IdOrClassVec::from_const_slice(IDS_AND_CLASSES_746059979773622802)
                       })
                       .with_children({

                           let mut fields = Vec::new();

                           for (field_idx, field) in node.fields.iter().enumerate() {

                               let field_local_dataset = RefAny::new(NodeFieldLocalDataset {
                                   field_idx,
                                   backref: node_local_dataset.clone(),
                               });

                               let div = Dom::create_div()
                               .with_css_props(CSS_MATCH_2639191696846875011)
                               .with_ids_and_classes({
                                   const IDS_AND_CLASSES_4413230059125905311: &[IdOrClass] =
                                       &[Class(AzString::from_const_str(
                                           "node_configuration_field_container",
                                       ))];
                                   IdOrClassVec::from_const_slice(
                                       IDS_AND_CLASSES_4413230059125905311,
                                   )
                               })
                               .with_children(DomVec::from_vec(vec![
                                   crate::widgets::widget_p_with_text(field.key.clone())
                                   .with_css_props(CSS_MATCH_1198521124955124418)
                                   .with_ids_and_classes({
                                       const IDS_AND_CLASSES_12334207996395559585:
                                           &[IdOrClass] =
                                           &[Class(AzString::from_const_str(
                                               "node_configuration_field_label",
                                           ))];
                                       IdOrClassVec::from_const_slice(
                                           IDS_AND_CLASSES_12334207996395559585,
                                       )
                                   }),

                                   match &field.value {
                                       NodeTypeFieldValue::TextInput(initial_text) => {
                                           let cb: TextInputOnFocusLostCallbackType = nodegraph_on_textinput_focus_lost;
                                           TextInput::create()
                                           .with_theme(crate::widgets::themes::UiTheme::SINGLE_LOOK)
                                           .with_text(initial_text.clone())
                                           .with_on_focus_lost(field_local_dataset, cb)
                                           .dom()
                                       },
                                       NodeTypeFieldValue::NumberInput(initial_value) => {
                                           let cb: NumberInputOnFocusLostCallbackType = nodegraph_on_numberinput_focus_lost;
                                           NumberInput::create(*initial_value)
                                           .with_theme(crate::widgets::themes::UiTheme::SINGLE_LOOK)
                                           .with_on_focus_lost(field_local_dataset, cb)
                                           .dom()
                                       },
                                       NodeTypeFieldValue::CheckBox(initial_checked) => {
                                           let cb: CheckBoxOnToggleCallbackType = nodegraph_on_checkbox_value_changed;
                                           CheckBox::create(*initial_checked)
                                           .with_theme(crate::widgets::themes::UiTheme::SINGLE_LOOK)
                                           .with_on_toggle(field_local_dataset, cb)
                                           .dom()
                                       },
                                       NodeTypeFieldValue::ColorInput(initial_color) => {
                                           let cb: ColorInputOnValueChangeCallbackType = nodegraph_on_colorinput_value_changed;
                                           ColorInput::create(*initial_color)
                                           .with_theme(crate::widgets::themes::UiTheme::SINGLE_LOOK)
                                           .with_on_value_change(field_local_dataset, cb)
                                           .dom()
                                       },
                                       NodeTypeFieldValue::FileInput(file_path) => {
                                           let cb: FileInputOnPathChangeCallbackType = nodegraph_on_fileinput_button_clicked;
                                           FileInput::create(file_path.clone())
                                           .with_theme(crate::widgets::themes::UiTheme::SINGLE_LOOK)
                                           .with_on_path_change(field_local_dataset, cb)
                                           .dom()
                                       },
                                   }
                               ]));

                               fields.push(div);
                           }

                           DomVec::from_vec(fields)
                       }),
                   Dom::create_div()
                       .with_css_props(CSS_MATCH_14906563417280941890)
                       .with_ids_and_classes({
                           const IDS_AND_CLASSES_4737474624251936466: &[IdOrClass] =
                               &[Class(AzString::from_const_str("outputs"))];
                           IdOrClassVec::from_const_slice(IDS_AND_CLASSES_4737474624251936466)
                       })
                       .with_children(DomVec::from_vec(vec![Dom::create_div()
                           .with_css_props(CSS_MATCH_10339190304804100510)
                           .with_ids_and_classes({
                               const IDS_AND_CLASSES_12883576328110161157: &[IdOrClass] =
                                   &[Class(AzString::from_const_str("node_output_wrapper"))];
                               IdOrClassVec::from_const_slice(
                                   IDS_AND_CLASSES_12883576328110161157,
                               )
                           })
                           .with_children(DomVec::from_vec(
                               outputs
                               .into_iter()
                               .enumerate()
                               .map(|(io_id, (output_label, output_color))| {
                                   use self::InputOrOutput::Output;
                                   let port_name = output_label.clone();
                                   let port = RefAny::new(NodeInputOutputLocalDataset {
                                       io_id: Output(io_id),
                                       backref: node_local_dataset.clone(),
                                   });
                                   let wired = outputs_wired.get(io_id).cloned().flatten();
                                   Dom::create_div()
                                       .with_css_props(CSS_MATCH_12400244273289328300)
                                       .with_ids_and_classes({
                                           const IDS_AND_CLASSES_10917819668096233812:
                                               &[IdOrClass] = &[Class(AzString::from_const_str(
                                               "node_output_container",
                                           ))];
                                           IdOrClassVec::from_const_slice(
                                               IDS_AND_CLASSES_10917819668096233812,
                                           )
                                       })
                                       .with_children(DomVec::from_vec(vec![
                                           Dom::create_div()
                                               .with_tab_index(TabIndex::Auto)
                                               .with_accessibility_info(port_info(port_name, "azul-graph-output", wired))
                                               .with_callbacks(vec![
                                                   CoreCallbackData {
                                                       event: EventFilter::Hover(HoverEventFilter::LeftMouseUp),
                                                       refany: port.clone(),
                                                       callback: CoreCallback { cb: nodegraph_input_output_connect as usize, ctx: OptionRefAny::None },
                                                   },
                                                   CoreCallbackData {
                                                       event: EventFilter::Hover(HoverEventFilter::MiddleMouseUp),
                                                       refany: port.clone(),
                                                       callback: CoreCallback { cb: nodegraph_input_output_disconnect as usize, ctx: OptionRefAny::None },
                                                   },
                                                   CoreCallbackData {
                                                       event: EventFilter::Focus(FocusEventFilter::VirtualKeyDown),
                                                       refany: port,
                                                       callback: CoreCallback { cb: nodegraph_port_key as usize, ctx: OptionRefAny::None },
                                                   },
                                               ].into())
                                               .with_css_props(
                                                   CssPropertyWithConditionsVec::from_vec(vec![
                                                       // .node_output
                                                       CssPropertyWithConditions::simple(CssProperty::BackgroundContent(
                                                           StyleBackgroundContentVecValue::Exact(vec![
                                                               StyleBackgroundContent::Color(output_color)
                                                           ].into()),
                                                       )),
                                                       CssPropertyWithConditions::simple(CssProperty::Cursor(StyleCursorValue::Exact(
                                                           StyleCursor::Pointer,
                                                       ))),
                                                       CssPropertyWithConditions::simple(CssProperty::Height(LayoutHeightValue::Exact(
                                                           LayoutHeight::Px(PixelValue::const_px(15),),
                                                       ))),
                                                       CssPropertyWithConditions::simple(CssProperty::Width(LayoutWidthValue::Exact(
                                                           LayoutWidth::Px(PixelValue::const_px(15),),
                                                       ))),
                                                   ])
                                               )
                                               .with_ids_and_classes({
                                                   const IDS_AND_CLASSES_17632471664405317563:
                                                       &[IdOrClass] = &[Class(
                                                       AzString::from_const_str("node_output"),
                                                   )];
                                                   IdOrClassVec::from_const_slice(
                                                       IDS_AND_CLASSES_17632471664405317563,
                                                   )
                                               }),
                                           Dom::create_div()
                                               .with_css_props(
                                                   CSS_MATCH_12038890904436132038,
                                               )
                                               .with_ids_and_classes({
                                                   const IDS_AND_CLASSES_1667960214206134147:
                                                       &[IdOrClass] =
                                                       &[Class(AzString::from_const_str(
                                                           "node_output_connection_label_wrapper",
                                                       ))];
                                                   IdOrClassVec::from_const_slice(
                                                       IDS_AND_CLASSES_1667960214206134147,
                                                   )
                                               })
                                               .with_children(DomVec::from_vec(vec![crate::widgets::widget_p_with_text(
                                                   output_label,
                                               )
                                               .with_css_props(
                                                   CSS_MATCH_2008162367868363199,
                                               )
                                               .with_ids_and_classes({
                                                   const IDS_AND_CLASSES_2974914452796301884:
                                                       &[IdOrClass] =
                                                       &[Class(AzString::from_const_str(
                                                           "node_output_connection_label",
                                                       ))];
                                                   IdOrClassVec::from_const_slice(
                                                       IDS_AND_CLASSES_2974914452796301884,
                                                   )
                                               })])),
                                       ]))
                               }).collect()
                           ))])),
               ])),
        ]))
        .with_dataset(Some(node_local_dataset).into())
        // Resolvable from the drag callback via `node_marker(prefix, id)` —
        // the fast-path jump that positions this node without a relayout.
        .with_marker(Some(visual_marker).into())
    ].into())
    // The same node of the graph is the same node of the DOM in every render,
    // wherever it stands among the nodes that have DOM.
    .with_key(node_key(node_id))
}

/// The reconciliation key of the DOM of the graph node `node_id` (its
/// wrapper; everything below it is known by its place under the wrapper).
///
/// Without a key a node of the DOM is known by its place among its siblings
/// (`azul_core::diff`), and the nodes that have DOM change with every culled
/// render: after a pan the wrapper at place 0 belonged to another graph node
/// than before, and took over what the old one carried - the focus and text
/// of its fields, and the `transform` the drag had written on its box, which
/// outranks the one the new box was built with (a written property is carried
/// over to the matched node of every rebuild). With the key a node is matched
/// to itself or, new to the DOM, to nothing.
///
/// A key is known DOM-wide: two graphs in one DOM whose node ids overlap
/// share keys and are matched in document order.
const fn node_key(node_id: NodeGraphNodeId) -> (&'static str, u64) {
    ("azul-nodegraph-node", node_id.inner)
}

/// As [`node_key`], for the DOM of a connection: its two ports.
const fn connection_key(connection: &ConnectionLocalDataset) -> (&'static str, u64, usize, u64, usize) {
    (
        "azul-nodegraph-connection",
        connection.out_node_id.inner,
        connection.out_idx,
        connection.in_node_id.inner,
        connection.in_idx,
    )
}

/// Every connection of `node_graph` that is drawn - its output port has a type
/// with a colour, both its ends are nodes of the graph - with the rect it is
/// drawn in ([`connection_rect`], whose swap flags the dataset carries), in the
/// order of the nodes and their outputs: the one walk of [`render_connections`]
/// and of what a culled render records it gave DOM to ([`CulledDom::of`]).
/// `index`: the graph's ([`GraphIndex::of`]); every type and both nodes of a
/// connection are looked up through it, not by a search of the lists.
fn drawn_connections(
    node_graph: &NodeGraph,
    index: &GraphIndex,
) -> Vec<(ConnectionLocalDataset, LogicalRect)> {
    let mut drawn = Vec::new();

    for NodeIdNodeMap { node_id, node } in node_graph.nodes.as_ref() {
        let out_node_id = node_id;
        let node_type_info = match index.node_type(node_graph, node.node_type) {
            Some(s) => &s.node_type_info,
            None => continue,
        };

        for OutputConnection {
            output_index,
            connects_to,
        } in node.connect_out.as_ref()
        {
            let Some(output_type_id) = node_type_info.outputs.get(*output_index) else {
                continue;
            };

            let output_color = match index.io_type(node_graph, *output_type_id) {
                Some(s) => s.io_info.color,
                None => continue,
            };

            for InputNodeAndIndex {
                node_id,
                input_index,
            } in connects_to.as_ref()
            {
                let in_node_id = node_id;

                let mut cld = ConnectionLocalDataset {
                    out_node_id: *out_node_id,
                    out_idx: *output_index,
                    in_node_id: *in_node_id,
                    in_idx: *input_index,
                    swap_vert: false,
                    swap_horz: false,
                    color: output_color,
                };

                let Some((rect, swap_vert, swap_horz)) =
                    connection_rect(node_graph, index, cld)
                else {
                    continue;
                };

                cld.swap_vert = swap_vert;
                cld.swap_horz = swap_horz;

                drawn.push((cld, rect));
            }
        }
    }

    drawn
}

#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine
                                 // (one branch per case)
fn render_connections(
    node_graph: &NodeGraph,
    index: &GraphIndex,
    connections_marker: AzString,
    view: Option<&ViewWindow>,
    pan: PanMode,
) -> Dom {
    static NODEGRAPH_CONNECTIONS_CONTAINER_CLASS: &[IdOrClass] = &[Class(
        AzString::from_const_str("nodegraph-connections-container"),
    )];

    static NODEGRAPH_CONNECTIONS_CONTAINER_PROPS: &[CssPropertyWithConditions] = &[
        CssPropertyWithConditions::simple(CssProperty::position(LayoutPosition::Absolute)),
        CssPropertyWithConditions::simple(CssProperty::flex_grow(LayoutFlexGrow::const_new(1))),
    ];

    Dom::create_div()
        .with_ids_and_classes(IdOrClassVec::from_const_slice(
            NODEGRAPH_CONNECTIONS_CONTAINER_CLASS,
        ))
        .with_css_props(container_props(
            NODEGRAPH_CONNECTIONS_CONTAINER_PROPS,
            node_graph,
            pan,
        ))
        .with_marker(Some(connections_marker).into())
        .with_children({
            let mut children = Vec::new();
            let offset = offset_in_boxes(node_graph, pan);

            for (cld, rect) in drawn_connections(node_graph, index) {
                // A connection nowhere near the box gets no DOM: its rect
                // is what `connection_rect` says, whether its nodes have DOM or not.
                if let Some(view) = view {
                    if !connection_in_view(node_graph, &rect, view) {
                        continue;
                    }
                }

                let connection_div = Dom::create_div()
                .with_children(wire_dom(&rect, &cld))
                .with_dataset(Some(RefAny::new(cld)).into())
                .with_css_props(
                    vec![
                        CssPropertyWithConditions::simple(CssProperty::Transform(
                            StyleTransformVecValue::Exact(
                                vec![
                                    StyleTransform::Translate(StyleTransformTranslate2D {
                                        x: PixelValue::px(offset.0 + rect.origin.x),
                                        y: PixelValue::px(offset.1 + rect.origin.y),
                                    }),
                                    StyleTransform::ScaleX(PercentageValue::new(
                                        node_graph.scale_factor * 100.0,
                                    )),
                                    StyleTransform::ScaleY(PercentageValue::new(
                                        node_graph.scale_factor * 100.0,
                                    )),
                                ]
                                .into(),
                            ),
                        )),
                        CssPropertyWithConditions::simple(CssProperty::Width(
                            LayoutWidthValue::Exact(LayoutWidth::Px(PixelValue::px(
                                rect.size.width,
                            ))),
                        )),
                        CssPropertyWithConditions::simple(CssProperty::Height(
                            LayoutHeightValue::Exact(LayoutHeight::Px(PixelValue::px(
                                rect.size.height,
                            ))),
                        )),
                    ]
                    .into(),
                );

                children.push(
                    Dom::create_div()
                        .with_css("flex-grow: 1; position: absolute;")
                        .with_children(vec![connection_div].into())
                        .with_key(connection_key(&cld)),
                );
            }

            children.into()
        })
}

/// How thick a wire is, px.
const WIRE_WIDTH: f32 = 2.0;
/// How long each piece of a wire is built, px: its transform stretches it to the length it has, so a drag writes no layout property.
const WIRE_PIECE: f32 = 100.0;
/// How far a wire leads straight out of a port at least before it turns, px.
const WIRE_STUB: f32 = 20.0;
/// How far below the top of its dot a wire meets a port, px: the middle, on a whole pixel, so that a wire of 2 px is sharp.
const WIRE_PORT: f32 = 7.0;

/// Which way a piece of a wire runs. Its transform stretches it along its run alone: its thickness stays.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum WireRun {
    Level,
    Upright,
}

/// The pieces of a wire, from the output port to the input port.
const WIRE_RUNS: [WireRun; 5] = [
    WireRun::Level,
    WireRun::Upright,
    WireRun::Level,
    WireRun::Upright,
    WireRun::Level,
];

/// The two ends and the four corners of a wire in its own rect (`size` and the swap flags of [`connection_rect`]), from the output port
/// to the input port.
///
/// It leaves the output to the right and comes to the input from the left. When the input is to the right, it turns halfway between
/// them, and the middle piece has no length. Else it leads out of each port by [`WIRE_STUB`] and runs back halfway between their heights.
/// The dot of the upper port stands at the top of the rect, the one of the lower port at its bottom.
fn wire_corners(size: LogicalSize, swap_vert: bool, swap_horz: bool) -> [LogicalPosition; 6] {
    let finite = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
    let (w, h) = (finite(size.width), finite(size.height));
    let (top, bottom) = (WIRE_PORT, h - CONNECTION_DOT_HEIGHT + WIRE_PORT);
    let (x_out, x_in) = if swap_horz { (w, 0.0) } else { (0.0, w) };
    let (y_out, y_in) = if swap_vert { (top, bottom) } else { (bottom, top) };
    let lead = f32::max((x_in - x_out) / 2.0, WIRE_STUB);
    let halfway = f32::midpoint(y_out, y_in);
    [
        (x_out, y_out),
        (x_out + lead, y_out),
        (x_out + lead, halfway),
        (x_in - lead, halfway),
        (x_in - lead, y_in),
        (x_in, y_in),
    ]
    .map(|(x, y)| LogicalPosition { x, y })
}

/// The `transform` of each piece of a wire ([`WIRE_RUNS`]) in the wire's rect: what the builder declares and what a step of a node drag
/// writes, so the wire stands where the next build puts it.
///
/// A scale acts about the centre of a box, so the middle of the piece is laid on the middle between its two corners. Each piece reaches
/// half a [`WIRE_WIDTH`] past both, which fills the corners.
fn wire_piece_transforms(size: LogicalSize, swap_vert: bool, swap_horz: bool) -> [CssProperty; 5] {
    let corners = wire_corners(size, swap_vert, swap_horz);
    core::array::from_fn(|i| {
        let (from, to) = (corners[i], corners[i + 1]);
        let middle = (f32::midpoint(from.x, to.x), f32::midpoint(from.y, to.y));
        let stretch = |length: f32| PercentageValue::new((length.abs() + WIRE_WIDTH) / WIRE_PIECE * 100.0);
        let (built, stretch) = match WIRE_RUNS[i] {
            WireRun::Level => ((WIRE_PIECE, WIRE_WIDTH), StyleTransform::ScaleX(stretch(to.x - from.x))),
            WireRun::Upright => ((WIRE_WIDTH, WIRE_PIECE), StyleTransform::ScaleY(stretch(to.y - from.y))),
        };
        CssProperty::transform(
            vec![
                StyleTransform::Translate(StyleTransformTranslate2D {
                    x: PixelValue::px(middle.0 - built.0 / 2.0),
                    y: PixelValue::px(middle.1 - built.1 / 2.0),
                }),
                stretch,
            ]
            .into(),
        )
    })
}

/// The pieces of the wire `wire`, drawn in `rect`.
fn wire_dom(rect: &LogicalRect, wire: &ConnectionLocalDataset) -> azul_core::dom::DomVec {
    let transforms = wire_piece_transforms(rect.size, wire.swap_vert, wire.swap_horz);
    WIRE_RUNS
        .into_iter()
        .zip(transforms)
        .map(|(run, transform)| {
            let (width, height) = match run {
                WireRun::Level => (WIRE_PIECE, WIRE_WIDTH),
                WireRun::Upright => (WIRE_WIDTH, WIRE_PIECE),
            };
            Dom::create_div().with_css_props(
                vec![
                    CssPropertyWithConditions::simple(CssProperty::position(LayoutPosition::Absolute)),
                    CssPropertyWithConditions::simple(CssProperty::const_top(LayoutTop::const_px(0))),
                    CssPropertyWithConditions::simple(CssProperty::const_left(LayoutLeft::const_px(0))),
                    CssPropertyWithConditions::simple(CssProperty::Width(LayoutWidthValue::Exact(LayoutWidth::Px(PixelValue::px(width))))),
                    CssPropertyWithConditions::simple(CssProperty::Height(LayoutHeightValue::Exact(LayoutHeight::Px(PixelValue::px(height))))),
                    CssPropertyWithConditions::simple(CssProperty::background_content(
                        vec![StyleBackgroundContent::Color(wire.color)].into(),
                    )),
                    CssPropertyWithConditions::simple(transform),
                ]
                .into(),
            )
        })
        .collect::<Vec<_>>()
        .into()
}

const NODE_WIDTH: f32 = 250.0;
const V_OFFSET: f32 = 71.0;
const DIST_BETWEEN_NODES: f32 = 10.0;
const CONNECTION_DOT_HEIGHT: f32 = 15.0;
/// The most a field's row can be tall, px (a text input, a colour input with its
/// label and padding): the bound [`node_height_bound`] counts per field.
const FIELD_HEIGHT_BOUND: f32 = 60.0;
/// What a node's box has on top of its header (`V_OFFSET`), its ports and its
/// fields: its padding and the shadow around it.
const NODE_PADDING_BOUND: f32 = 40.0;
/// How far from the shown box a node or connection still gets DOM, as a
/// fraction of the box's width and height: the nodes a short drag brings in.
const CULL_MARGIN: f32 = 0.5;

/// An upper bound of the height of `node`'s box, px: its header, the port column
/// that is longer, and the rows of its fields. A node taller than this would
/// lose its DOM while its lower part is still on screen, so it is generous.
#[allow(clippy::cast_precision_loss)] // port and field counts are tiny
fn node_height_bound(info: &NodeTypeInfo, node: &NodeGraphNode) -> f32 {
    let ports = info.inputs.len().max(info.outputs.len()) as f32;
    V_OFFSET
        + (DIST_BETWEEN_NODES + CONNECTION_DOT_HEIGHT) * ports
        + FIELD_HEIGHT_BOUND * node.fields.len() as f32
        + NODE_PADDING_BOUND
}

/// The area of the graph box in which a node or connection gets DOM: the box
/// at `(0, 0)` of the graph's coordinate space, grown by [`CULL_MARGIN`] of its
/// size on every side.
#[derive(Debug, Copy, Clone)]
struct ViewWindow {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl ViewWindow {
    /// `None` for a size that is not positive and finite: no culling.
    fn new(view_size: LogicalSize) -> Option<Self> {
        let (w, h) = (view_size.width, view_size.height);
        if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
            return None;
        }
        Some(Self {
            x0: -w * CULL_MARGIN,
            y0: -h * CULL_MARGIN,
            x1: w * (1.0 + CULL_MARGIN),
            y1: h * (1.0 + CULL_MARGIN),
        })
    }

    /// Whether a box of `w` x `h` whose `translate()` is `(x, y)` - the value
    /// the node's `transform` carries, graph offset included - can touch the
    /// window. The transform scales the box about its centre, so the box
    /// reaches as far as it does at scale 1 or at `scale`, whichever is more.
    fn shows(&self, x: f32, y: f32, w: f32, h: f32, scale: f32) -> bool {
        let grow = if scale.is_finite() { scale.max(1.0) } else { 1.0 };
        let (cx, cy) = (x + w * 0.5, y + h * 0.5);
        let (half_w, half_h) = (w * 0.5 * grow, h * 0.5 * grow);
        // A coordinate that is not a number is shown: never lose a node to NaN.
        if !(cx.is_finite() && cy.is_finite()) {
            return true;
        }
        cx + half_w >= self.x0 && cx - half_w <= self.x1 && cy + half_h >= self.y0 && cy - half_h <= self.y1
    }
}

/// Whether `node` gets DOM in a render of `graph` culled to `view`: the one
/// test of the builder ([`NodeGraph::dom_in_view`]) and of the record a pan's
/// end is decided with ([`CulledDom`]).
fn node_in_view(
    graph: &NodeGraph,
    info: &NodeTypeInfo,
    node: &NodeGraphNode,
    view: &ViewWindow,
) -> bool {
    view.shows(
        graph.offset.x + node.position.x,
        graph.offset.y + node.position.y,
        NODE_WIDTH,
        node_height_bound(info, node),
        graph.scale_factor,
    )
}

/// As [`node_in_view`], for a connection drawn in `rect` ([`connection_rect`]).
fn connection_in_view(graph: &NodeGraph, rect: &LogicalRect, view: &ViewWindow) -> bool {
    view.shows(
        graph.offset.x + rect.origin.x,
        graph.offset.y + rect.origin.y,
        rect.size.width,
        rect.size.height,
        graph.scale_factor,
    )
}

/// A connection as the record of a culled render names it: its output node
/// and port, its input node and port.
type ConnectionKey = (u64, usize, u64, usize);

/// What a render culled to a box ([`NodeGraph::dom_in_view`]) gave DOM to.
#[derive(Debug)]
struct CulledDom {
    /// The box the render was culled to.
    view: ViewWindow,
    /// `nodes[i]`: the i-th node of the graph has DOM.
    nodes: Vec<bool>,
    /// The connections that have DOM, sorted.
    connections: Vec<ConnectionKey>,
}

impl CulledDom {
    /// What a render of `graph` culled to `view` gives DOM to, by the tests
    /// the builder makes: [`node_in_view`] for each node of a registered type,
    /// [`connection_in_view`] for each connection that is drawn
    /// ([`drawn_connections`]).
    fn of(graph: &NodeGraph, index: &GraphIndex, view: ViewWindow) -> Self {
        let nodes: Vec<bool> = graph
            .nodes
            .iter()
            .map(|NodeIdNodeMap { node, .. }| {
                index
                    .node_type(graph, node.node_type)
                    .is_some_and(|i| node_in_view(graph, &i.node_type_info, node, &view))
            })
            .collect();
        let mut connections: Vec<ConnectionKey> = drawn_connections(graph, index)
            .iter()
            .filter(|c| connection_in_view(graph, &c.1, &view))
            .map(|c| (c.0.out_node_id.inner, c.0.out_idx, c.0.in_node_id.inner, c.0.in_idx))
            .collect();
        connections.sort_unstable();
        Self {
            view,
            nodes,
            connections,
        }
    }
}

/// Whether the end of a pan has to build the graph's DOM again: `graph` - the
/// graph at the offset the pan left it at - has a node or a connection in the
/// box that the render `built` gave no DOM. What the pan took out of the box
/// keeps its DOM until the next rebuild (nothing reads "has DOM" as "is in
/// the box"), so a pan among the nodes that have their DOM needs none: it
/// moved them with `transform`.
fn pan_needs_rebuild(built: &CulledDom, graph: &NodeGraph, index: &GraphIndex) -> bool {
    let now = CulledDom::of(graph, index, built.view);
    now.nodes
        .iter()
        .enumerate()
        .any(|(i, in_view)| *in_view && !built.nodes.get(i).copied().unwrap_or(false))
        || now
            .connections
            .iter()
            .any(|c| built.connections.binary_search(c).is_err())
}

/// How many entries of a graph's lists the lookups by id compared on this
/// thread ([`place_of`]): what the size sweeps of the tests read to say that
/// a render and a pan step find a node by bisection, not by a search of the
/// node list per connection or per box.
#[cfg(test)]
thread_local! {
    pub(crate) static GRAPH_LOOKUP_STEPS: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// The place of each of `ids` in its list, sorted by id; of equal ids the
/// first place only - what `iter().find(..)` finds.
fn first_places(ids: impl Iterator<Item = u64>) -> Vec<(u64, usize)> {
    let mut places: Vec<(u64, usize)> = ids.enumerate().map(|(place, id)| (id, place)).collect();
    // by id, then by place: of equal ids the first place leads its run
    places.sort_unstable();
    places.dedup_by_key(|entry| entry.0);
    places
}

/// The place of `id` in the list `places` was made from ([`first_places`]).
fn place_of(places: &[(u64, usize)], id: u64) -> Option<usize> {
    places
        .binary_search_by(|probe| {
            #[cfg(test)]
            GRAPH_LOOKUP_STEPS.with(|n| n.set(n.get() + 1));
            probe.0.cmp(&id)
        })
        .ok()
        .map(|at| places[at].1)
}

/// Where the node ids, node type ids and port type ids of a graph stand in
/// its three lists: made once per render (and kept in the render's dataset
/// for its callbacks), so that a connection finds its two nodes, a node its
/// type and a port its colour by bisection. The graph's own lists were
/// searched from the front for each: a render of n wired nodes compared
/// n * n ids, and so did every mouse move of a pan.
///
/// An index answers for the graph it was made of, and for that graph with
/// its nodes moved or wired - not after a node or a type was added, removed
/// or moved in its list (each answer is checked against the id it was asked
/// for, so a stale index finds nothing instead of another entry).
#[derive(Debug, Default)]
struct GraphIndex {
    nodes: Vec<(u64, usize)>,
    node_types: Vec<(u64, usize)>,
    io_types: Vec<(u64, usize)>,
}

impl GraphIndex {
    fn of(graph: &NodeGraph) -> Self {
        Self {
            nodes: first_places(graph.nodes.iter().map(|n| n.node_id.inner)),
            node_types: first_places(graph.node_types.iter().map(|t| t.node_type_id.inner)),
            io_types: first_places(
                graph
                    .input_output_types
                    .iter()
                    .map(|t| t.io_type_id.inner),
            ),
        }
    }

    /// What `graph.nodes.iter().find(|n| n.node_id == id)` finds.
    fn node<'a>(&self, graph: &'a NodeGraph, id: NodeGraphNodeId) -> Option<&'a NodeIdNodeMap> {
        graph
            .nodes
            .as_ref()
            .get(place_of(&self.nodes, id.inner)?)
            .filter(|n| n.node_id == id)
    }

    /// What `graph.node_types.iter().find(|t| t.node_type_id == id)` finds.
    fn node_type<'a>(
        &self,
        graph: &'a NodeGraph,
        id: NodeTypeId,
    ) -> Option<&'a NodeTypeIdInfoMap> {
        graph
            .node_types
            .as_ref()
            .get(place_of(&self.node_types, id.inner)?)
            .filter(|t| t.node_type_id == id)
    }

    /// What `graph.input_output_types.iter().find(|t| t.io_type_id == id)` finds.
    fn io_type<'a>(
        &self,
        graph: &'a NodeGraph,
        id: InputOutputTypeId,
    ) -> Option<&'a InputOutputTypeIdInfoMap> {
        graph
            .input_output_types
            .as_ref()
            .get(place_of(&self.io_types, id.inner)?)
            .filter(|t| t.io_type_id == id)
    }
}

/// The rect a connection from output `out_idx` of `out_node` to input
/// `in_idx` of `in_node` is drawn in, and whether it runs upwards / leftwards
/// in it (the swap flags).
#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
#[allow(clippy::cast_precision_loss)] // bounded layout/render numeric cast
fn rect_between(
    out_node: &NodeGraphNode,
    out_idx: usize,
    in_node: &NodeGraphNode,
    in_idx: usize,
) -> (LogicalRect, bool, bool) {
    let x_out = out_node.position.x + NODE_WIDTH;
    let y_out = out_node.position.y
        + V_OFFSET
        + (out_idx as f32 * (DIST_BETWEEN_NODES + CONNECTION_DOT_HEIGHT));

    let x_in = in_node.position.x;
    let y_in = in_node.position.y
        + V_OFFSET
        + (in_idx as f32 * (DIST_BETWEEN_NODES + CONNECTION_DOT_HEIGHT));

    let should_swap_vertical = y_in > y_out;
    let should_swap_horizontal = x_in < x_out;

    let width = (x_in - x_out).abs();
    let height = (y_in - y_out).abs() + CONNECTION_DOT_HEIGHT;

    let x = x_in.min(x_out);
    let y = y_in.min(y_out);

    (
        LogicalRect {
            size: LogicalSize { width, height },
            origin: LogicalPosition { x, y },
        },
        should_swap_vertical,
        should_swap_horizontal,
    )
}

/// The rect `connection` is drawn in ([`rect_between`] its two nodes, found
/// through the graph's `index`); `None` when one of them is no node of the
/// graph.
fn connection_rect(
    node_graph: &NodeGraph,
    index: &GraphIndex,
    connection: ConnectionLocalDataset,
) -> Option<(LogicalRect, bool, bool)> {
    let out_node = index.node(node_graph, connection.out_node_id)?;
    let in_node = index.node(node_graph, connection.in_node_id)?;
    Some(rect_between(
        &out_node.node,
        connection.out_idx,
        &in_node.node,
        connection.in_idx,
    ))
}

// calculates the rect on which the connection is drawn in the UI
/// [`connection_rect`] by a search of the node list for the two nodes: what
/// the tests of the rect's geometry call, and what the indexed lookup must
/// agree with.
#[cfg(test)]
fn get_rect(
    node_graph: &NodeGraph,
    connection: ConnectionLocalDataset,
) -> Option<(LogicalRect, bool, bool)> {
    let ConnectionLocalDataset {
        out_node_id,
        out_idx,
        in_node_id,
        in_idx,
        ..
    } = connection;
    let out_node = node_graph.nodes.iter().find(|i| i.node_id == out_node_id)?;
    let in_node = node_graph.nodes.iter().find(|i| i.node_id == in_node_id)?;
    Some(rect_between(&out_node.node, out_idx, &in_node.node, in_idx))
}

/// How a render of the graph carries the graph's offset (A3-solver-35b).
///
/// The offset moves every node and every wire by the same amount. Carried by
/// each node box and wire in its own `transform`, a step of a pan is one write
/// per box and wire that has DOM, and the end of the pan one clear each.
/// Carried by the two containers - the wires' and the nodes' - it is two
/// writes and two clears, whatever the graph holds: a node box then stands at
/// `translate(position)`, a wire at `translate(rect.origin)`, in the graph's
/// own coordinates, and its container moves them all by
/// `translate(offset)`. The picture is the same: a translation around a
/// box's own transform adds to its translation, and the scale of a box acts
/// about the box's centre under either.
///
/// Example, offset (7, 9), a node at (300, 40): `Nodes` gives its box
/// `translate(307px, 49px)` in an untransformed container; `Containers` gives
/// the box `translate(300px, 40px)` and its container `translate(7px, 9px)`,
/// which paints it at (300 + 7, 40 + 9) = (307, 49).
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum PanMode {
    /// On the two containers: the default.
    Containers,
    /// On every node box and wire, as before A3-solver-35b: built by
    /// `NodeGraph::dom_in_view_as`, for the tests that compare the two.
    Nodes,
}

/// The [`PanMode`] of a graph built by [`NodeGraph::dom_in_view`]: `Containers`. The
/// environment variable that asked for `Nodes` (`AZ_NODEGRAPH_PAN=nodes`) is gone: a widget
/// builder has no window to ask for the process's settings, and a switch that no builder can
/// reach is dead.
const fn pan_mode() -> PanMode {
    PanMode::Containers
}

/// The part of the graph's offset a node box or a wire carries in its own
/// `transform`: all of it, or none when the containers carry it.
const fn offset_in_boxes(graph: &NodeGraph, pan: PanMode) -> (f32, f32) {
    match pan {
        PanMode::Nodes => (graph.offset.x, graph.offset.y),
        PanMode::Containers => (0.0, 0.0),
    }
}

/// `transform: translate(offset)`: what each of the two containers declares
/// when the containers carry the graph's offset, and what a step of a pan
/// writes on each of them. A write of nothing but `transform` moves the
/// container by the value its reference frame binds: no restyle, no layout,
/// no display list.
fn container_transform(graph: &NodeGraph) -> CssProperty {
    CssProperty::transform(
        vec![StyleTransform::Translate(StyleTransformTranslate2D {
            x: PixelValue::px(graph.offset.x),
            y: PixelValue::px(graph.offset.y),
        })]
        .into(),
    )
}

/// What a container of the graph declares: its `constants` and, when the
/// containers carry the graph's offset, [`container_transform`] - at the
/// offset (0, 0) too, so that the container has its reference frame, and the
/// frame its key, before the first pan writes a value under it.
fn container_props(
    constants: &'static [CssPropertyWithConditions],
    graph: &NodeGraph,
    pan: PanMode,
) -> CssPropertyWithConditionsVec {
    match pan {
        PanMode::Nodes => CssPropertyWithConditionsVec::from_const_slice(constants),
        PanMode::Containers => {
            let mut props = Vec::with_capacity(constants.len() + 1);
            props.extend_from_slice(constants);
            props.push(CssPropertyWithConditions::simple(container_transform(graph)));
            props.into()
        }
    }
}

/// What a step of a node drag writes on the box of a connection of the
/// dragged node, `rect` being where [`connection_rect`] puts it now: its `transform`
/// (the scale included, and the graph's offset when the boxes carry it,
/// [`offset_in_boxes`]) and nothing else. A write of
/// nothing but `transform` moves the box by the value its reference frame
/// binds: no restyle, no layout, no display list.
///
/// Not the box's `width` and `height`: two layout properties per connection
/// per mouse move, each a relayout of the window. The box keeps the size it
/// was built with until the graph is built again, and nothing reads that size:
/// the pieces of the wire follow by their own transforms
/// ([`wire_piece_transforms`]), a connection's nodes carry no callback (nothing
/// is hit-tested on them), and [`connection_rect`], the cull test and the builder
/// read the graph, not the DOM.
#[allow(clippy::float_cmp)] // intentional exact compare: at scale 1 the transform carries no scale
fn connection_drag_writes(
    graph: &NodeGraph,
    rect: &LogicalRect,
    pan: PanMode,
) -> Vec<CssProperty> {
    let offset = offset_in_boxes(graph, pan);
    let translate = StyleTransformTranslate2D {
        x: PixelValue::px(offset.0 + rect.origin.x),
        y: PixelValue::px(offset.1 + rect.origin.y),
    };
    vec![CssProperty::transform(
        if graph.scale_factor == 1.0 {
            vec![StyleTransform::Translate(translate)]
        } else {
            vec![
                StyleTransform::Translate(translate),
                StyleTransform::ScaleX(PercentageValue::new(graph.scale_factor * 100.0)),
                StyleTransform::ScaleY(PercentageValue::new(graph.scale_factor * 100.0)),
            ]
        }
        .into(),
    )]
}

/// What a pan of the graph writes on its node boxes when the boxes carry the
/// graph's offset ([`PanMode::Nodes`]; with [`PanMode::Containers`] a pan
/// writes [`container_transform`] on the two containers and no box): for
/// each of `boxes` - a
/// node box and the dataset it carries - whose dataset names a node of
/// `graph`, the `transform` that puts the box where the node stands under the
/// graph's offset. A box without a dataset, with a dataset of another type or
/// of a node the graph does not have is passed over; the boxes after it are
/// written like the ones before it.
#[allow(clippy::float_cmp)] // intentional exact compare: at scale 1 the transform carries no scale
fn pan_node_writes<N>(
    graph: &NodeGraph,
    index: &GraphIndex,
    boxes: Vec<(N, Option<RefAny>)>,
) -> Vec<(N, CssProperty)> {
    let mut writes = Vec::with_capacity(boxes.len());
    for (node_box, dataset) in boxes {
        let Some(mut dataset) = dataset else {
            continue;
        };
        let Some(node_id) = dataset
            .downcast_ref::<NodeLocalDataset>()
            .map(|node| node.node_id)
        else {
            continue;
        };
        let Some(position) = index.node(graph, node_id).map(|i| i.node.position) else {
            continue;
        };
        let translate = StyleTransformTranslate2D {
            x: PixelValue::px(position.x + graph.offset.x),
            y: PixelValue::px(position.y + graph.offset.y),
        };
        writes.push((
            node_box,
            CssProperty::transform(
                if graph.scale_factor == 1.0 {
                    vec![StyleTransform::Translate(translate)]
                } else {
                    vec![
                        StyleTransform::Translate(translate),
                        StyleTransform::ScaleX(PercentageValue::new(graph.scale_factor * 100.0)),
                        StyleTransform::ScaleY(PercentageValue::new(graph.scale_factor * 100.0)),
                    ]
                }
                .into(),
            ),
        ));
    }
    writes
}

extern "C" fn nodegraph_set_active_node(mut refany: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut refany) = refany.downcast_mut::<NodeLocalDataset>() {
        let node_id = refany.node_id;
        if let Some(mut backref) = refany.backref.downcast_mut::<NodeGraphLocalDataset>() {
            backref.active_node_being_dragged = Some(node_id);
        }
    }
    Update::DoNothing
}

/// A3-solver-55 (the widget half): the gesture is over, its transforms go back to the model.
///
/// A drag or a pan writes `set_css_property(box, transform)` per mouse move, which pins the
/// value as an override (and keeps the box's own style equal to it). An override is carried
/// onto the matched node of every rebuild and outranks the rebuilt style, so a rebuild from
/// a model that says otherwise - an undo of the move, a programmatic move, a zoom - showed
/// the gesture's transform. The override of every node box and wire is cleared here: the
/// own styles are in sync, so the picture stays (the engine takes the entry out and nothing
/// else, `LayoutWindow::apply_node_css_change`), and the next rebuild is the model's.
///
/// `graph_box` is the graph's box (the node the drag and the release are heard on): its
/// first child holds the wires, the next one the nodes, each in a holder of its own
/// (`dom_in_view`).
///
/// A3-solver-35b: what is cleared is what the gesture wrote on. A pan (`panned`) wrote on
/// the two containers when they carry the offset (`pan`), two clears; a node drag
/// (`node_dragged`) wrote on node boxes, wires and the pieces of the wires; a pan that moved
/// every box itself ([`PanMode::Nodes`]) on node boxes and wires: one clear for each.
fn release_gesture_transforms(
    info: &mut CallbackInfo,
    graph_box: azul_core::dom::DomNodeId,
    pan: PanMode,
    panned: bool,
    node_dragged: bool,
) {
    let Some(connections) = info.get_first_child(graph_box) else {
        return;
    };
    let nodes = info.get_next_sibling(connections);
    let mut written = Vec::new();
    if panned && pan == PanMode::Containers {
        written.push(connections);
        written.extend(nodes);
    }
    if node_dragged || (panned && pan == PanMode::Nodes) {
        let mut next = info.get_first_child(connections);
        while let Some(holder) = next {
            next = info.get_next_sibling(holder);
            let Some(wire) = info.get_first_child(holder) else {
                continue;
            };
            written.push(wire);
            let mut piece = if node_dragged { info.get_first_child(wire) } else { None };
            while let Some(node) = piece {
                piece = info.get_next_sibling(node);
                written.push(node);
            }
        }
        if let Some(nodes) = nodes {
            let mut next = info.get_first_child(nodes);
            while let Some(holder) = next {
                next = info.get_next_sibling(holder);
                written.extend(info.get_first_child(holder));
            }
        }
    }
    for node in written {
        info.override_css_property(node, CssProperty::initial(CssPropertyType::Transform));
    }
}

extern "C" fn nodegraph_unset_active_node(mut refany: RefAny, mut info: CallbackInfo) -> Update {
    if let Some(mut refany) = refany.downcast_mut::<NodeGraphLocalDataset>() {
        let (node_dragged, panned) =
            (refany.active_node_being_dragged.is_some(), refany.graph_dragged);
        if node_dragged || panned {
            let graph_box = info.get_hit_node();
            release_gesture_transforms(&mut info, graph_box, refany.pan, panned, node_dragged);
        }
        refany.active_node_being_dragged = None;
        // A graph dragged while its DOM is culled to the box shows the nodes the
        // drag brought near the box only once its DOM is built again at the
        // offset the drag ended at (the drag moved the DOM nodes it has): ask
        // the app for one rebuild when the button goes up - if the drag brought
        // one near that has no DOM (`pan_needs_rebuild`); a drag among the
        // nodes that have theirs is done. The app keeps the offset current in
        // `on_node_graph_dragged`.
        if core::mem::take(&mut refany.graph_dragged) {
            if let Some(built) = refany.culled.as_ref() {
                if pan_needs_rebuild(built, &refany.node_graph, &refany.index) {
                    return Update::RefreshDom;
                }
            }
        }
    }
    Update::DoNothing
}

// drag either the graph or the currently active nodes
#[allow(clippy::float_cmp)] // intentional exact compare: change-detection / identity fast-path / cache-key match
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
#[allow(clippy::single_match_else)] // drag-node (Some) and drag-graph (None) are each ~135-line
                                    // blocks; match labels the two modes far more clearly than
                                    // if-let/else
extern "C" fn nodegraph_drag_graph_or_nodes(mut refany: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut refany) = refany.downcast_mut::<NodeGraphLocalDataset>() else {
        return Update::DoNothing;
    };
    let refany = &mut *refany;

    let Some(prev) = info.get_previous_mouse_state() else {
        return Update::DoNothing;
    };
    let cur = info.get_current_mouse_state();
    if !(cur.left_down && prev.left_down) {
        // event is not a drag event
        //
        // A3-solver-55b: a move with the button UP while a gesture is still on
        // record: the button went up outside the graph's box, where
        // `nodegraph_unset_active_node` (heard on the box only) did not hear
        // it. The gesture ends here as it ends there: its transforms go back
        // to the model, and a pan that brought a node without DOM near the box
        // asks for its one rebuild. (Not on the move that carries the press -
        // the button is down then - so a node just made active stays active.)
        let (node_dragged, panned) =
            (refany.active_node_being_dragged.is_some(), refany.graph_dragged);
        if !cur.left_down && (node_dragged || panned) {
            let graph_box = info.get_hit_node();
            release_gesture_transforms(&mut info, graph_box, refany.pan, panned, node_dragged);
            refany.active_node_being_dragged = None;
            if core::mem::take(&mut refany.graph_dragged) {
                if let Some(built) = refany.culled.as_ref() {
                    if pan_needs_rebuild(built, &refany.node_graph, &refany.index) {
                        return Update::RefreshDom;
                    }
                }
            }
        }
        return Update::DoNothing;
    }

    let (InWindow(current_mouse_pos), InWindow(previous_mouse_pos)) =
        (cur.cursor_position, prev.cursor_position)
    else {
        return Update::DoNothing;
    };

    let dx = (current_mouse_pos.x - previous_mouse_pos.x) * (1.0 / refany.node_graph.scale_factor);
    let dy = (current_mouse_pos.y - previous_mouse_pos.y) * (1.0 / refany.node_graph.scale_factor);
    let nodegraph_node = info.get_hit_node();

    let should_update = match refany.active_node_being_dragged {
        // drag node
        Some(node_graph_node_id) => {
            let dragged_node_marker = node_marker(&refany.marker_prefix, node_graph_node_id);

            let result = match refany.callbacks.on_node_dragged.as_ref() {
                Some(OnNodeDragged { callback, refany }) => callback.invoke(
                    refany.clone(),
                    info,
                    node_graph_node_id,
                    NodeDragAmount { x: dx, y: dy },
                ),
                None => Update::DoNothing,
            };

            // update the visual transform of the node in the UI
            let node_position = match refany
                .node_graph
                .nodes
                .iter_mut()
                .find(|i| i.node_id == node_graph_node_id)
            {
                Some(s) => {
                    s.node.position.x += dx;
                    s.node.position.y += dy;
                    s.node.position
                }
                None => return Update::DoNothing,
            };

            let Some(visual_node_id) = info.get_node_id_by_marker(dragged_node_marker) else {
                return Update::DoNothing;
            };

            // (with the graph's offset when the boxes carry it, A3-solver-35b)
            let offset = offset_in_boxes(&refany.node_graph, refany.pan);
            let node_transform = StyleTransformTranslate2D {
                x: PixelValue::px(node_position.x + offset.0),
                y: PixelValue::px(node_position.y + offset.1),
            };

            info.set_css_property(
                visual_node_id,
                CssProperty::transform(
                    if refany.node_graph.scale_factor == 1.0 {
                        vec![StyleTransform::Translate(node_transform)]
                    } else {
                        vec![
                            StyleTransform::Translate(node_transform),
                            StyleTransform::ScaleX(PercentageValue::new(
                                refany.node_graph.scale_factor * 100.0,
                            )),
                            StyleTransform::ScaleY(PercentageValue::new(
                                refany.node_graph.scale_factor * 100.0,
                            )),
                        ]
                    }
                    .into(),
                ),
            );

            // the node containing all the connection lines: the first child
            // of the graph's box, as `dom_in_view` builds it
            let Some(connection_container_nodeid) = info.get_first_child(nodegraph_node) else {
                return result;
            };

            // animate all the connections
            let mut first_connection_child = info.get_first_child(connection_container_nodeid);

            while let Some(connection_nodeid) = first_connection_child {
                first_connection_child = info.get_next_sibling(connection_nodeid);

                let Some(first_child) = info.get_first_child(connection_nodeid) else {
                    continue;
                };

                let Some(mut dataset) = info.get_dataset(first_child) else {
                    continue;
                };

                let Some(mut cld) = dataset.downcast_mut::<ConnectionLocalDataset>() else {
                    continue;
                };

                if !(cld.out_node_id == node_graph_node_id || cld.in_node_id == node_graph_node_id)
                {
                    continue; // connection does not need to be modified
                }

                let Some((new_rect, swap_vert, swap_horz)) =
                    connection_rect(&refany.node_graph, &refany.index, *cld)
                else {
                    continue;
                };

                cld.swap_vert = swap_vert;
                cld.swap_horz = swap_horz;

                for property in
                    connection_drag_writes(&refany.node_graph, &new_rect, refany.pan)
                {
                    info.set_css_property(first_child, property);
                }
                let mut piece = info.get_first_child(first_child);
                for transform in wire_piece_transforms(new_rect.size, swap_vert, swap_horz) {
                    let Some(node) = piece else {
                        break;
                    };
                    info.set_css_property(node, transform);
                    piece = info.get_next_sibling(node);
                }
            }

            result
        }
        // drag graph
        None => {
            let result = match refany.callbacks.on_node_graph_dragged.as_ref() {
                Some(OnNodeGraphDragged { callback, refany }) => {
                    callback.invoke(refany.clone(), info, GraphDragAmount { x: dx, y: dy })
                }
                None => Update::DoNothing,
            };

            refany.node_graph.offset.x += dx;
            refany.node_graph.offset.y += dy;
            refany.graph_dragged = true;

            // Update the visual node positions: the graph's box holds the
            // connections container, then the nodes container
            let Some(connection_container_nodeid) = info.get_first_child(nodegraph_node) else {
                return Update::DoNothing;
            };

            let Some(node_container) = info.get_next_sibling(connection_container_nodeid) else {
                return Update::DoNothing;
            };

            // A3-solver-35b: the two containers carry the offset - a step of
            // the pan is these two writes, and no node box or wire is walked
            // (the walks below start at nothing). With the offset on every
            // box (`PanMode::Nodes`) each box and wire is written, as before.
            let per_box = refany.pan == PanMode::Nodes;
            if !per_box {
                let offset = container_transform(&refany.node_graph);
                info.set_css_property(connection_container_nodeid, offset.clone());
                info.set_css_property(node_container, offset);
            }

            // The node boxes - the first child of each child of the container -
            // with their datasets. A step takes the next sibling before it
            // looks at the node it stands on, so the walk ends with the
            // siblings whatever a node turns out to be.
            let mut node_boxes = Vec::new();
            let mut next_node = if per_box {
                info.get_first_child(node_container)
            } else {
                None
            };
            while let Some(node) = next_node {
                next_node = info.get_next_sibling(node);
                if let Some(node_box) = info.get_first_child(node) {
                    node_boxes.push((node_box, info.get_dataset(node_box)));
                }
            }

            for (node_box, transform) in
                pan_node_writes(&refany.node_graph, &refany.index, node_boxes)
            {
                info.set_css_property(node_box, transform);
            }

            // Update the connection positions
            let mut first_connection_child = if per_box {
                info.get_first_child(connection_container_nodeid)
            } else {
                None
            };

            while let Some(connection_nodeid) = first_connection_child {
                first_connection_child = info.get_next_sibling(connection_nodeid);

                let Some(first_child) = info.get_first_child(connection_nodeid) else {
                    continue;
                };

                let Some(mut dataset) = info.get_dataset(first_child) else {
                    continue;
                };

                let Some(cld) = dataset.downcast_ref::<ConnectionLocalDataset>() else {
                    continue;
                };

                let Some((new_rect, _, _)) =
                    connection_rect(&refany.node_graph, &refany.index, *cld)
                else {
                    continue;
                };

                info.set_css_property(
                    first_child,
                    CssProperty::transform(
                        vec![
                            StyleTransform::Translate(StyleTransformTranslate2D {
                                x: PixelValue::px(refany.node_graph.offset.x + new_rect.origin.x),
                                y: PixelValue::px(refany.node_graph.offset.y + new_rect.origin.y),
                            }),
                            StyleTransform::ScaleX(PercentageValue::new(
                                refany.node_graph.scale_factor * 100.0,
                            )),
                            StyleTransform::ScaleY(PercentageValue::new(
                                refany.node_graph.scale_factor * 100.0,
                            )),
                        ]
                        .into(),
                    ),
                );
            }

            result
        }
    };

    info.stop_propagation();

    should_update
}

extern "C" fn nodegraph_duplicate_node(mut refany: RefAny, _info: CallbackInfo) -> Update {
    let Some(_data) = refany.downcast_mut::<NodeLocalDataset>() else {
        return Update::DoNothing;
    };

    Update::DoNothing // TODO
}

extern "C" fn nodegraph_delete_node(mut refany: RefAny, mut info: CallbackInfo) -> Update {
    let Some(mut refany) = refany.downcast_mut::<NodeLocalDataset>() else {
        return Update::DoNothing;
    };

    let node_id = refany.node_id;

    let Some(mut backref) = refany.backref.downcast_mut::<NodeGraphLocalDataset>() else {
        return Update::DoNothing;
    };

    let result = match backref.callbacks.on_node_removed.as_ref() {
        Some(OnNodeRemoved { callback, refany }) => callback.invoke(refany.clone(), info, node_id),
        None => Update::DoNothing,
    };

    result
}

#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
#[allow(clippy::match_same_arms)] // enum/value mapping/dispatch table: one arm per input variant
                                  // (or cross-type bindings that can't merge)
extern "C" fn nodegraph_context_menu_click(mut refany: RefAny, mut info: CallbackInfo) -> Update {
    use azul_core::window::CursorPosition;

    let Some(mut refany) = refany.downcast_mut::<ContextMenuEntryLocalDataset>() else {
        return Update::DoNothing;
    };

    let new_node_type = refany.node_type;

    let Some(mut backref) = refany.backref.downcast_mut::<NodeGraphLocalDataset>() else {
        return Update::DoNothing;
    };

    // The wrapper root carries the render's marker prefix (see
    // `NodeGraph::dom`); resolving it is what tells us whether this graph is
    // actually in the DOM right now.
    let Some(node_graph_wrapper_id) = info.get_node_id_by_marker(backref.marker_prefix.clone())
    else {
        return Update::DoNothing;
    };

    let node_wrapper_offset = info
        .get_node_position(node_graph_wrapper_id)
        .map_or((0.0, 0.0), |p| (p.x, p.y));

    let cursor_in_viewport = match info.get_current_mouse_state().cursor_position {
        InWindow(i) => i,
        CursorPosition::OutOfWindow(i) => i,
        CursorPosition::Uninitialized => LogicalPosition::zero(),
    };

    let new_node_pos = NodeGraphNodePosition {
        x: (cursor_in_viewport.x - node_wrapper_offset.0) * (1.0 / backref.node_graph.scale_factor)
            - backref.node_graph.offset.x,
        y: (cursor_in_viewport.y - node_wrapper_offset.1) * (1.0 / backref.node_graph.scale_factor)
            - backref.node_graph.offset.y,
    };

    let new_node_id = backref.node_graph.generate_unique_node_id();

    let result = match backref.callbacks.on_node_added.as_ref() {
        Some(OnNodeAdded { callback, refany }) => callback.invoke(
            refany.clone(),
            info,
            new_node_type,
            new_node_id,
            new_node_pos,
        ),
        None => Update::DoNothing,
    };

    result
}

extern "C" fn nodegraph_input_output_connect(mut refany: RefAny, mut info: CallbackInfo) -> Update {
    use self::InputOrOutput::{Input, Output};

    let Some(mut refany) = refany.downcast_mut::<NodeInputOutputLocalDataset>() else {
        return Update::DoNothing;
    };

    let io_id = refany.io_id;

    let Some(mut backref) = refany.backref.downcast_mut::<NodeLocalDataset>() else {
        return Update::DoNothing;
    };

    let node_id = backref.node_id;

    let Some(mut backref) = backref.backref.downcast_mut::<NodeGraphLocalDataset>() else {
        return Update::DoNothing;
    };

    let (input_node, input_index, output_node, output_index) =
        match backref.last_input_or_output_clicked {
            None => {
                backref.last_input_or_output_clicked = Some((node_id, io_id));
                return Update::DoNothing;
            }
            Some((prev_node_id, prev_io_id)) => {
                match (prev_io_id, io_id) {
                    (Input(i), Output(o)) => (prev_node_id, i, node_id, o),
                    (Output(o), Input(i)) => (node_id, i, prev_node_id, o),
                    _ => {
                        // error: trying to connect input to input or output to output
                        backref.last_input_or_output_clicked = None;
                        return Update::DoNothing;
                    }
                }
            }
        };

    // verify that the nodetype matches
    match backref.node_graph.connect_input_output(
        input_node,
        input_index,
        output_node,
        output_index,
    ) {
        Ok(()) => {}
        Err(e) => {
            eprintln!("{e:?}");
            backref.last_input_or_output_clicked = None;
            return Update::DoNothing;
        }
    }

    let result = if let Some(OnNodeConnected { callback, refany }) = backref.callbacks.on_node_connected.as_ref() {
        callback.invoke(
            refany.clone(),
            info,
            input_node,
            input_index,
            output_node,
            output_index,
        )
    } else {
        // Connected, and nobody listens: the pick is over all the same.
        Update::DoNothing
    };
    backref.last_input_or_output_clicked = None;

    result
}

/// What a port declares: a button named by its data type, told as an input or an output (the
/// engine's word `kind_key`), with the nodes it is wired to as its value, and not picked up.
fn port_info(name: AzString, kind_key: &'static str, wired: Option<AzString>) -> AccessibilityInfo {
    AccessibilityInfo {
        role: AccessibilityRole::PushButton,
        accessibility_name: Some(name).into(),
        description: Some(AzString::tr(kind_key)).into(),
        accessibility_value: wired.into(),
        states: crate::widgets::roving::selection_states(false),
        ..Default::default()
    }
}

/// The most nodes a port's value names; a wire from an output may go to any number of inputs.
const MAX_WIRED_NAMES: usize = 5;

/// The names of the nodes the port `io` of `node` is wired to, as the port's value (`None` for a
/// port that is not wired).
fn wired_to(
    graph: &NodeGraph,
    index: &GraphIndex,
    node: &NodeGraphNode,
    io: InputOrOutput,
) -> Option<AzString> {
    let name_of = |id: NodeGraphNodeId| -> Option<String> {
        let other = index.node(graph, id)?;
        let kind = index.node_type(graph, other.node.node_type)?;
        Some(kind.node_type_info.node_type_name.as_str().to_string())
    };
    let mut names: Vec<String> = Vec::new();
    match io {
        InputOrOutput::Input(i) => {
            for wire in node.connect_in.iter().filter(|w| w.input_index == i) {
                names.extend(wire.connects_to.iter().filter_map(|to| name_of(to.node_id)));
            }
        }
        InputOrOutput::Output(o) => {
            for wire in node.connect_out.iter().filter(|w| w.output_index == o) {
                names.extend(wire.connects_to.iter().filter_map(|to| name_of(to.node_id)));
            }
        }
    }
    if names.is_empty() {
        return None;
    }
    if names.len() > MAX_WIRED_NAMES {
        names.truncate(MAX_WIRED_NAMES);
        names.push("...".to_string());
    }
    Some(names.join(", ").into())
}

/// A key on a focused node: Delete removes it; the arrow keys, Home and End move the focus to
/// another node of the graph. Tab goes on into its ports and fields.
extern "C" fn nodegraph_node_key(refany: RefAny, mut info: CallbackInfo) -> Update {
    use azul_core::window::VirtualKeyCode as K;

    use crate::widgets::roving::{self, Step};

    let Some(key) = roving::plain_key(&info.get_current_keyboard_state()) else {
        return Update::DoNothing;
    };
    let step = match key {
        K::Delete | K::Back => {
            info.prevent_default();
            return nodegraph_delete_node(refany, info);
        }
        K::Right | K::Down => Step::Next,
        K::Left | K::Up => Step::Previous,
        K::Home => Step::First,
        K::End => Step::Last,
        _ => return Update::DoNothing,
    };
    info.prevent_default();
    let focused = info.get_hit_node();
    let Some(holder) = info.get_parent(focused) else {
        return Update::DoNothing;
    };
    let Some(container) = info.get_parent(holder) else {
        return Update::DoNothing;
    };
    // The node boxes in the order they are drawn: the first child of each holder.
    let mut boxes = Vec::new();
    let mut next = info.get_first_child(container);
    while let Some(h) = next {
        boxes.extend(info.get_first_child(h));
        next = info.get_next_sibling(h);
    }
    let Some(at) = boxes.iter().position(|b| *b == focused) else {
        return Update::DoNothing;
    };
    if let Some(to) = roving::step_target(at, boxes.len(), step, false) {
        if to != at {
            roving::move_stop(&mut info, &boxes, to);
        }
    }
    Update::DoNothing
}

/// Runs `f` on the graph behind a port's data.
fn with_graph<R>(
    port: &mut RefAny,
    f: impl FnOnce(&mut NodeGraphLocalDataset) -> R,
) -> Option<R> {
    let mut port = port.downcast_mut::<NodeInputOutputLocalDataset>()?;
    let mut node = port.backref.downcast_mut::<NodeLocalDataset>()?;
    let mut graph = node.backref.downcast_mut::<NodeGraphLocalDataset>()?;
    Some(f(&mut graph))
}

/// A key on a focused port. Enter or Space picks up an output and connects it to the input they
/// are pressed on next (or the other way round), as the two clicks do; Escape lets go of the pick;
/// Delete and Backspace cut the port's wires, as a middle click does.
extern "C" fn nodegraph_port_key(mut refany: RefAny, mut info: CallbackInfo) -> Update {
    use azul_core::window::VirtualKeyCode as K;

    use crate::widgets::roving;

    let Some(key) = roving::plain_key(&info.get_current_keyboard_state()) else {
        return Update::DoNothing;
    };
    match key {
        K::Return | K::Space => {
            info.prevent_default();
            // The port the press picks up is told as selected; the one picked before, as let go.
            let hit = info.get_hit_node();
            let (picked_before, picks_up) = with_graph(&mut refany, |g| {
                if g.last_input_or_output_clicked.is_none() {
                    g.picked_port = Some(hit);
                    (None, true)
                } else {
                    (g.picked_port.take(), false)
                }
            })
            .unwrap_or((None, false));
            if let Some(before) = picked_before {
                info.set_accessibility_state(before, roving::selection_states(false));
            }
            if picks_up {
                info.set_accessibility_state(hit, roving::selection_states(true));
            }
            nodegraph_input_output_connect(refany, info)
        }
        K::Escape => {
            let picked = with_graph(&mut refany, |g| {
                g.last_input_or_output_clicked = None;
                g.picked_port.take()
            })
            .flatten();
            // Nothing picked up: Escape is not this port's.
            if let Some(picked) = picked {
                info.prevent_default();
                info.set_accessibility_state(picked, roving::selection_states(false));
            }
            Update::DoNothing
        }
        K::Delete | K::Back => {
            info.prevent_default();
            nodegraph_input_output_disconnect(refany, info)
        }
        _ => Update::DoNothing,
    }
}

extern "C" fn nodegraph_input_output_disconnect(mut refany: RefAny, info: CallbackInfo) -> Update {
    use self::InputOrOutput::{Input, Output};

    let Some(mut refany) = refany.downcast_mut::<NodeInputOutputLocalDataset>() else {
        return Update::DoNothing;
    };

    let io_id = refany.io_id;

    let Some(mut backref) = refany.backref.downcast_mut::<NodeLocalDataset>() else {
        return Update::DoNothing;
    };

    let node_id = backref.node_id;

    let Some(mut backref) = backref.backref.downcast_mut::<NodeGraphLocalDataset>() else {
        return Update::DoNothing;
    };

    let mut result = Update::DoNothing;
    match io_id {
        Input(i) => {
            result.max_self(
                match backref.callbacks.on_node_input_disconnected.as_ref() {
                    Some(OnNodeInputDisconnected { callback, refany }) => {
                        callback.invoke(refany.clone(), info, node_id, i)
                    }
                    None => Update::DoNothing,
                },
            );
        }
        Output(o) => {
            result.max_self(
                match backref.callbacks.on_node_output_disconnected.as_ref() {
                    Some(OnNodeOutputDisconnected { callback, refany }) => {
                        callback.invoke(refany.clone(), info, node_id, o)
                    }
                    None => Update::DoNothing,
                },
            );
        }
    }

    result
}

extern "C" fn nodegraph_on_textinput_focus_lost(
    mut refany: RefAny,
    info: CallbackInfo,
    textinputstate: TextInputState,
) -> Update {
    let Some(mut refany) = refany.downcast_mut::<NodeFieldLocalDataset>() else {
        return Update::DoNothing;
    };

    let field_idx = refany.field_idx;

    let Some(mut node_local_dataset) = refany.backref.downcast_mut::<NodeLocalDataset>() else {
        return Update::DoNothing;
    };

    let node_id = node_local_dataset.node_id;

    let Some(mut node_graph) = node_local_dataset
        .backref
        .downcast_mut::<NodeGraphLocalDataset>()
    else {
        return Update::DoNothing;
    };

    let node_type = match node_graph
        .node_graph
        .nodes
        .iter()
        .find(|i| i.node_id == node_id)
    {
        Some(s) => s.node.node_type,
        None => return Update::DoNothing,
    };

    let result = match node_graph.callbacks.on_node_field_edited.as_ref() {
        Some(OnNodeFieldEdited { refany, callback }) => callback.invoke(
            refany.clone(),
            info,
            node_id,
            field_idx,
            node_type,
            NodeTypeFieldValue::TextInput(textinputstate.get_text().into()),
        ),
        None => Update::DoNothing,
    };

    result
}

extern "C" fn nodegraph_on_numberinput_focus_lost(
    mut refany: RefAny,
    info: CallbackInfo,
    numberinputstate: NumberInputState,
) -> Update {
    let Some(mut refany) = refany.downcast_mut::<NodeFieldLocalDataset>() else {
        return Update::DoNothing;
    };

    let field_idx = refany.field_idx;

    let Some(mut node_local_dataset) = refany.backref.downcast_mut::<NodeLocalDataset>() else {
        return Update::DoNothing;
    };

    let node_id = node_local_dataset.node_id;

    let Some(mut node_graph) = node_local_dataset
        .backref
        .downcast_mut::<NodeGraphLocalDataset>()
    else {
        return Update::DoNothing;
    };

    let node_type = match node_graph
        .node_graph
        .nodes
        .iter()
        .find(|i| i.node_id == node_id)
    {
        Some(s) => s.node.node_type,
        None => return Update::DoNothing,
    };

    let result = match node_graph.callbacks.on_node_field_edited.as_ref() {
        Some(OnNodeFieldEdited { refany, callback }) => callback.invoke(
            refany.clone(),
            info,
            node_id,
            field_idx,
            node_type,
            NodeTypeFieldValue::NumberInput(numberinputstate.number),
        ),
        None => Update::DoNothing,
    };

    result
}

extern "C" fn nodegraph_on_checkbox_value_changed(
    mut refany: RefAny,
    info: CallbackInfo,
    checkboxinputstate: CheckBoxState,
) -> Update {
    let Some(mut refany) = refany.downcast_mut::<NodeFieldLocalDataset>() else {
        return Update::DoNothing;
    };

    let field_idx = refany.field_idx;

    let Some(mut node_local_dataset) = refany.backref.downcast_mut::<NodeLocalDataset>() else {
        return Update::DoNothing;
    };

    let node_id = node_local_dataset.node_id;

    let Some(mut node_graph) = node_local_dataset
        .backref
        .downcast_mut::<NodeGraphLocalDataset>()
    else {
        return Update::DoNothing;
    };

    let node_type = match node_graph
        .node_graph
        .nodes
        .iter()
        .find(|i| i.node_id == node_id)
    {
        Some(s) => s.node.node_type,
        None => return Update::DoNothing,
    };

    let result = match node_graph.callbacks.on_node_field_edited.as_ref() {
        Some(OnNodeFieldEdited { refany, callback }) => callback.invoke(
            refany.clone(),
            info,
            node_id,
            field_idx,
            node_type,
            NodeTypeFieldValue::CheckBox(checkboxinputstate.checked),
        ),
        None => Update::DoNothing,
    };

    result
}

extern "C" fn nodegraph_on_colorinput_value_changed(
    mut refany: RefAny,
    info: CallbackInfo,
    colorinputstate: ColorInputState,
) -> Update {
    let Some(mut refany) = refany.downcast_mut::<NodeFieldLocalDataset>() else {
        return Update::DoNothing;
    };

    let field_idx = refany.field_idx;

    let Some(mut node_local_dataset) = refany.backref.downcast_mut::<NodeLocalDataset>() else {
        return Update::DoNothing;
    };

    let node_id = node_local_dataset.node_id;
    let Some(mut node_graph) = node_local_dataset
        .backref
        .downcast_mut::<NodeGraphLocalDataset>()
    else {
        return Update::DoNothing;
    };

    let node_type = match node_graph
        .node_graph
        .nodes
        .iter()
        .find(|i| i.node_id == node_id)
    {
        Some(s) => s.node.node_type,
        None => return Update::DoNothing,
    };

    let result = match node_graph.callbacks.on_node_field_edited.as_ref() {
        Some(OnNodeFieldEdited { refany, callback }) => callback.invoke(
            refany.clone(),
            info,
            node_id,
            field_idx,
            node_type,
            NodeTypeFieldValue::ColorInput(colorinputstate.color),
        ),
        None => Update::DoNothing,
    };

    result
}

extern "C" fn nodegraph_on_fileinput_button_clicked(
    mut refany: RefAny,
    info: CallbackInfo,
    file: FileInputState,
) -> Update {
    let Some(mut refany) = refany.downcast_mut::<NodeFieldLocalDataset>() else {
        return Update::DoNothing;
    };

    let field_idx = refany.field_idx;

    let Some(mut node_local_dataset) = refany.backref.downcast_mut::<NodeLocalDataset>() else {
        return Update::DoNothing;
    };

    let node_id = node_local_dataset.node_id;
    let Some(mut node_graph) = node_local_dataset
        .backref
        .downcast_mut::<NodeGraphLocalDataset>()
    else {
        return Update::DoNothing;
    };

    let node_type = match node_graph
        .node_graph
        .nodes
        .iter()
        .find(|i| i.node_id == node_id)
    {
        Some(s) => s.node.node_type,
        None => return Update::DoNothing,
    };

    // If a new file was selected, invoke callback
    let result = match node_graph.callbacks.on_node_field_edited.as_ref() {
        Some(OnNodeFieldEdited { refany, callback }) => callback.invoke(
            refany.clone(),
            info,
            node_id,
            field_idx,
            node_type,
            NodeTypeFieldValue::FileInput(file.path),
        ),
        None => return Update::DoNothing,
    };

    result
}

#[cfg(all(test, feature = "std"))]
#[allow(clippy::float_cmp, clippy::too_many_lines)]
mod autotest_generated {
    use std::{
        collections::{BTreeMap, HashMap},
        sync::{Arc, Mutex},
    };

    use azul_core::{
        dom::{DomId, DomNodeId},
        geom::{LogicalRect, OptionLogicalPosition},
        gl::OptionGlContextPtr,
        hit_test::ScrollPosition,
        resources::RendererResources,
        styled_dom::{NodeHierarchyItemId, StyledDom},
        window::{MonitorVec, RawWindowHandle},
    };
    use rust_fontconfig::FcFontCache;

    use super::{
        audit_a3_solver_tests::{graph_of, wire},
        *,
    };
    #[cfg(feature = "icu")]
    use crate::icu::IcuLocalizerHandle;
    use crate::{
        callbacks::{CallbackChange, CallbackInfoRefData, ExternalSystemCallbacks},
        solver3::{display_list::DisplayList, layout_tree::LayoutTree},
        window::{DomLayoutResult, LayoutWindow},
        window_state::FullWindowState,
    };

    // ------------------------------------------------------------------
    // Fixtures
    // ------------------------------------------------------------------

    /// Two node types that are deliberately *type-incompatible*: `TYPE_A` speaks
    /// `IO_INT` on both ends, `TYPE_B` speaks `IO_FLOAT`. Every "mime type mismatch"
    /// assertion below is A-to-B; every legal connection is A-to-A.
    const TYPE_A: NodeTypeId = NodeTypeId { inner: 1 };
    const TYPE_B: NodeTypeId = NodeTypeId { inner: 2 };
    /// A node type id that is *never* registered in `node_types`.
    const TYPE_UNREGISTERED: NodeTypeId = NodeTypeId { inner: 99 };

    const IO_INT: InputOutputTypeId = InputOutputTypeId { inner: 10 };
    const IO_FLOAT: InputOutputTypeId = InputOutputTypeId { inner: 20 };
    /// An I/O type id that has no entry in `input_output_types` (so no color).
    const IO_COLORLESS: InputOutputTypeId = InputOutputTypeId { inner: 77 };

    const N1: NodeGraphNodeId = NodeGraphNodeId { inner: 1 };
    const N2: NodeGraphNodeId = NodeGraphNodeId { inner: 2 };
    const N3: NodeGraphNodeId = NodeGraphNodeId { inner: 3 };
    const N4: NodeGraphNodeId = NodeGraphNodeId { inner: 4 };
    /// A node id that is never in the graph.
    const MISSING: NodeGraphNodeId = NodeGraphNodeId { inner: 999 };

    /// The four geometry constants `get_rect` is built from, restated here so that a
    /// silent change to any of them fails the geometry tests loudly instead of
    /// silently re-deriving the "expected" value from the same source.
    const EXPECT_NODE_WIDTH: f32 = 250.0;
    const EXPECT_V_OFFSET: f32 = 71.0;
    const EXPECT_PORT_PITCH: f32 = 25.0; // DIST_BETWEEN_NODES + CONNECTION_DOT_HEIGHT
    const EXPECT_DOT_HEIGHT: f32 = 15.0;

    fn io_types() -> InputOutputTypeIdInfoMapVec {
        vec![
            InputOutputTypeIdInfoMap {
                io_type_id: IO_INT,
                io_info: InputOutputInfo {
                    data_type: AzString::from_const_str("int"),
                    color: ColorU {
                        r: 1,
                        g: 2,
                        b: 3,
                        a: 255,
                    },
                },
            },
            InputOutputTypeIdInfoMap {
                io_type_id: IO_FLOAT,
                io_info: InputOutputInfo {
                    data_type: AzString::from_const_str("float"),
                    color: ColorU {
                        r: 4,
                        g: 5,
                        b: 6,
                        a: 255,
                    },
                },
            },
        ]
        .into()
    }

    fn node_types() -> NodeTypeIdInfoMapVec {
        vec![
            NodeTypeIdInfoMap {
                node_type_id: TYPE_A,
                node_type_info: NodeTypeInfo {
                    is_root: true,
                    node_type_name: AzString::from_const_str("A"),
                    inputs: vec![IO_INT].into(),
                    outputs: vec![IO_INT].into(),
                },
            },
            NodeTypeIdInfoMap {
                node_type_id: TYPE_B,
                node_type_info: NodeTypeInfo {
                    is_root: false,
                    node_type_name: AzString::from_const_str("B"),
                    inputs: vec![IO_FLOAT].into(),
                    outputs: vec![IO_FLOAT].into(),
                },
            },
        ]
        .into()
    }

    fn mk_node(node_type: NodeTypeId, x: f32, y: f32) -> NodeGraphNode {
        NodeGraphNode {
            node_type,
            position: NodeGraphNodePosition { x, y },
            fields: NodeTypeFieldVec::new(),
            connect_in: InputConnectionVec::new(),
            connect_out: OutputConnectionVec::new(),
        }
    }

    /// Four nodes: `N1`, `N3`, `N4` are `TYPE_A` (int), `N2` is `TYPE_B` (float).
    /// So `N1 -> N3`, `N1 -> N4` and `N3 -> N4` are legal connections and anything
    /// touching `N2` is a mime-type mismatch.
    fn graph() -> NodeGraph {
        NodeGraph {
            node_types: node_types(),
            input_output_types: io_types(),
            nodes: vec![
                NodeIdNodeMap {
                    node_id: N1,
                    node: mk_node(TYPE_A, 0.0, 0.0),
                },
                NodeIdNodeMap {
                    node_id: N2,
                    node: mk_node(TYPE_B, 400.0, 100.0),
                },
                NodeIdNodeMap {
                    node_id: N3,
                    node: mk_node(TYPE_A, 800.0, 50.0),
                },
                NodeIdNodeMap {
                    node_id: N4,
                    node: mk_node(TYPE_A, -100.0, 200.0),
                },
            ]
            .into(),
            ..NodeGraph::default()
        }
    }

    /// `(input_index, [(output_node_id, output_index)])` for every input port of `id`.
    fn inputs_of(g: &NodeGraph, id: NodeGraphNodeId) -> Vec<(usize, Vec<(u64, usize)>)> {
        g.nodes
            .iter()
            .find(|n| n.node_id == id)
            .map_or_else(Vec::new, |n| {
                n.node
                    .connect_in
                    .iter()
                    .map(|c| {
                        (
                            c.input_index,
                            c.connects_to
                                .iter()
                                .map(|o| (o.node_id.inner, o.output_index))
                                .collect(),
                        )
                    })
                    .collect()
            })
    }

    /// `(output_index, [(input_node_id, input_index)])` for every output port of `id`.
    fn outputs_of(g: &NodeGraph, id: NodeGraphNodeId) -> Vec<(usize, Vec<(u64, usize)>)> {
        g.nodes
            .iter()
            .find(|n| n.node_id == id)
            .map_or_else(Vec::new, |n| {
                n.node
                    .connect_out
                    .iter()
                    .map(|c| {
                        (
                            c.output_index,
                            c.connects_to
                                .iter()
                                .map(|i| (i.node_id.inner, i.input_index))
                                .collect(),
                        )
                    })
                    .collect()
            })
    }

    /// The full wiring of the graph, as a comparable value — the "encoding" that the
    /// connect/disconnect round-trip tests compare before and after.
    type Wiring = Vec<(
        u64,
        Vec<(usize, Vec<(u64, usize)>)>,
        Vec<(usize, Vec<(u64, usize)>)>,
    )>;
    fn wiring(g: &NodeGraph) -> Wiring {
        g.nodes
            .iter()
            .map(|n| {
                (
                    n.node_id.inner,
                    inputs_of(g, n.node_id),
                    outputs_of(g, n.node_id),
                )
            })
            .collect()
    }

    /// Pushes an output connection *without* going through `connect_input_output`, so
    /// that structurally-impossible graphs (dangling target, out-of-range port, port
    /// with no registered color) can be handed to the renderers.
    fn force_out_connection(
        mut g: NodeGraph,
        from: NodeGraphNodeId,
        out_idx: usize,
        to: NodeGraphNodeId,
        in_idx: usize,
    ) -> NodeGraph {
        if let Some(n) = g.nodes.as_mut().iter_mut().find(|n| n.node_id == from) {
            n.node.connect_out.push(OutputConnection {
                output_index: out_idx,
                connects_to: vec![InputNodeAndIndex {
                    node_id: to,
                    input_index: in_idx,
                }]
                .into(),
            });
        }
        g
    }

    fn count_nodes(dom: &Dom) -> usize {
        1 + dom.children.iter().map(count_nodes).sum::<usize>()
    }

    /// A `RefAny<NodeGraphLocalDataset>` wrapping a snapshot of `g` — the payload every
    /// node-graph callback expects to find at the end of its `backref` chain.
    fn graph_dataset(g: &NodeGraph) -> RefAny {
        graph_dataset_as(g, PanMode::Containers)
    }

    /// [`graph_dataset`] of a render that carries the graph's offset as `pan` says.
    fn graph_dataset_as(g: &NodeGraph, pan: PanMode) -> RefAny {
        RefAny::new(NodeGraphLocalDataset {
            node_graph: g.clone(),
            index: GraphIndex::of(g),
            last_input_or_output_clicked: None,
            active_node_being_dragged: None,
            marker_prefix: "azul-nodegraph-test".into(),
            callbacks: g.callbacks.clone(),
            culled: None,
            graph_dragged: false,
            pan,
            picked_port: None,
        })
    }

    /// Reads the graph back out of a `NodeGraphLocalDataset` handle.
    fn dataset_graph(handle: &RefAny) -> NodeGraph {
        let mut handle = handle.clone();
        let d = handle
            .downcast_ref::<NodeGraphLocalDataset>()
            .expect("not a NodeGraphLocalDataset");
        d.node_graph.clone()
    }

    /// `InputOrOutput` is not `PartialEq`, so flatten it into something that is.
    fn io_kind(io: InputOrOutput) -> (bool, usize) {
        match io {
            InputOrOutput::Input(i) => (true, i),
            InputOrOutput::Output(o) => (false, o),
        }
    }

    fn pending_click(handle: &RefAny) -> Option<(u64, (bool, usize))> {
        let mut handle = handle.clone();
        let d = handle
            .downcast_ref::<NodeGraphLocalDataset>()
            .expect("not a NodeGraphLocalDataset");
        d.last_input_or_output_clicked
            .map(|(id, io)| (id.inner, io_kind(io)))
    }

    // ------------------------------------------------------------------
    // Callback harness (mirrors the one in check_box.rs / color_input.rs)
    // ------------------------------------------------------------------

    /// A `DomNodeId` whose node component is `None` — "no concrete node was hit".
    fn hit_none() -> DomNodeId {
        DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::NONE,
        }
    }

    fn layout_result(styled_dom: StyledDom) -> DomLayoutResult {
        DomLayoutResult {
            styled_dom,
            layout_tree: LayoutTree {
                nodes: Vec::new(),
                warm: Vec::new(),
                cold: Vec::new(),
                root: 0,
                dom_to_layout: Default::default(),
                children_arena: Vec::new(),
                children_offsets: Vec::new(),
                subtree_needs_intrinsic: Vec::new(),
            }.into(),
            calculated_positions: Vec::new(),
            viewport: LogicalRect::zero(),
            display_list: Arc::new(DisplayList::default()),
            scroll_ids: HashMap::new(),
            scroll_id_to_node_id: HashMap::new(),
        }
    }

    /// Runs `f` with a `CallbackInfo` whose window holds `styled_dom` as the root DOM.
    /// `previous_window_state` is deliberately `None`, which is what makes
    /// `get_previous_mouse_state()` return `None` in the drag tests.
    fn with_info<R>(
        styled_dom: StyledDom,
        hit: DomNodeId,
        f: impl FnOnce(&mut CallbackInfo) -> R,
    ) -> (R, Vec<CallbackChange>) {
        with_info_between(styled_dom, hit, None, FullWindowState::default(), f)
    }

    /// As [`with_info`], between two window states: the previous one (the mouse
    /// before the event; `None` for the very first event) and the current one.
    fn with_info_between<R>(
        styled_dom: StyledDom,
        hit: DomNodeId,
        previous_window_state: Option<FullWindowState>,
        current_window_state: FullWindowState,
        f: impl FnOnce(&mut CallbackInfo) -> R,
    ) -> (R, Vec<CallbackChange>) {
        let mut layout_window =
            LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        layout_window
            .layout_results
            .insert(DomId::ROOT_ID, layout_result(styled_dom));

        let renderer_resources = RendererResources::default();
        let gl_context = OptionGlContextPtr::None;
        let scroll_states: BTreeMap<DomId, BTreeMap<NodeHierarchyItemId, ScrollPosition>> =
            BTreeMap::new();
        let window_handle = RawWindowHandle::Unsupported;
        let system_callbacks = ExternalSystemCallbacks::rust_internal();

        let ref_data = CallbackInfoRefData {
            layout_window: &layout_window,
            renderer_resources: &renderer_resources,
            previous_window_state: &previous_window_state,
            current_window_state: &current_window_state,
            gl_context: &gl_context,
            current_scroll_manager: &scroll_states,
            current_window_handle: &window_handle,
            system_callbacks: &system_callbacks,
            system_style: Arc::new(system::SystemStyle::default()),
            monitors: Arc::new(Mutex::new(MonitorVec::from_const_slice(&[]))),
            #[cfg(feature = "icu")]
            icu_localizer: IcuLocalizerHandle::default(),
            ctx: core::cell::RefCell::new(OptionRefAny::None),
        };

        let changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));

        let mut info = CallbackInfo::new(
            &ref_data,
            &changes,
            hit,
            OptionLogicalPosition::None,
            OptionLogicalPosition::None,
        );

        let r = f(&mut info);
        let pushed = info.take_changes();
        (r, pushed)
    }

    /// Shorthand for "deliver one event to `cb` with an otherwise-empty window".
    fn fire(cb: impl FnOnce(CallbackInfo) -> Update) -> Update {
        with_info(StyledDom::default(), hit_none(), |info| cb(*info)).0
    }

    // ------------------------------------------------------------------
    // User-callback recorder
    // ------------------------------------------------------------------

    /// Everything the widget's user-facing callbacks were handed, in call order.
    #[derive(Debug, Default)]
    struct Log {
        removed: Vec<u64>,
        added: Vec<(u64, u64, f32, f32)>,
        connected: Vec<(u64, usize, u64, usize)>,
        input_disconnected: Vec<(u64, usize)>,
        output_disconnected: Vec<(u64, usize)>,
        /// `(node_id, field_idx, node_type)` of every `on_node_field_edited` call.
        edited: Vec<(u64, usize, u64)>,
        text_values: Vec<String>,
        number_values: Vec<f32>,
        bool_values: Vec<bool>,
        color_values: Vec<(u8, u8, u8, u8)>,
        file_values: Vec<Option<String>>,
    }

    fn log_of(handle: &RefAny, f: impl FnOnce(&Log)) {
        let mut handle = handle.clone();
        let l = handle.downcast_ref::<Log>().expect("not a Log");
        f(&l);
    }

    extern "C" fn rec_removed(
        mut refany: RefAny,
        _info: CallbackInfo,
        node_id: NodeGraphNodeId,
    ) -> Update {
        if let Some(mut l) = refany.downcast_mut::<Log>() {
            l.removed.push(node_id.inner);
        }
        Update::RefreshDom
    }

    extern "C" fn rec_added(
        mut refany: RefAny,
        _info: CallbackInfo,
        new_node_type: NodeTypeId,
        new_node_id: NodeGraphNodeId,
        new_node_position: NodeGraphNodePosition,
    ) -> Update {
        if let Some(mut l) = refany.downcast_mut::<Log>() {
            l.added.push((
                new_node_type.inner,
                new_node_id.inner,
                new_node_position.x,
                new_node_position.y,
            ));
        }
        Update::RefreshDomAllWindows
    }

    extern "C" fn rec_connected(
        mut refany: RefAny,
        _info: CallbackInfo,
        input: NodeGraphNodeId,
        input_index: usize,
        output: NodeGraphNodeId,
        output_index: usize,
    ) -> Update {
        if let Some(mut l) = refany.downcast_mut::<Log>() {
            l.connected
                .push((input.inner, input_index, output.inner, output_index));
        }
        Update::RefreshDom
    }

    extern "C" fn rec_input_disconnected(
        mut refany: RefAny,
        _info: CallbackInfo,
        input: NodeGraphNodeId,
        input_index: usize,
    ) -> Update {
        if let Some(mut l) = refany.downcast_mut::<Log>() {
            l.input_disconnected.push((input.inner, input_index));
        }
        Update::RefreshDom
    }

    extern "C" fn rec_output_disconnected(
        mut refany: RefAny,
        _info: CallbackInfo,
        output: NodeGraphNodeId,
        output_index: usize,
    ) -> Update {
        if let Some(mut l) = refany.downcast_mut::<Log>() {
            l.output_disconnected.push((output.inner, output_index));
        }
        Update::RefreshDomAllWindows
    }

    extern "C" fn rec_field_edited(
        mut refany: RefAny,
        _info: CallbackInfo,
        node_id: NodeGraphNodeId,
        field_id: usize,
        node_type: NodeTypeId,
        new_value: NodeTypeFieldValue,
    ) -> Update {
        if let Some(mut l) = refany.downcast_mut::<Log>() {
            l.edited.push((node_id.inner, field_id, node_type.inner));
            match new_value {
                NodeTypeFieldValue::TextInput(s) => l.text_values.push(s.as_str().to_string()),
                NodeTypeFieldValue::NumberInput(n) => l.number_values.push(n),
                NodeTypeFieldValue::CheckBox(b) => l.bool_values.push(b),
                NodeTypeFieldValue::ColorInput(c) => l.color_values.push((c.r, c.g, c.b, c.a)),
                NodeTypeFieldValue::FileInput(p) => l
                    .file_values
                    .push(p.as_ref().map(|s| s.as_str().to_string())),
            }
        }
        Update::RefreshDom
    }

    /// A graph whose callbacks all funnel into one freshly-created `Log`.
    fn graph_with_log() -> (NodeGraph, RefAny) {
        let log = RefAny::new(Log::default());
        let mut g = graph();
        g.callbacks = NodeGraphCallbacks {
            on_node_removed: OptionOnNodeRemoved::Some(OnNodeRemoved {
                refany: log.clone(),
                callback: OnNodeRemovedCallback {
                    cb: rec_removed,
                    ctx: OptionRefAny::None,
                },
            }),
            on_node_added: OptionOnNodeAdded::Some(OnNodeAdded {
                refany: log.clone(),
                callback: OnNodeAddedCallback {
                    cb: rec_added,
                    ctx: OptionRefAny::None,
                },
            }),
            on_node_connected: OptionOnNodeConnected::Some(OnNodeConnected {
                refany: log.clone(),
                callback: OnNodeConnectedCallback {
                    cb: rec_connected,
                    ctx: OptionRefAny::None,
                },
            }),
            on_node_input_disconnected: OptionOnNodeInputDisconnected::Some(
                OnNodeInputDisconnected {
                    refany: log.clone(),
                    callback: OnNodeInputDisconnectedCallback {
                        cb: rec_input_disconnected,
                        ctx: OptionRefAny::None,
                    },
                },
            ),
            on_node_output_disconnected: OptionOnNodeOutputDisconnected::Some(
                OnNodeOutputDisconnected {
                    refany: log.clone(),
                    callback: OnNodeOutputDisconnectedCallback {
                        cb: rec_output_disconnected,
                        ctx: OptionRefAny::None,
                    },
                },
            ),
            on_node_field_edited: OptionOnNodeFieldEdited::Some(OnNodeFieldEdited {
                refany: log.clone(),
                callback: OnNodeFieldEditedCallback {
                    cb: rec_field_edited,
                    ctx: OptionRefAny::None,
                },
            }),
            ..NodeGraphCallbacks::default()
        };
        (g, log)
    }

    // ==================================================================
    // 1. NodeGraph::generate_unique_node_id
    // ==================================================================

    #[test]
    fn generate_unique_node_id_on_an_empty_graph_is_one_not_zero() {
        // `0` is a perfectly valid node id, so the generator must not hand it out for
        // the first node either — `max().unwrap_or(0) + 1`.
        assert_eq!(NodeGraph::default().generate_unique_node_id().inner, 1);
    }

    #[test]
    fn generate_unique_node_id_returns_max_plus_one_and_ignores_gaps_and_order() {
        // Ids are deliberately unsorted and non-contiguous: the generator must take the
        // maximum, not the last element and not the length.
        let g = NodeGraph {
            nodes: vec![
                NodeIdNodeMap {
                    node_id: NodeGraphNodeId { inner: 7 },
                    node: mk_node(TYPE_A, 0.0, 0.0),
                },
                NodeIdNodeMap {
                    node_id: NodeGraphNodeId { inner: 0 },
                    node: mk_node(TYPE_A, 0.0, 0.0),
                },
                NodeIdNodeMap {
                    node_id: NodeGraphNodeId { inner: 3 },
                    node: mk_node(TYPE_A, 0.0, 0.0),
                },
            ]
            .into(),
            ..Default::default()
        };
        assert_eq!(g.generate_unique_node_id().inner, 8);
    }

    #[test]
    fn generate_unique_node_id_tolerates_duplicate_ids_in_the_graph() {
        let g = NodeGraph {
            nodes: vec![
                NodeIdNodeMap {
                    node_id: N2,
                    node: mk_node(TYPE_A, 0.0, 0.0),
                },
                NodeIdNodeMap {
                    node_id: N2,
                    node: mk_node(TYPE_A, 0.0, 0.0),
                },
            ]
            .into(),
            ..Default::default()
        };
        assert_eq!(g.generate_unique_node_id().inner, 3);
    }

    #[test]
    fn generate_unique_node_id_saturates_instead_of_overflowing_at_u64_max() {
        // `saturating_add(1)` means the id at the top of the range is NOT unique: it
        // collides with the existing node. That is a real (if unreachable in practice)
        // limitation — what matters here is that it saturates rather than wrapping to
        // 0 or panicking in a debug build.
        let mut g = NodeGraph {
            nodes: vec![NodeIdNodeMap {
                node_id: NodeGraphNodeId { inner: u64::MAX },
                node: mk_node(TYPE_A, 0.0, 0.0),
            }]
            .into(),
            ..Default::default()
        };
        let id = g.generate_unique_node_id();
        assert_eq!(id.inner, u64::MAX);
        assert!(
            g.nodes.iter().any(|n| n.node_id == id),
            "at u64::MAX the generated id collides — documented saturation, not wraparound",
        );

        // ...and one below the top still behaves normally.
        g.nodes = vec![NodeIdNodeMap {
            node_id: NodeGraphNodeId {
                inner: u64::MAX - 1,
            },
            node: mk_node(TYPE_A, 0.0, 0.0),
        }]
        .into();
        assert_eq!(g.generate_unique_node_id().inner, u64::MAX);
    }

    #[test]
    fn generate_unique_node_id_is_pure_and_repeats_until_the_node_is_inserted() {
        let g = graph();
        let first = g.generate_unique_node_id();
        assert_eq!(first, g.generate_unique_node_id());
        assert_eq!(first.inner, 5); // max(1,2,3,4) + 1
    }

    // ==================================================================
    // 2. NodeGraphError: Display / Debug
    // ==================================================================

    const ALL_ERRORS: [NodeGraphError; 4] = [
        NodeGraphError::NodeMimeTypeMismatch,
        NodeGraphError::NodeInvalidIndex,
        NodeGraphError::NodeInvalidNode,
        NodeGraphError::NoRootNode,
    ];

    #[test]
    fn node_graph_error_display_is_non_empty_ascii_and_single_line() {
        for e in ALL_ERRORS {
            let s = format!("{e}");
            assert!(!s.is_empty(), "{e:?} formatted to the empty string");
            assert!(!s.contains('\n'), "{e:?} formatted to a multi-line string");
            assert!(s.is_ascii(), "{e:?} formatted to non-ascii: {s}");
        }
    }

    #[test]
    fn node_graph_error_display_distinguishes_every_variant() {
        // A copy-pasted match arm that returns the same message for two variants would
        // make the error useless in a log; this is the assertion that catches it.
        let mut seen: Vec<String> = ALL_ERRORS.iter().map(|e| format!("{e}")).collect();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), ALL_ERRORS.len());
    }

    #[test]
    fn node_graph_error_display_survives_width_precision_and_fill_specifiers() {
        // `write!` inside a Display impl ignores the outer format spec, but the spec
        // must not make the impl panic or truncate to nothing.
        for e in ALL_ERRORS {
            assert!(!format!("{e:>80}").is_empty());
            assert!(!format!("{e:*^3}").is_empty());
            assert!(!format!("{e:.1}").is_empty());
            assert!(!format!("{e:?}").is_empty());
        }
    }

    #[test]
    fn node_graph_error_debug_and_display_are_both_usable_and_differ_in_style() {
        // Debug is the derived variant name; Display is prose. They should not be the
        // same string, otherwise one of the two impls is missing.
        for e in ALL_ERRORS {
            assert_ne!(format!("{e:?}"), format!("{e}"));
        }
    }

    // ==================================================================
    // 3. NodeGraph::swap_with_default
    // ==================================================================

    /// Everything about a `NodeGraph` that is cheaply comparable.
    fn summary(g: &NodeGraph) -> (usize, usize, usize, bool, f32, f32, f32, String) {
        (
            g.node_types.len(),
            g.input_output_types.len(),
            g.nodes.len(),
            g.allow_multiple_root_nodes,
            g.offset.x,
            g.offset.y,
            g.scale_factor,
            g.add_node_str.as_str().to_string(),
        )
    }

    fn distinctive() -> NodeGraph {
        NodeGraph {
            allow_multiple_root_nodes: true,
            offset: LogicalPosition { x: -3.5, y: 12.25 },
            scale_factor: 2.5,
            add_node_str: AzString::from_const_str("Ajouter un nœud"),
            ..graph()
        }
    }

    #[test]
    fn swap_with_default_hands_back_the_old_value_and_leaves_a_default_behind() {
        let mut g = distinctive();
        let expected = summary(&g);

        let taken = g.swap_with_default();

        assert_eq!(summary(&taken), expected);
        assert_eq!(summary(&g), summary(&NodeGraph::default()));
    }

    #[test]
    fn swap_with_default_round_trips_a_graph_through_two_owners() {
        // encode == decode: moving a graph out and back must not lose a single field.
        let mut a = distinctive();
        let expected = summary(&a);

        let mut b = a.swap_with_default(); // a := default, b := original
        let c = b.swap_with_default(); // b := default, c := original again

        assert_eq!(summary(&c), expected);
        assert_eq!(summary(&b), summary(&NodeGraph::default()));
        assert_eq!(summary(&a), summary(&NodeGraph::default()));
    }

    #[test]
    fn swap_with_default_on_an_already_default_graph_is_a_no_op() {
        let mut g = NodeGraph::default();
        let taken = g.swap_with_default();
        assert_eq!(summary(&taken), summary(&NodeGraph::default()));
        assert_eq!(summary(&g), summary(&NodeGraph::default()));
    }

    #[test]
    fn swap_with_default_preserves_non_finite_offsets_and_scale_verbatim() {
        // The swap is a `mem::swap`, so NaN/inf must survive bit-for-bit rather than
        // being normalised away.
        let mut g = NodeGraph {
            offset: LogicalPosition {
                x: f32::INFINITY,
                y: f32::NEG_INFINITY,
            },
            scale_factor: f32::NAN,
            ..NodeGraph::default()
        };
        let taken = g.swap_with_default();
        assert!(taken.offset.x.is_infinite() && taken.offset.x.is_sign_positive());
        assert!(taken.offset.y.is_infinite() && taken.offset.y.is_sign_negative());
        assert!(taken.scale_factor.is_nan());
        assert_eq!(g.scale_factor, 1.0);
    }

    #[test]
    fn swap_with_default_moves_the_connections_not_just_the_node_list() {
        let mut g = graph();
        g.connect_input_output(N3, 0, N1, 0)
            .expect("legal A->A wire");
        let before = wiring(&g);

        let taken = g.swap_with_default();

        assert_eq!(wiring(&taken), before);
        assert!(g.nodes.is_empty());
    }

    // ==================================================================
    // 4. NodeGraph::verify_nodetype_match
    // ==================================================================

    #[test]
    fn verify_nodetype_match_accepts_matching_types_at_index_zero() {
        let g = graph();
        assert_eq!(g.verify_nodetype_match(N1, 0, N3, 0), Ok(()));
    }

    #[test]
    fn verify_nodetype_match_rejects_a_type_mismatch() {
        let g = graph();
        // N1 emits `int`, N2 consumes `float`.
        assert_eq!(
            g.verify_nodetype_match(N1, 0, N2, 0),
            Err(NodeGraphError::NodeMimeTypeMismatch)
        );
    }

    #[test]
    fn verify_nodetype_match_reports_a_missing_node_on_either_side() {
        let g = graph();
        assert_eq!(
            g.verify_nodetype_match(MISSING, 0, N3, 0),
            Err(NodeGraphError::NodeInvalidNode)
        );
        assert_eq!(
            g.verify_nodetype_match(N1, 0, MISSING, 0),
            Err(NodeGraphError::NodeInvalidNode)
        );
    }

    #[test]
    fn verify_nodetype_match_reports_a_node_whose_type_is_not_registered() {
        let mut g = graph();
        g.nodes.push(NodeIdNodeMap {
            node_id: NodeGraphNodeId { inner: 50 },
            node: mk_node(TYPE_UNREGISTERED, 0.0, 0.0),
        });
        assert_eq!(
            g.verify_nodetype_match(NodeGraphNodeId { inner: 50 }, 0, N3, 0),
            Err(NodeGraphError::NodeInvalidNode)
        );
        assert_eq!(
            g.verify_nodetype_match(N1, 0, NodeGraphNodeId { inner: 50 }, 0),
            Err(NodeGraphError::NodeInvalidNode)
        );
    }

    #[test]
    fn verify_nodetype_match_rejects_out_of_range_port_indices() {
        let g = graph();
        // Both node types declare exactly one input and one output, so index 1 is the
        // first out-of-range index.
        assert_eq!(
            g.verify_nodetype_match(N1, 1, N3, 0),
            Err(NodeGraphError::NodeInvalidIndex)
        );
        assert_eq!(
            g.verify_nodetype_match(N1, 0, N3, 1),
            Err(NodeGraphError::NodeInvalidIndex)
        );
    }

    #[test]
    fn verify_nodetype_match_does_not_panic_at_usize_max_indices() {
        // `Vec::get(usize::MAX)` must be the thing that fails, not an unchecked index.
        let g = graph();
        assert_eq!(
            g.verify_nodetype_match(N1, usize::MAX, N3, 0),
            Err(NodeGraphError::NodeInvalidIndex)
        );
        assert_eq!(
            g.verify_nodetype_match(N1, 0, N3, usize::MAX),
            Err(NodeGraphError::NodeInvalidIndex)
        );
        assert_eq!(
            g.verify_nodetype_match(N1, usize::MAX, N3, usize::MAX),
            Err(NodeGraphError::NodeInvalidIndex)
        );
    }

    #[test]
    fn verify_nodetype_match_checks_nodes_before_indices() {
        // Ordering matters for the error a user sees: a missing node is reported even
        // when the index is also nonsense.
        let g = graph();
        assert_eq!(
            g.verify_nodetype_match(MISSING, usize::MAX, N3, usize::MAX),
            Err(NodeGraphError::NodeInvalidNode)
        );
    }

    #[test]
    fn verify_nodetype_match_allows_a_node_to_be_wired_to_itself() {
        // Documented behaviour: there is no self-loop / cycle check at this layer.
        let g = graph();
        assert_eq!(g.verify_nodetype_match(N1, 0, N1, 0), Ok(()));
    }

    #[test]
    fn verify_nodetype_match_does_not_mutate_the_graph() {
        let g = graph();
        let before = wiring(&g);
        let _ = g.verify_nodetype_match(N1, 0, N3, 0);
        let _ = g.verify_nodetype_match(MISSING, usize::MAX, N2, 9);
        assert_eq!(wiring(&g), before);
    }

    // ==================================================================
    // 5. NodeGraph::connect_input_output
    // ==================================================================

    #[test]
    fn connect_input_output_wires_both_directions_at_index_zero() {
        let mut g = graph();
        assert_eq!(g.connect_input_output(N3, 0, N1, 0), Ok(()));

        assert_eq!(inputs_of(&g, N3), vec![(0, vec![(N1.inner, 0)])]);
        assert_eq!(outputs_of(&g, N1), vec![(0, vec![(N3.inner, 0)])]);
        // ...and nothing else moved.
        assert!(outputs_of(&g, N3).is_empty());
        assert!(inputs_of(&g, N1).is_empty());
    }

    #[test]
    fn connect_input_output_rejects_a_mime_type_mismatch_without_mutating() {
        let mut g = graph();
        let before = wiring(&g);
        assert_eq!(
            g.connect_input_output(N2, 0, N1, 0),
            Err(NodeGraphError::NodeMimeTypeMismatch)
        );
        assert_eq!(wiring(&g), before, "a rejected connect must be atomic");
    }

    #[test]
    fn connect_input_output_rejects_missing_nodes_without_mutating() {
        for (input, output) in [(MISSING, N1), (N3, MISSING), (MISSING, MISSING)] {
            let mut g = graph();
            let before = wiring(&g);
            assert_eq!(
                g.connect_input_output(input, 0, output, 0),
                Err(NodeGraphError::NodeInvalidNode)
            );
            assert_eq!(wiring(&g), before);
        }
    }

    #[test]
    fn connect_input_output_rejects_out_of_range_and_usize_max_indices() {
        for (in_idx, out_idx) in [
            (1_usize, 0_usize),
            (0, 1),
            (usize::MAX, 0),
            (0, usize::MAX),
            (usize::MAX, usize::MAX),
        ] {
            let mut g = graph();
            let before = wiring(&g);
            assert_eq!(
                g.connect_input_output(N3, in_idx, N1, out_idx),
                Err(NodeGraphError::NodeInvalidIndex),
                "in={in_idx} out={out_idx}",
            );
            assert_eq!(wiring(&g), before);
        }
    }

    #[test]
    fn connect_input_output_appends_to_an_existing_port_rather_than_replacing_it() {
        // Two different sources feeding the same input port must both be recorded.
        let mut g = graph();
        g.connect_input_output(N4, 0, N1, 0).expect("N1 -> N4");
        g.connect_input_output(N4, 0, N3, 0).expect("N3 -> N4");

        assert_eq!(
            inputs_of(&g, N4),
            vec![(0, vec![(N1.inner, 0), (N3.inner, 0)])],
            "the second wire must not overwrite the first",
        );
        assert_eq!(outputs_of(&g, N1), vec![(0, vec![(N4.inner, 0)])]);
        assert_eq!(outputs_of(&g, N3), vec![(0, vec![(N4.inner, 0)])]);
    }

    #[test]
    fn connect_input_output_records_a_duplicate_wire_twice() {
        // Documented behaviour: there is no de-duplication, so connecting the same two
        // ports twice yields two identical entries on both sides.
        let mut g = graph();
        g.connect_input_output(N3, 0, N1, 0).expect("first");
        g.connect_input_output(N3, 0, N1, 0).expect("second");

        assert_eq!(
            inputs_of(&g, N3),
            vec![(0, vec![(N1.inner, 0), (N1.inner, 0)])]
        );
        assert_eq!(
            outputs_of(&g, N1),
            vec![(0, vec![(N3.inner, 0), (N3.inner, 0)])]
        );
    }

    #[test]
    fn connect_input_output_permits_a_self_loop() {
        // No cycle detection at this layer — the node ends up wired to itself.
        let mut g = graph();
        assert_eq!(g.connect_input_output(N1, 0, N1, 0), Ok(()));
        assert_eq!(inputs_of(&g, N1), vec![(0, vec![(N1.inner, 0)])]);
        assert_eq!(outputs_of(&g, N1), vec![(0, vec![(N1.inner, 0)])]);
    }

    // ==================================================================
    // 6. NodeGraph::disconnect_input
    // ==================================================================

    #[test]
    fn disconnect_input_round_trips_a_single_connection() {
        // encode == decode: connect then disconnect restores the exact wiring.
        let mut g = graph();
        let before = wiring(&g);

        g.connect_input_output(N3, 0, N1, 0).expect("connect");
        assert_ne!(wiring(&g), before);

        assert_eq!(g.disconnect_input(N3, 0), Ok(()));
        assert_eq!(wiring(&g), before);
    }

    #[test]
    fn disconnect_input_reports_a_missing_node() {
        let mut g = graph();
        assert_eq!(
            g.disconnect_input(MISSING, 0),
            Err(NodeGraphError::NodeInvalidNode)
        );
    }

    #[test]
    fn disconnect_input_on_an_unconnected_port_is_ok_and_changes_nothing() {
        let mut g = graph();
        let before = wiring(&g);
        assert_eq!(g.disconnect_input(N3, 0), Ok(()));
        assert_eq!(wiring(&g), before);
    }

    #[test]
    fn disconnect_input_at_usize_max_is_ok_rather_than_invalid_index() {
        // Documented behaviour: an index that is not present short-circuits to `Ok(())`
        // *before* any range validation, so even `usize::MAX` is accepted silently.
        let mut g = graph();
        let before = wiring(&g);
        assert_eq!(g.disconnect_input(N3, usize::MAX), Ok(()));
        assert_eq!(wiring(&g), before);
    }

    #[test]
    fn disconnect_input_clears_every_source_feeding_that_port() {
        let mut g = graph();
        let before = wiring(&g);
        g.connect_input_output(N4, 0, N1, 0).expect("N1 -> N4");
        g.connect_input_output(N4, 0, N3, 0).expect("N3 -> N4");

        assert_eq!(g.disconnect_input(N4, 0), Ok(()));
        assert_eq!(
            wiring(&g),
            before,
            "both upstream ports must be released, not just the first",
        );
    }

    #[test]
    fn disconnect_input_orphans_a_sibling_sharing_the_same_output_port() {
        // BUG (characterised, not endorsed): `disconnect_input` removes the *whole*
        // `OutputConnection` entry of the upstream port instead of removing just the
        // one `InputNodeAndIndex` that pointed back. When two inputs are fed by the
        // same output, disconnecting one of them silently drops the other's
        // forward edge while leaving its backward edge in place — the two halves of
        // the graph disagree afterwards.
        let mut g = graph();
        g.connect_input_output(N3, 0, N1, 0).expect("N1 -> N3");
        g.connect_input_output(N4, 0, N1, 0).expect("N1 -> N4");
        assert_eq!(
            outputs_of(&g, N1),
            vec![(0, vec![(N3.inner, 0), (N4.inner, 0)])]
        );

        assert_eq!(g.disconnect_input(N3, 0), Ok(()));

        assert!(inputs_of(&g, N3).is_empty(), "the requested edge is gone");
        assert_eq!(
            inputs_of(&g, N4),
            vec![(0, vec![(N1.inner, 0)])],
            "N4 still believes it is connected to N1",
        );
        assert!(
            outputs_of(&g, N1).is_empty(),
            "...but N1 no longer lists N4 — the collateral damage this test pins down",
        );
    }

    // ==================================================================
    // 7. NodeGraph::disconnect_output
    // ==================================================================

    #[test]
    fn disconnect_output_round_trips_a_single_connection() {
        let mut g = graph();
        let before = wiring(&g);

        g.connect_input_output(N3, 0, N1, 0).expect("connect");
        assert_eq!(g.disconnect_output(N1, 0), Ok(()));

        assert_eq!(wiring(&g), before);
    }

    #[test]
    fn disconnect_output_reports_a_missing_node() {
        let mut g = graph();
        assert_eq!(
            g.disconnect_output(MISSING, 0),
            Err(NodeGraphError::NodeInvalidNode)
        );
    }

    #[test]
    fn disconnect_output_on_an_unconnected_port_is_ok_and_changes_nothing() {
        let mut g = graph();
        let before = wiring(&g);
        assert_eq!(g.disconnect_output(N1, 0), Ok(()));
        assert_eq!(wiring(&g), before);
    }

    #[test]
    fn disconnect_output_at_usize_max_is_ok_rather_than_invalid_index() {
        let mut g = graph();
        let before = wiring(&g);
        assert_eq!(g.disconnect_output(N1, usize::MAX), Ok(()));
        assert_eq!(wiring(&g), before);
    }

    #[test]
    fn disconnect_output_releases_every_downstream_input_it_fed() {
        // The mirror image of `disconnect_input_orphans_a_sibling...`: here the fan-out
        // case *is* handled correctly, because the loop walks the cloned target list.
        let mut g = graph();
        let before = wiring(&g);
        g.connect_input_output(N3, 0, N1, 0).expect("N1 -> N3");
        g.connect_input_output(N4, 0, N1, 0).expect("N1 -> N4");

        assert_eq!(g.disconnect_output(N1, 0), Ok(()));
        assert_eq!(wiring(&g), before, "no dangling back-reference may survive");
    }

    #[test]
    fn disconnect_output_of_a_self_loop_leaves_no_residue() {
        let mut g = graph();
        let before = wiring(&g);
        g.connect_input_output(N1, 0, N1, 0).expect("self loop");
        assert_eq!(g.disconnect_output(N1, 0), Ok(()));
        assert_eq!(wiring(&g), before);
    }

    // ==================================================================
    // 8. get_rect
    // ==================================================================

    fn connection(
        out: NodeGraphNodeId,
        out_idx: usize,
        inn: NodeGraphNodeId,
        in_idx: usize,
    ) -> ConnectionLocalDataset {
        ConnectionLocalDataset {
            out_node_id: out,
            out_idx,
            in_node_id: inn,
            in_idx,
            // Deliberately wrong: `get_rect` must recompute both flags from geometry.
            swap_vert: true,
            swap_horz: true,
            color: ColorU {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            },
        }
    }

    #[test]
    fn get_rect_returns_none_for_a_dangling_endpoint() {
        let g = graph();
        assert!(get_rect(&g, connection(MISSING, 0, N3, 0)).is_none());
        assert!(get_rect(&g, connection(N1, 0, MISSING, 0)).is_none());
        assert!(get_rect(&g, connection(MISSING, 0, MISSING, 0)).is_none());
    }

    #[test]
    fn get_rect_computes_the_bounding_box_of_the_two_ports() {
        // N1 sits at (0, 0), N3 at (800, 50); both use port 0.
        let g = graph();
        let (rect, swap_vert, swap_horz) =
            get_rect(&g, connection(N1, 0, N3, 0)).expect("both nodes exist");

        let x_out = 0.0 + EXPECT_NODE_WIDTH;
        let y_out = 0.0 + EXPECT_V_OFFSET;
        let x_in = 800.0;
        let y_in = 50.0 + EXPECT_V_OFFSET;

        assert_eq!(rect.origin.x, x_out.min(x_in));
        assert_eq!(rect.origin.y, y_out.min(y_in));
        assert_eq!(rect.size.width, (x_in - x_out).abs());
        assert_eq!(rect.size.height, (y_in - y_out).abs() + EXPECT_DOT_HEIGHT);
        assert!(swap_vert, "the input port sits below the output port");
        assert!(!swap_horz, "the input node is to the right of the output");
    }

    #[test]
    fn get_rect_recomputes_the_swap_flags_and_ignores_the_ones_it_was_handed() {
        // The fixture passes `swap_vert: true, swap_horz: true` every time; here both
        // must come back `false`, proving the incoming values are not echoed.
        let g = graph();
        // N3 (800, 50) -> N1 (0, 0): input is left of, and above, the output.
        let (_, swap_vert, swap_horz) = get_rect(&g, connection(N3, 0, N1, 0)).expect("exists");
        assert!(!swap_vert);
        assert!(swap_horz);
    }

    #[test]
    fn get_rect_height_is_never_below_the_connection_dot() {
        // Two nodes at the same height give a zero-height span; the dot height is the
        // floor that keeps the rect drawable.
        let mut g = graph();
        g.nodes.as_mut()[2].node.position = NodeGraphNodePosition { x: 800.0, y: 0.0 };
        let (rect, _, _) = get_rect(&g, connection(N1, 0, N3, 0)).expect("exists");
        assert_eq!(rect.size.height, EXPECT_DOT_HEIGHT);
    }

    #[test]
    fn get_rect_port_index_shifts_the_endpoint_by_a_fixed_pitch() {
        // N1's output port (y = 71) is the topmost point of the rect; moving N3's input
        // down by three port pitches must therefore grow the height by exactly three
        // pitches and leave the origin where it was.
        let g = graph();
        let (base, _, _) = get_rect(&g, connection(N1, 0, N3, 0)).expect("exists");
        let (shifted, _, _) = get_rect(&g, connection(N1, 0, N3, 3)).expect("exists");

        assert_eq!(shifted.origin.y, base.origin.y);
        assert_eq!(
            shifted.size.height - base.size.height,
            3.0 * EXPECT_PORT_PITCH,
        );
    }

    #[test]
    fn get_rect_stays_finite_at_usize_max_port_indices() {
        // `usize::MAX as f32` is ~1.8e19 — large, but multiplying by the 25px pitch
        // still lands well inside f32 range, so nothing may become inf or NaN.
        let g = graph();
        let (rect, _, _) =
            get_rect(&g, connection(N1, usize::MAX, N3, usize::MAX)).expect("both nodes exist");
        assert!(rect.origin.y.is_finite(), "y = {}", rect.origin.y);
        assert!(rect.size.height.is_finite(), "h = {}", rect.size.height);
        assert!(rect.size.width.is_finite());
        assert!(rect.size.height >= EXPECT_DOT_HEIGHT);
    }

    #[test]
    fn get_rect_with_a_nan_position_yields_nan_extent_but_a_finite_origin() {
        // `f32::min` returns the non-NaN operand, so the origin survives even though
        // the extent does not. Neither may panic.
        let mut g = graph();
        g.nodes.as_mut()[2].node.position = NodeGraphNodePosition {
            x: f32::NAN,
            y: f32::NAN,
        };
        let (rect, swap_vert, swap_horz) = get_rect(&g, connection(N1, 0, N3, 0)).expect("exists");

        assert!(rect.size.width.is_nan());
        assert!(rect.size.height.is_nan());
        assert_eq!(rect.origin.x, EXPECT_NODE_WIDTH);
        assert_eq!(rect.origin.y, EXPECT_V_OFFSET);
        // NaN compares false against everything, so both flags fall to `false`.
        assert!(!swap_vert);
        assert!(!swap_horz);
    }

    #[test]
    fn get_rect_with_infinite_positions_does_not_panic() {
        let mut g = graph();
        g.nodes.as_mut()[2].node.position = NodeGraphNodePosition {
            x: f32::INFINITY,
            y: f32::NEG_INFINITY,
        };
        let (rect, swap_vert, swap_horz) = get_rect(&g, connection(N1, 0, N3, 0)).expect("exists");
        assert!(rect.size.width.is_infinite());
        assert!(rect.size.height.is_infinite());
        assert!(!swap_vert, "-inf is not above the output port");
        assert!(!swap_horz, "+inf is not left of the output port");

        // Both endpoints infinite in the same direction => inf - inf => NaN extent.
        g.nodes.as_mut()[0].node.position = NodeGraphNodePosition {
            x: f32::INFINITY,
            y: f32::NEG_INFINITY,
        };
        let (rect, _, _) = get_rect(&g, connection(N1, 0, N3, 0)).expect("exists");
        assert!(rect.size.width.is_nan());
    }

    #[test]
    fn get_rect_is_a_pure_query() {
        let g = graph();
        let before = wiring(&g);
        let _ = get_rect(&g, connection(N1, usize::MAX, N3, 0));
        assert_eq!(wiring(&g), before);
    }

    // ==================================================================
    // 9. render_node
    // ==================================================================

    fn node_dataset(g: &NodeGraph, id: NodeGraphNodeId) -> NodeLocalDataset {
        NodeLocalDataset {
            node_id: id,
            backref: graph_dataset(g),
        }
    }

    fn render_one(g: &NodeGraph, id: NodeGraphNodeId, offset: (f32, f32), scale: f32) -> Dom {
        let n = g
            .nodes
            .iter()
            .find(|n| n.node_id == id)
            .expect("node in fixture");
        let ty = g
            .node_types
            .iter()
            .find(|t| t.node_type_id == n.node.node_type)
            .expect("type in fixture");
        render_node(
            &n.node,
            offset,
            &ty.node_type_info,
            node_dataset(g, id),
            scale,
            node_marker(&"azul-nodegraph-test".into(), id),
            true,
        )
    }

    #[test]
    fn render_node_produces_a_single_wrapper_child_carrying_the_dataset() {
        let g = graph();
        let dom = render_one(&g, N1, (0.0, 0.0), 1.0);
        assert_eq!(dom.children.len(), 1);
        let inner = &dom.children.as_slice()[0];
        let mut ds = inner
            .root
            .get_dataset()
            .cloned()
            .expect("the node body must carry its NodeLocalDataset");
        assert!(ds.downcast_ref::<NodeLocalDataset>().is_some());
    }

    #[test]
    fn render_node_survives_every_pathological_scale_factor() {
        // `scale_factor == 1.0` picks a shorter transform list; every other value takes
        // the scale branch, where the f32 is pushed through `PercentageValue::new`.
        let g = graph();
        let baseline = count_nodes(&render_one(&g, N1, (0.0, 0.0), 1.0));
        for scale in [
            0.0,
            -0.0,
            -1.0,
            1e-30,
            f32::MAX,
            f32::MIN,
            f32::EPSILON,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
        ] {
            let dom = render_one(&g, N1, (0.0, 0.0), scale);
            assert_eq!(
                count_nodes(&dom),
                baseline,
                "scale {scale} changed the node structure",
            );
        }
    }

    #[test]
    fn render_node_survives_every_pathological_graph_offset() {
        let g = graph();
        let baseline = count_nodes(&render_one(&g, N1, (0.0, 0.0), 1.0));
        for offset in [
            (f32::NAN, f32::NAN),
            (f32::INFINITY, f32::NEG_INFINITY),
            (f32::MAX, f32::MIN),
            (-1e30, 1e30),
        ] {
            assert_eq!(count_nodes(&render_one(&g, N1, offset, 1.0)), baseline);
        }
    }

    #[test]
    fn render_node_survives_a_node_positioned_at_nan_and_infinity() {
        let mut g = graph();
        g.nodes.as_mut()[0].node.position = NodeGraphNodePosition {
            x: f32::NAN,
            y: f32::INFINITY,
        };
        let dom = render_one(&g, N1, (0.0, 0.0), 1.0);
        assert!(count_nodes(&dom) > 1);
    }

    #[test]
    fn render_node_drops_all_ports_when_the_backref_is_not_a_node_graph_dataset() {
        // Both port lists are built by downcasting through `backref`; a foreign payload
        // must degrade to "no ports" rather than panicking.
        let g = graph();
        let n = g.nodes.iter().find(|n| n.node_id == N1).expect("fixture");
        let ty = g
            .node_types
            .iter()
            .find(|t| t.node_type_id == TYPE_A)
            .expect("fixture");

        let broken = render_node(
            &n.node,
            (0.0, 0.0),
            &ty.node_type_info,
            NodeLocalDataset {
                node_id: N1,
                backref: RefAny::new(0xDEAD_BEEF_u32),
            },
            1.0,
            node_marker(&"azul-nodegraph-test".into(), N1),
            true,
        );
        let intact = render_one(&g, N1, (0.0, 0.0), 1.0);

        assert!(count_nodes(&broken) > 1, "the node body still renders");
        assert!(
            count_nodes(&broken) < count_nodes(&intact),
            "a broken backref must cost the ports: {} vs {}",
            count_nodes(&broken),
            count_nodes(&intact),
        );
    }

    #[test]
    fn render_node_drops_ports_whose_io_type_has_no_registered_info() {
        let mut g = graph();
        // Point TYPE_A's single input at an I/O id that has no `InputOutputInfo`.
        g.node_types.as_mut()[0].node_type_info.inputs = vec![IO_COLORLESS].into();
        let stripped = count_nodes(&render_one(&g, N1, (0.0, 0.0), 1.0));
        let intact = count_nodes(&render_one(&graph(), N1, (0.0, 0.0), 1.0));
        assert!(stripped < intact, "{stripped} vs {intact}");
    }

    #[test]
    fn render_node_renders_all_five_field_widget_kinds() {
        let mut g = graph();
        g.nodes.as_mut()[0].node.fields = vec![
            NodeTypeField {
                key: AzString::from_const_str("text"),
                value: NodeTypeFieldValue::TextInput(AzString::from_const_str("hello")),
            },
            NodeTypeField {
                key: AzString::from_const_str("number"),
                value: NodeTypeFieldValue::NumberInput(1.5),
            },
            NodeTypeField {
                key: AzString::from_const_str("check"),
                value: NodeTypeFieldValue::CheckBox(true),
            },
            NodeTypeField {
                key: AzString::from_const_str("color"),
                value: NodeTypeFieldValue::ColorInput(ColorU {
                    r: 9,
                    g: 8,
                    b: 7,
                    a: 6,
                }),
            },
            NodeTypeField {
                key: AzString::from_const_str("file"),
                value: NodeTypeFieldValue::FileInput(OptionString::None),
            },
        ]
        .into();

        let with_fields = count_nodes(&render_one(&g, N1, (0.0, 0.0), 1.0));
        let without = count_nodes(&render_one(&graph(), N1, (0.0, 0.0), 1.0));
        assert!(with_fields > without, "{with_fields} vs {without}");
    }

    #[test]
    fn render_node_field_count_is_monotonic() {
        let base = count_nodes(&render_one(&graph(), N1, (0.0, 0.0), 1.0));
        let mut previous = base;
        for count in 1..=4_usize {
            let mut g = graph();
            g.nodes.as_mut()[0].node.fields = (0..count)
                .map(|_| NodeTypeField {
                    key: AzString::from_const_str("f"),
                    value: NodeTypeFieldValue::CheckBox(false),
                })
                .collect::<Vec<_>>()
                .into();
            let now = count_nodes(&render_one(&g, N1, (0.0, 0.0), 1.0));
            assert!(now > previous, "{count} fields: {now} !> {previous}");
            previous = now;
        }
    }

    #[test]
    fn render_node_accepts_pathological_field_values() {
        // Empty / emoji / RTL / zero-width labels, NaN and infinite numbers, a fully
        // transparent color and a unicode file path.
        let mut g = graph();
        g.nodes.as_mut()[0].node.fields = vec![
            NodeTypeField {
                key: AzString::from_const_str(""),
                value: NodeTypeFieldValue::TextInput(AzString::from_const_str("")),
            },
            NodeTypeField {
                key: AzString::from_const_str("🎉\u{200b}اختبار"),
                value: NodeTypeFieldValue::TextInput(AzString::from_const_str("𝕬\u{0301}\u{feff}")),
            },
            NodeTypeField {
                key: AzString::from_const_str("nan"),
                value: NodeTypeFieldValue::NumberInput(f32::NAN),
            },
            NodeTypeField {
                key: AzString::from_const_str("inf"),
                value: NodeTypeFieldValue::NumberInput(f32::NEG_INFINITY),
            },
            NodeTypeField {
                key: AzString::from_const_str("max"),
                value: NodeTypeFieldValue::NumberInput(f32::MAX),
            },
            NodeTypeField {
                key: AzString::from_const_str("clear"),
                value: NodeTypeFieldValue::ColorInput(ColorU {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 0,
                }),
            },
            NodeTypeField {
                key: AzString::from_const_str("path"),
                value: NodeTypeFieldValue::FileInput(OptionString::Some(AzString::from_const_str(
                    "/tmp/日本語/🎉.txt",
                ))),
            },
        ]
        .into();

        assert!(count_nodes(&render_one(&g, N1, (f32::NAN, f32::NAN), f32::NAN)) > 1);
    }

    // ==================================================================
    // 9b. dom_in_view: only what is near the box gets DOM
    // ==================================================================
    //
    // A graph of 270 nodes (the Tuebingen style of the map editor) was 41 000
    // DOM nodes: 2.5 s of layout, a 38 000-item display list translated again
    // after every frame. Nodes and connections nowhere near the box the graph is
    // shown in get no DOM.

    /// A tall, narrow graph like the map editor's: `count` nodes of `TYPE_A` in
    /// a column at `x`, `step` px apart, each wired to the one before it.
    fn column(count: u64, x: f32, step: f32) -> NodeGraph {
        let mut g = NodeGraph {
            node_types: node_types(),
            input_output_types: io_types(),
            ..NodeGraph::default()
        };
        for i in 0..count {
            g.nodes.push(NodeIdNodeMap {
                node_id: NodeGraphNodeId { inner: i + 1 },
                node: mk_node(TYPE_A, x, 200.0 + i as f32 * step),
            });
        }
        for i in 1..count {
            g.connect_input_output(
                NodeGraphNodeId { inner: i + 1 },
                0,
                NodeGraphNodeId { inner: i },
                0,
            )
            .expect("a node feeds the next");
        }
        g
    }

    /// The graph nodes that have DOM, in order: the `nodegraph` box holds the
    /// connections container, then the nodes container whose children are the
    /// nodes (each an absolute box around the node's own box, which carries the
    /// node's dataset).
    fn nodes_with_dom(dom: &Dom) -> Vec<u64> {
        dom.children.as_ref()[0].children.as_ref()[1]
            .children
            .iter()
            .filter_map(|holder| {
                let mut data = holder.children.as_ref().first()?.root.get_dataset()?.clone();
                let node = data.downcast_ref::<NodeLocalDataset>()?;
                Some(node.node_id.inner)
            })
            .collect()
    }

    fn connections_with_dom(dom: &Dom) -> usize {
        dom.children.as_ref()[0].children.as_ref()[0].children.len()
    }

    const VIEW: LogicalSize = LogicalSize {
        width: 1230.0,
        height: 700.0,
    };

    #[test]
    fn a_node_nowhere_near_the_box_gets_no_dom() {
        let g = column(270, 100.0, 45.0);
        let all = g.clone().dom();
        let culled = g.dom_in_view(VIEW);
        let shown = nodes_with_dom(&culled);
        assert_eq!(nodes_with_dom(&all).len(), 270, "harness: dom() shows every node");
        assert!(!shown.is_empty(), "the nodes in the box have DOM");
        assert!(
            shown.len() <= 60,
            "a 1230 x 700 box of a column of nodes 45 px apart: the box (16 nodes) plus half a \
             box above and below, got {}",
            shown.len()
        );
        assert_eq!(shown.first(), Some(&1), "the nodes at the top of the box are there");
        assert!(!shown.contains(&270), "the node 12 000 px down is not");
        assert!(
            count_nodes(&culled) * 3 < count_nodes(&all),
            "the DOM is a fraction of the whole graph's: {} of {}",
            count_nodes(&culled),
            count_nodes(&all)
        );
    }

    /// The map editor's Tuebingen graph: 270 nodes, 41 356 DOM nodes. A fixed
    /// budget for the box of a 1230 x 700 window.
    #[test]
    fn the_dom_of_a_270_node_graph_in_a_window_has_a_budget() {
        let g = column(270, 100.0, 45.0);
        let per_node = count_nodes(&render_one(&g, N1, (0.0, 0.0), 1.0));
        let whole = count_nodes(&g.clone().dom());
        let culled = count_nodes(&g.dom_in_view(VIEW));
        // `--nocapture` prints the figures the budget below is read against.
        eprintln!(
            "270-node graph in a 1230 x 700 window: {whole} DOM nodes whole, {culled} in view \
             ({per_node} a node)"
        );
        assert!(per_node > 20, "a node is a good many DOM nodes ({per_node})");
        assert!(whole > 270 * per_node, "harness: the whole graph is {whole} DOM nodes");
        assert!(
            culled <= 60 * per_node,
            "the budget is 60 nodes of {per_node} DOM nodes each, got {culled}"
        );
    }

    /// Panning: the app builds the graph again with another `offset` and the
    /// nodes that came near the box have DOM, the ones that left do not.
    #[test]
    fn panning_brings_other_nodes_in() {
        let mut g = column(270, 100.0, 45.0);
        let at_top = nodes_with_dom(&g.clone().dom_in_view(VIEW));
        assert!(at_top.contains(&1) && !at_top.contains(&200));

        // node 200 is 8 955 px down: pan the graph up by 8 900 px
        g.offset = LogicalPosition { x: 0.0, y: -8900.0 };
        let panned = nodes_with_dom(&g.clone().dom_in_view(VIEW));
        assert!(panned.contains(&200), "the node that came into the box has DOM");
        assert!(!panned.contains(&1), "the node that left it has none");
        assert!(panned.len() <= 60);

        // and back
        g.offset = LogicalPosition { x: 0.0, y: 0.0 };
        assert_eq!(nodes_with_dom(&g.dom_in_view(VIEW)), at_top);
    }

    #[test]
    fn a_graph_shown_in_an_unknown_box_shows_every_node() {
        let g = column(40, 100.0, 45.0);
        for view in [
            LogicalSize::zero(),
            LogicalSize { width: -5.0, height: 700.0 },
            LogicalSize { width: f32::NAN, height: 700.0 },
            LogicalSize { width: 1230.0, height: f32::INFINITY },
        ] {
            assert_eq!(nodes_with_dom(&g.clone().dom_in_view(view)).len(), 40, "{view:?}");
        }
        assert_eq!(
            count_nodes(&g.clone().dom()),
            count_nodes(&g.dom_in_view(LogicalSize::zero())),
            "dom() is dom_in_view of no box"
        );
    }

    /// A node a scaled graph still shows (zoom is a scale about each node's
    /// centre) keeps its DOM, as one that is panned out of the box loses it.
    #[test]
    fn a_zoomed_graph_keeps_the_nodes_its_scale_still_shows() {
        let mut g = column(10, 100.0, 300.0);
        g.scale_factor = 2.0;
        let shown = nodes_with_dom(&g.dom_in_view(VIEW));
        assert!(shown.contains(&1) && shown.contains(&2));
        let none = nodes_with_dom(
            &NodeGraph {
                offset: LogicalPosition { x: 50_000.0, y: 0.0 },
                ..column(10, 100.0, 300.0)
            }
            .dom_in_view(VIEW),
        );
        assert!(none.is_empty(), "a graph panned 50 000 px away shows nothing: {none:?}");
    }

    /// A connection whose rect is near the box keeps its DOM even when both its
    /// nodes are off it; one far from the box has none.
    #[test]
    fn a_connection_far_from_the_box_gets_no_dom() {
        let g = column(270, 100.0, 45.0);
        let all = connections_with_dom(&g.clone().dom());
        let culled = connections_with_dom(&g.dom_in_view(VIEW));
        assert_eq!(all, 269, "harness: dom() draws every wire");
        assert!(culled > 0 && culled <= 60, "the wires near the box only, got {culled}");
    }

    /// Culling changes what has DOM, not what the graph is: the callbacks'
    /// dataset keeps every node.
    #[test]
    fn the_callbacks_still_know_every_node() {
        let g = column(270, 100.0, 45.0);
        let dom = g.dom_in_view(VIEW);
        let mut data = dom.root.get_dataset().expect("the wrapper's dataset").clone();
        let local = data.downcast_ref::<NodeGraphLocalDataset>().expect("the graph's dataset");
        assert_eq!(local.node_graph.nodes.len(), 270);
    }

    // ==================================================================
    // 10. render_connections
    // ==================================================================

    fn marker() -> AzString {
        "azul-nodegraph-test-connections".into()
    }

    #[test]
    fn render_connections_of_an_unwired_graph_has_no_children() {
        let g = graph();
        let dom = render_connections(&g, &GraphIndex::of(&g), marker(), None, PanMode::Containers);
        assert_eq!(dom.children.len(), 0);
        assert!(
            dom.root.get_marker().is_some(),
            "the container must keep the MARKER that drag-handling resolves",
        );
    }

    #[test]
    fn render_connections_emits_exactly_one_child_per_wire() {
        let mut g = graph();
        g.connect_input_output(N3, 0, N1, 0).expect("N1 -> N3");
        assert_eq!(render_connections(&g, &GraphIndex::of(&g), marker(), None, PanMode::Containers).children.len(), 1);

        g.connect_input_output(N4, 0, N1, 0).expect("N1 -> N4");
        assert_eq!(render_connections(&g, &GraphIndex::of(&g), marker(), None, PanMode::Containers).children.len(), 2);

        g.connect_input_output(N4, 0, N3, 0).expect("N3 -> N4");
        assert_eq!(render_connections(&g, &GraphIndex::of(&g), marker(), None, PanMode::Containers).children.len(), 3);
    }

    #[test]
    fn render_connections_skips_a_wire_to_a_node_that_no_longer_exists() {
        // `get_rect` returns `None`; the renderer must drop the wire, not unwrap it.
        let g = force_out_connection(graph(), N1, 0, MISSING, 0);
        assert_eq!(render_connections(&g, &GraphIndex::of(&g), marker(), None, PanMode::Containers).children.len(), 0);
    }

    #[test]
    fn render_connections_skips_an_out_of_range_output_port() {
        for out_idx in [1_usize, 99, usize::MAX] {
            let g = force_out_connection(graph(), N1, out_idx, N3, 0);
            assert_eq!(
                render_connections(&g, &GraphIndex::of(&g), marker(), None, PanMode::Containers).children.len(),
                0,
                "output index {out_idx} must be skipped",
            );
        }
    }

    #[test]
    fn render_connections_skips_a_node_whose_type_is_not_registered() {
        let mut g = graph();
        g.nodes.push(NodeIdNodeMap {
            node_id: NodeGraphNodeId { inner: 50 },
            node: mk_node(TYPE_UNREGISTERED, 0.0, 0.0),
        });
        let g = force_out_connection(g, NodeGraphNodeId { inner: 50 }, 0, N3, 0);
        assert_eq!(render_connections(&g, &GraphIndex::of(&g), marker(), None, PanMode::Containers).children.len(), 0);
    }

    #[test]
    fn render_connections_skips_a_port_whose_io_type_has_no_color() {
        let mut g = graph();
        g.node_types.as_mut()[0].node_type_info.outputs = vec![IO_COLORLESS].into();
        let g = force_out_connection(g, N1, 0, N3, 0);
        assert_eq!(render_connections(&g, &GraphIndex::of(&g), marker(), None, PanMode::Containers).children.len(), 0);
    }

    #[test]
    fn render_connections_survives_nan_positions_and_scale() {
        let mut g = graph();
        g.scale_factor = f32::NAN;
        g.offset = LogicalPosition {
            x: f32::INFINITY,
            y: f32::NAN,
        };
        g.nodes.as_mut()[0].node.position = NodeGraphNodePosition {
            x: f32::NAN,
            y: f32::NAN,
        };
        g.connect_input_output(N3, 0, N1, 0).expect("N1 -> N3");
        assert_eq!(render_connections(&g, &GraphIndex::of(&g), marker(), None, PanMode::Containers).children.len(), 1);
    }

    #[test]
    fn render_connections_renders_a_self_loop() {
        let mut g = graph();
        g.connect_input_output(N1, 0, N1, 0).expect("self loop");
        assert_eq!(render_connections(&g, &GraphIndex::of(&g), marker(), None, PanMode::Containers).children.len(), 1);
    }

    // ==================================================================
    // 11. The wires
    // ==================================================================

    /// Where the piece `at` of a wire is painted in the wire's rect under `transform`: the scale acts about the centre of its box.
    fn painted(at: usize, transform: &CssProperty) -> LogicalRect {
        let CssProperty::Transform(value) = transform else { panic!("a transform: {transform:?}") };
        let (built, along) = match WIRE_RUNS[at] {
            WireRun::Level => ((WIRE_PIECE, WIRE_WIDTH), (1.0, 0.0)),
            WireRun::Upright => ((WIRE_WIDTH, WIRE_PIECE), (0.0, 1.0)),
        };
        let (moved, scale) = match value.get_property().expect("a value").as_ref() {
            [StyleTransform::Translate(t), StyleTransform::ScaleX(p)] if along.0 == 1.0 => (t, p.normalized()),
            [StyleTransform::Translate(t), StyleTransform::ScaleY(p)] if along.1 == 1.0 => (t, p.normalized()),
            other => panic!("a piece is moved, and stretched along its run alone: {other:?}"),
        };
        let size = LogicalSize {
            width: if along.0 == 1.0 { built.0 * scale } else { built.0 },
            height: if along.1 == 1.0 { built.1 * scale } else { built.1 },
        };
        LogicalRect {
            origin: LogicalPosition {
                x: moved.x.number.get() + (built.0 - size.width) / 2.0,
                y: moved.y.number.get() + (built.1 - size.height) / 2.0,
            },
            size,
        }
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.02
    }

    /// Node 2 beside, above, below and behind node 1, near and far.
    #[test]
    fn a_wire_runs_from_port_to_port_in_pieces_that_meet_and_keep_their_thickness() {
        for (x, y) in [(600.0, 300.0), (600.0, -300.0), (-600.0, 300.0), (-600.0, -300.0), (600.0, 0.0), (260.0, 5.0), (0.0, 0.0)] {
            let mut g = graph_of(&[(0.0, 0.0), (x, y)]);
            wire(&mut g, 1, 2);
            let (cld, rect) = drawn_connections(&g, &GraphIndex::of(&g))[0];
            let corners = wire_corners(rect.size, cld.swap_vert, cld.swap_horz);
            let port = V_OFFSET + WIRE_PORT;
            let on_graph = |p: LogicalPosition| (rect.origin.x + p.x, rect.origin.y + p.y);
            assert_eq!(on_graph(corners[0]), (NODE_WIDTH, port), "the output of node 1, node 2 at {x}, {y}");
            assert_eq!(on_graph(corners[5]), (x, y + port), "the input of node 2 at {x}, {y}");
            assert!(corners[1].x - corners[0].x >= WIRE_STUB && corners[5].x - corners[4].x >= WIRE_STUB, "out to the right, in from the left");
            for (at, transform) in wire_piece_transforms(rect.size, cld.swap_vert, cld.swap_horz).iter().enumerate() {
                let (from, to, piece) = (corners[at], corners[at + 1], painted(at, transform));
                let half = WIRE_WIDTH / 2.0;
                assert!(
                    near(piece.origin.x, from.x.min(to.x) - half)
                        && near(piece.origin.y, from.y.min(to.y) - half)
                        && near(piece.size.width, (to.x - from.x).abs() + WIRE_WIDTH)
                        && near(piece.size.height, (to.y - from.y).abs() + WIRE_WIDTH),
                    "node 2 at {x}, {y}: piece {at} from {from:?} to {to:?} is painted {piece:?}"
                );
            }
        }
    }

    #[test]
    fn nothing_cuts_a_wire_that_leaves_the_rect_it_was_built_in() {
        let mut g = graph();
        g.connect_input_output(N3, 0, N1, 0).expect("N1 -> N3");
        let wires = render_connections(&g, &GraphIndex::of(&g), marker(), None, PanMode::Containers);
        let holder = &wires.children.as_ref()[0];
        assert!(!format!("{:?}", holder.root).to_lowercase().contains("overflow"));
        assert_eq!(holder.children.as_ref()[0].children.len(), WIRE_RUNS.len());
    }

    #[test]
    fn a_wire_with_an_end_nowhere_stays_finite() {
        for size in [(f32::INFINITY, f32::NAN), (f32::NAN, f32::NEG_INFINITY), (-5.0, 0.0)] {
            let size = LogicalSize { width: size.0, height: size.1 };
            assert!(wire_corners(size, true, true).iter().all(|p| p.x.is_finite() && p.y.is_finite()), "{size:?}");
        }
    }

    // ==================================================================
    // 12. NodeGraph::dom
    // ==================================================================

    #[test]
    fn dom_of_a_default_graph_has_the_expected_skeleton() {
        let dom = NodeGraph::default().dom();

        assert!(
            dom.root.get_context_menu().is_some(),
            "the 'add node' context menu is the only way to create nodes",
        );
        assert!(dom.root.get_dataset().is_some());
        assert_eq!(
            dom.children.len(),
            1,
            "wrapper holds exactly the .nodegraph"
        );

        let nodegraph = &dom.children.as_slice()[0];
        assert_eq!(
            nodegraph.children.len(),
            2,
            "connections container + nodes container",
        );
    }

    #[test]
    fn dom_root_dataset_round_trips_back_to_a_node_graph_local_dataset() {
        let dom = graph().dom();
        let mut ds = dom.root.get_dataset().cloned().expect("root dataset");
        let inner = ds
            .downcast_ref::<NodeGraphLocalDataset>()
            .expect("root dataset must be the NodeGraphLocalDataset");
        assert_eq!(inner.node_graph.nodes.len(), 4);
        assert!(inner.last_input_or_output_clicked.is_none());
        assert!(inner.active_node_being_dragged.is_none());
    }

    #[test]
    fn dom_renders_one_child_per_node_and_silently_drops_unregistered_types() {
        let mut g = graph();
        g.nodes.push(NodeIdNodeMap {
            node_id: NodeGraphNodeId { inner: 50 },
            node: mk_node(TYPE_UNREGISTERED, 0.0, 0.0),
        });

        let dom = g.dom();
        let nodes_container = &dom.children.as_slice()[0].children.as_slice()[1];
        assert_eq!(
            nodes_container.children.len(),
            4,
            "the 5th node has no registered type and must be filtered out",
        );
    }

    #[test]
    fn dom_context_menu_lists_one_submenu_entry_per_node_type() {
        let g = graph();
        let dom = g.dom();
        let menu = dom.root.get_context_menu().expect("context menu").clone();
        assert_eq!(menu.items.len(), 1, "one top-level 'add node' entry");
        match &menu.items.as_slice()[0] {
            MenuItem::String(s) => assert_eq!(s.children.len(), 2, "TYPE_A and TYPE_B"),
            other => panic!("expected a string menu item, got {other:?}"),
        }
    }

    #[test]
    fn dom_context_menu_is_present_even_with_no_node_types_at_all() {
        let mut g = graph();
        g.node_types = NodeTypeIdInfoMapVec::new();
        let dom = g.dom();
        let menu = dom.root.get_context_menu().expect("context menu").clone();
        assert_eq!(menu.items.len(), 1);
        match &menu.items.as_slice()[0] {
            MenuItem::String(s) => assert_eq!(s.children.len(), 0),
            other => panic!("expected a string menu item, got {other:?}"),
        }
    }

    #[test]
    fn dom_survives_pathological_scale_offset_and_positions() {
        for (scale, ox, oy) in [
            (f32::NAN, f32::NAN, f32::NAN),
            (0.0, 0.0, 0.0),
            (-1.0, -1e30, 1e30),
            (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY),
            (f32::MAX, f32::MAX, f32::MIN),
        ] {
            let mut g = graph();
            g.scale_factor = scale;
            g.offset = LogicalPosition { x: ox, y: oy };
            g.nodes.as_mut()[0].node.position = NodeGraphNodePosition {
                x: f32::NAN,
                y: f32::INFINITY,
            };
            g.connect_input_output(N3, 0, N1, 0).expect("N1 -> N3");
            let dom = g.dom();
            assert_eq!(dom.children.len(), 1, "scale {scale}");
        }
    }

    #[test]
    fn dom_of_a_wired_graph_renders_the_connection_container_children() {
        let mut g = graph();
        g.connect_input_output(N3, 0, N1, 0).expect("N1 -> N3");
        let dom = g.dom();
        let connections = &dom.children.as_slice()[0].children.as_slice()[0];
        assert_eq!(connections.children.len(), 1);
    }

    #[test]
    fn dom_can_be_converted_into_a_styled_dom() {
        // `StyledDom::create_from_dom` re-derives the child counters; a mismatch there
        // would panic while building the compact arena.
        let mut g = graph();
        g.connect_input_output(N3, 0, N1, 0).expect("N1 -> N3");
        g.nodes.as_mut()[0].node.fields = vec![NodeTypeField {
            key: AzString::from_const_str("k"),
            value: NodeTypeFieldValue::NumberInput(f32::NAN),
        }]
        .into();
        let styled = StyledDom::create_from_dom(g.dom());
        assert!(styled.node_data.len() > 1);
    }

    // ==================================================================
    // 13. nodegraph_set_active_node / nodegraph_unset_active_node
    // ==================================================================

    #[test]
    fn set_active_node_records_the_node_and_unset_clears_it() {
        let g = graph();
        let gd = graph_dataset(&g);
        let nd = RefAny::new(NodeLocalDataset {
            node_id: N2,
            backref: gd.clone(),
        });

        assert_eq!(
            fire(|info| nodegraph_set_active_node(nd.clone(), info)),
            Update::DoNothing,
        );
        {
            let mut probe = gd.clone();
            let d = probe.downcast_ref::<NodeGraphLocalDataset>().expect("gd");
            assert_eq!(d.active_node_being_dragged, Some(N2),);
        }

        assert_eq!(
            fire(|info| nodegraph_unset_active_node(gd.clone(), info)),
            Update::DoNothing,
        );
        {
            let mut probe = gd.clone();
            let d = probe.downcast_ref::<NodeGraphLocalDataset>().expect("gd");
            assert!(d.active_node_being_dragged.is_none());
        }
    }

    /// A3-solver-55 (the widget half): the release after a pan or a node drag clears the
    /// transform override of everything the gesture wrote on - one
    /// `override_css_property(initial transform)` each and nothing else - so the next
    /// rebuild shows the model (an undo, a programmatic move), not the gesture; a release
    /// without a gesture writes nothing.
    /// Mutation: `release_gesture_transforms` not called (no change is pushed: the
    /// overrides stay and migrate onto every rebuild).
    ///
    /// A3-solver-35b: what a gesture wrote on depends on where the render carries the
    /// graph's offset. On the containers, a pan wrote on the two containers (2 clears,
    /// whatever the graph holds) and a node drag on node boxes and wires (one clear
    /// each); on the boxes, both wrote on node boxes and wires.
    /// Mutation: the clears of a pan not told apart by `pan` (`panned` taken for
    /// `node_dragged` in `release_gesture_transforms`) clears 7 for 2.
    #[test]
    fn the_release_after_a_gesture_hands_every_transform_back() {
        let g = column(4, 0.0, 300.0);
        let dom = g.clone().dom();
        let boxes = dom.children.as_ref()[0].children.as_ref()[1].children.len();
        let wires = connections_with_dom(&dom);
        assert!(boxes > 0 && wires > 0, "harness: the graph has nodes and wires");
        assert!(boxes + wires != 2, "harness: not as many boxes and wires as containers");
        // The graph's box: the first child of the widget's wrapper.
        let graph_box = DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(azul_core::dom::NodeId::new(1))),
        };
        let release = |gd: &RefAny| {
            with_info(StyledDom::create_from_dom(g.clone().dom()), graph_box, |info| {
                nodegraph_unset_active_node(gd.clone(), *info)
            })
            .1
        };

        // The two children of the graph's box: the wires' container, the nodes' container.
        let containers: Vec<usize> =
            with_info(StyledDom::create_from_dom(g.clone().dom()), graph_box, |info| {
                let of_wires = info.get_first_child(graph_box).expect("the wires' container");
                let of_nodes = info.get_next_sibling(of_wires).expect("the nodes' container");
                [of_wires, of_nodes]
                    .iter()
                    .filter_map(|n| n.node.into_crate_internal())
                    .map(|n| n.index())
                    .collect()
            })
            .0;
        assert_eq!(containers.len(), 2);

        let untouched = graph_dataset(&g);
        assert!(release(&untouched).is_empty(), "no gesture: nothing to hand back");

        for (mode, pan, cleared) in [
            (PanMode::Containers, true, 2),
            (PanMode::Containers, false, boxes + wires + wires * WIRE_RUNS.len()),
            (PanMode::Nodes, true, boxes + wires),
            (PanMode::Nodes, false, boxes + wires + wires * WIRE_RUNS.len()),
        ] {
            let gd = graph_dataset_as(&g, mode);
            {
                let mut probe = gd.clone();
                let mut d = probe.downcast_mut::<NodeGraphLocalDataset>().expect("gd");
                if pan {
                    d.graph_dragged = true;
                } else {
                    d.active_node_being_dragged = Some(N2);
                }
            }
            let changes = release(&gd);
            assert_eq!(changes.len(), cleared, "{mode:?}, pan {pan}: one clear per written box");
            for change in &changes {
                let clears = matches!(
                    change,
                    CallbackChange::OverrideNodeCssProperties { properties, .. }
                        if properties.as_ref().len() == 1
                            && properties.as_ref()[0]
                                == CssProperty::initial(CssPropertyType::Transform)
                );
                assert!(clears, "{mode:?}, pan {pan}: every change clears a transform override");
            }
            if mode == PanMode::Containers && pan {
                // the wires' container and the nodes' container - not a node box, not a wire
                let cleared_nodes: Vec<usize> = changes
                    .iter()
                    .filter_map(|change| match change {
                        CallbackChange::OverrideNodeCssProperties { node_id, .. } => {
                            Some(node_id.index())
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(cleared_nodes, containers, "the two containers");
            }
        }
    }

    /// A3-solver-55b: a button released OUTSIDE the graph's box is not heard by
    /// `nodegraph_unset_active_node` (the release is heard on the box only). The next
    /// mouse move over the graph with the button up ends the gesture instead: the same
    /// clears, the flags down, the one rebuild of a culled pan. A move without a
    /// gesture on record, and the move that carries the press, write nothing.
    /// Mutation: the `!cur.left_down && ..` block of `nodegraph_drag_graph_or_nodes`
    /// removed (no change is pushed, the flags stay up, no rebuild is asked for).
    #[test]
    fn a_move_with_the_button_up_ends_a_gesture_released_outside_the_box() {
        let g = column(3, 0.0, 300.0);
        let dom = g.clone().dom();
        let boxes = dom.children.as_ref()[0].children.as_ref()[1].children.len();
        let wires = connections_with_dom(&dom);
        assert!(boxes > 0 && wires > 0, "harness: the graph has nodes and wires");
        // The graph's box: the first child of the widget's wrapper.
        let graph_box = DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(azul_core::dom::NodeId::new(1))),
        };
        let mouse = |left_down: bool| {
            let mut state = FullWindowState::default();
            state.mouse_state.left_down = left_down;
            state
        };
        // One mouse move over the graph's box: the button before it and with it.
        let moved = |gd: &RefAny, was_down: bool, is_down: bool| {
            with_info_between(
                StyledDom::create_from_dom(g.clone().dom()),
                graph_box,
                Some(mouse(was_down)),
                mouse(is_down),
                |info| nodegraph_drag_graph_or_nodes(gd.clone(), *info),
            )
        };
        let gesture = |gd: &RefAny| {
            let mut probe = gd.clone();
            let d = probe.downcast_ref::<NodeGraphLocalDataset>().expect("gd");
            (d.active_node_being_dragged.map(|n| n.inner), d.graph_dragged)
        };
        let with_gesture = |pan: bool| {
            // the boxes carry the offset: a pan wrote on every box and wire, as a drag did
            let gd = graph_dataset_as(&g, PanMode::Nodes);
            {
                let mut probe = gd.clone();
                let mut d = probe.downcast_mut::<NodeGraphLocalDataset>().expect("gd");
                if pan {
                    d.graph_dragged = true;
                } else {
                    d.active_node_being_dragged = Some(N2);
                }
            }
            gd
        };

        let untouched = graph_dataset_as(&g, PanMode::Nodes);
        let (update, changes) = moved(&untouched, false, false);
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty(), "no gesture on record: a move writes nothing");

        for pan in [true, false] {
            // the button was up before the move too: it went up outside the box
            for was_down in [false, true] {
                let gd = with_gesture(pan);
                let (update, changes) = moved(&gd, was_down, false);
                assert_eq!(update, Update::DoNothing, "pan {pan}: a graph shown whole needs no rebuild");
                assert_eq!(
                    changes.len(),
                    boxes + wires + if pan { 0 } else { wires * WIRE_RUNS.len() },
                    "pan {pan}, button down before {was_down}: one clear per box, wire and piece that was written"
                );
                for change in &changes {
                    let clears = matches!(
                        change,
                        CallbackChange::OverrideNodeCssProperties { properties, .. }
                            if properties.as_ref().len() == 1
                                && properties.as_ref()[0]
                                    == CssProperty::initial(CssPropertyType::Transform)
                    );
                    assert!(clears, "pan {pan}: every change clears a transform override");
                }
                assert_eq!(gesture(&gd), (None, false), "pan {pan}: the gesture is over");
                // once: the next move finds no gesture
                assert!(moved(&gd, false, false).1.is_empty());
            }
        }

        // The move that carries the press (down now, up before): the node just made
        // active stays active, nothing is handed back.
        let pressed = with_gesture(false);
        let (update, changes) = moved(&pressed, false, true);
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty(), "a press is not a release");
        assert_eq!(gesture(&pressed), (Some(N2.inner), false));

        // A culled graph panned onto nodes without DOM (built 50 000 px to the right
        // of the box, standing on it now), released outside: its one rebuild.
        let view = ViewWindow::new(VIEW).expect("a box to cull to");
        let away = NodeGraph {
            offset: LogicalPosition { x: 50_000.0, y: 0.0 },
            ..g.clone()
        };
        let culled = RefAny::new(NodeGraphLocalDataset {
            node_graph: g.clone(),
            index: GraphIndex::of(&g),
            last_input_or_output_clicked: None,
            active_node_being_dragged: None,
            marker_prefix: "azul-nodegraph-test".into(),
            callbacks: g.callbacks.clone(),
            culled: Some(CulledDom::of(&away, &GraphIndex::of(&g), view)),
            graph_dragged: true,
            pan: PanMode::Containers,
            picked_port: None,
        });
        let (update, changes) = moved(&culled, false, false);
        assert_eq!(update, Update::RefreshDom);
        assert_eq!(changes.len(), 2, "the containers carry the offset: a pan hands back two");
        assert_eq!(moved(&culled, false, false).0, Update::DoNothing, "once: the flag is spent");
    }

    /// The window before and after one mouse move with the left button held, from
    /// (100, 100) to (110, 95): a drag step of (10, -5).
    fn drag_step() -> (Option<FullWindowState>, FullWindowState) {
        let mouse = |x: f32, y: f32| {
            let mut state = FullWindowState::default();
            state.mouse_state.left_down = true;
            state.mouse_state.cursor_position = InWindow(LogicalPosition { x, y });
            state
        };
        (Some(mouse(100.0, 100.0)), mouse(110.0, 95.0))
    }

    /// The `transform` writes among `changes`: the node each is written on, and the
    /// properties written.
    fn transform_writes(changes: Vec<CallbackChange>) -> Vec<(usize, Vec<CssProperty>)> {
        changes
            .into_iter()
            .filter_map(|change| match change {
                CallbackChange::ChangeNodeCssProperties {
                    node_id, properties, ..
                } => Some((node_id.index(), properties.as_ref().to_vec())),
                _ => None,
            })
            .collect()
    }

    /// `transform: translate(x, y)`, as a pan and a drag at scale 1 write it.
    fn translate(x: f32, y: f32) -> CssProperty {
        CssProperty::transform(
            vec![StyleTransform::Translate(StyleTransformTranslate2D {
                x: PixelValue::px(x),
                y: PixelValue::px(y),
            })]
            .into(),
        )
    }

    /// A3-solver-35b, the pan: a step of a pan writes `translate(offset)` on the two
    /// containers and on nothing else, whatever the graph holds - 2 writes for 5 nodes
    /// and for 20. With the offset on the boxes (`AZ_NODEGRAPH_PAN=nodes`, the way of
    /// before) it writes every node box and wire: 9 and 39.
    ///
    /// Example: the graph at the offset (0, 0), the mouse from (100, 100) to (110, 95)
    /// with the button down. The offset becomes (10, -5), each container is written
    /// `translate(10px, -5px)`; on the boxes, node 1 at (0, 200) is written
    /// `translate(10px, 195px)`.
    /// Mutation: the walks over the boxes not skipped when the containers carry the
    /// offset (`per_box` always true) writes 2 + 9; the step subtracted writes (-10, 5).
    #[test]
    fn a_step_of_a_pan_writes_the_two_containers_whatever_the_graph_holds() {
        // The graph's box: the first child of the widget's wrapper.
        let graph_box = DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(azul_core::dom::NodeId::new(1))),
        };
        let step = |nodes: u64, mode: PanMode| {
            let g = column(nodes, 0.0, 300.0);
            let gd = graph_dataset_as(&g, mode);
            let (before, after) = drag_step();
            let ((update, containers), changes) = with_info_between(
                StyledDom::create_from_dom(g.clone().dom_in_view_as(LogicalSize::zero(), mode)),
                graph_box,
                before,
                after,
                |info| {
                    let of_wires = info.get_first_child(graph_box).expect("the wires' container");
                    let of_nodes = info.get_next_sibling(of_wires).expect("the nodes' container");
                    let containers: Vec<usize> = [of_wires, of_nodes]
                        .iter()
                        .filter_map(|n| n.node.into_crate_internal())
                        .map(|n| n.index())
                        .collect();
                    (nodegraph_drag_graph_or_nodes(gd.clone(), *info), containers)
                },
            );
            assert_eq!(update, Update::DoNothing);
            let panned = dataset_graph(&gd);
            assert_eq!((panned.offset.x, panned.offset.y), (10.0, -5.0), "the step is added");
            (transform_writes(changes), containers)
        };

        for nodes in [5_u64, 20] {
            let (writes, containers) = step(nodes, PanMode::Containers);
            assert_eq!(containers.len(), 2);
            assert_eq!(
                writes,
                vec![
                    (containers[0], vec![translate(10.0, -5.0)]),
                    (containers[1], vec![translate(10.0, -5.0)]),
                ],
                "{nodes} nodes: the offset on the wires' container and on the nodes' container"
            );
        }
        for nodes in [5_u64, 20] {
            let (writes, containers) = step(nodes, PanMode::Nodes);
            assert_eq!(
                writes.len() as u64,
                nodes + (nodes - 1),
                "{nodes} nodes, the offset on the boxes: every node box and wire is written"
            );
            assert!(
                writes.iter().all(|w| !containers.contains(&w.0)),
                "the offset on the boxes: no container is written"
            );
            // the node boxes first, in order: node 1 at (0, 200) under the offset (10, -5)
            assert_eq!(writes[0].1, vec![translate(10.0, 195.0)]);
        }
    }

    /// A3-solver-35b, the node drag: with the offset on the containers a dragged node
    /// and its wires are written in the graph's own coordinates; with the offset on the
    /// boxes, under the offset.
    ///
    /// Example: the column 1 (0, 200), 2 (0, 500), 3 (0, 800), wired 1 -> 2 -> 3, at the
    /// offset (7, 9); node 2 dragged by (10, -5) stands at (10, 495). Its wires
    /// (`rect_between`: x = min(x in, x out + 250), y = 71 + min(y in, y out)):
    /// 1 -> 2 at (min(10, 250), 71 + min(495, 200)) = (10, 271), 2 -> 3 at
    /// (min(0, 260), 71 + min(800, 495)) = (0, 566). On the containers these are the
    /// values written; on the boxes each is (7, 9) more: (17, 504), (17, 280), (7, 575).
    /// Mutation: `offset_in_boxes` answering the offset for `Containers` writes the second
    /// list for the first (the picture: the node jumps by the offset when it is grabbed).
    #[test]
    fn a_step_of_a_node_drag_writes_the_offset_only_where_the_boxes_carry_it() {
        let graph_box = DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(azul_core::dom::NodeId::new(1))),
        };
        let dragged = |mode: PanMode| {
            let g = NodeGraph {
                offset: LogicalPosition { x: 7.0, y: 9.0 },
                ..column(3, 0.0, 300.0)
            };
            // The render's own dataset: the drag finds the node's box by the marker the
            // render gave it.
            let dom = g.dom_in_view_as(LogicalSize::zero(), mode);
            let gd = dom.root.get_dataset().expect("the wrapper's dataset").clone();
            {
                let mut probe = gd.clone();
                let mut d = probe.downcast_mut::<NodeGraphLocalDataset>().expect("gd");
                d.active_node_being_dragged = Some(N2);
            }
            let (before, after) = drag_step();
            let (_, changes) = with_info_between(
                StyledDom::create_from_dom(dom),
                graph_box,
                before,
                after,
                |info| nodegraph_drag_graph_or_nodes(gd.clone(), *info),
            );
            let moved = dataset_graph(&gd);
            let node = moved.nodes.as_ref()[1].node.position;
            assert_eq!((node.x, node.y), (10.0, 495.0), "{mode:?}: the model takes the step");
            let (boxes, pieces): (Vec<_>, Vec<_>) = transform_writes(changes)
                .into_iter()
                .map(|write| write.1)
                .partition(|write| matches!(write.as_slice(), [CssProperty::Transform(t)] if t.get_property().is_some_and(|t| t.as_ref().len() == 1)));
            assert_eq!(pieces.len(), 2 * WIRE_RUNS.len(), "{mode:?}: the pieces of the two wires follow");
            boxes
        };
        assert_eq!(
            dragged(PanMode::Containers),
            vec![
                vec![translate(10.0, 495.0)],
                vec![translate(10.0, 271.0)],
                vec![translate(0.0, 566.0)],
            ],
            "the offset on the containers: the box of node 2, the wires 1 -> 2 and 2 -> 3"
        );
        assert_eq!(
            dragged(PanMode::Nodes),
            vec![
                vec![translate(17.0, 504.0)],
                vec![translate(17.0, 280.0)],
                vec![translate(7.0, 575.0)],
            ],
            "the offset on the boxes"
        );
    }

    #[test]
    fn set_active_node_ignores_a_payload_of_the_wrong_type() {
        assert_eq!(
            fire(|info| nodegraph_set_active_node(RefAny::new(1_u64), info)),
            Update::DoNothing,
        );
    }

    #[test]
    fn set_active_node_ignores_a_node_dataset_with_a_broken_backref() {
        // The outer downcast succeeds, the inner one does not — no state may change and
        // nothing may panic.
        let nd = RefAny::new(NodeLocalDataset {
            node_id: N2,
            backref: RefAny::new(0_u8),
        });
        assert_eq!(
            fire(|info| nodegraph_set_active_node(nd.clone(), info)),
            Update::DoNothing,
        );
    }

    #[test]
    fn unset_active_node_is_idempotent_and_ignores_wrong_payloads() {
        let g = graph();
        let gd = graph_dataset(&g);
        for _ in 0..3 {
            assert_eq!(
                fire(|info| nodegraph_unset_active_node(gd.clone(), info)),
                Update::DoNothing,
            );
        }
        assert_eq!(
            fire(|info| nodegraph_unset_active_node(RefAny::new(0_i8), info)),
            Update::DoNothing,
        );
    }

    /// With culling on, a pan that ended and brought a node without DOM near
    /// the box asks the app for one rebuild, so that node gets its DOM; a pan
    /// among the nodes that have theirs, a graph shown whole, a node drag, or
    /// a release that dragged nothing asks for none.
    ///
    /// A3-solver-35a: every pan of a culled graph asked for the rebuild, the
    /// pan among the nodes that have their DOM too. Mutation: `RefreshDom` for
    /// any culled graph that was panned (`refany.culled.is_some()` for
    /// `pan_needs_rebuild`) fails the `among` case.
    #[test]
    fn the_end_of_a_pan_rebuilds_a_culled_graph_once() {
        let g = graph();
        let view = ViewWindow::new(VIEW).expect("a box to cull to");
        let at = |x: f32| NodeGraph {
            offset: LogicalPosition { x, y: 0.0 },
            ..g.clone()
        };
        // A graph whose DOM was built at the offset `built_at` (`None`: built
        // whole) and that stands at `now_at`.
        let dataset = |built_at: Option<f32>, now_at: f32, graph_dragged: bool| {
            RefAny::new(NodeGraphLocalDataset {
                node_graph: at(now_at),
                index: GraphIndex::of(&g),
                last_input_or_output_clicked: None,
                active_node_being_dragged: None,
                marker_prefix: "azul-nodegraph-test".into(),
                callbacks: g.callbacks.clone(),
                culled: built_at.map(|x| CulledDom::of(&at(x), &GraphIndex::of(&g), view)),
                graph_dragged,
                pan: PanMode::Containers,
                picked_port: None,
            })
        };
        // Built 50 000 px to the right of the box (no node has DOM), panned
        // back onto it.
        let panned = dataset(Some(50_000.0), 0.0, true);
        assert_eq!(
            fire(|info| nodegraph_unset_active_node(panned.clone(), info)),
            Update::RefreshDom,
            "a culled graph panned onto nodes without DOM: build the DOM again at the new offset"
        );
        assert_eq!(
            fire(|info| nodegraph_unset_active_node(panned.clone(), info)),
            Update::DoNothing,
            "once: the flag is spent"
        );
        // Built at the box (the four nodes have DOM), panned by 30 px: the
        // box shows those four and nothing else.
        let among = dataset(Some(0.0), 30.0, true);
        assert_eq!(
            fire(|info| nodegraph_unset_active_node(among.clone(), info)),
            Update::DoNothing,
            "a culled graph panned among the nodes that have DOM: nothing to build"
        );
        for (built_at, dragged) in [(Some(50_000.0), false), (None, true), (None, false)] {
            let d = dataset(built_at, 0.0, dragged);
            assert_eq!(
                fire(|info| nodegraph_unset_active_node(d.clone(), info)),
                Update::DoNothing,
                "culled at {built_at:?}, graph dragged {dragged}"
            );
        }
    }

    // ==================================================================
    // 14. nodegraph_duplicate_node / nodegraph_delete_node
    // ==================================================================

    #[test]
    fn duplicate_node_is_a_documented_no_op_for_valid_and_invalid_payloads() {
        let g = graph();
        let nd = RefAny::new(NodeLocalDataset {
            node_id: N1,
            backref: graph_dataset(&g),
        });
        assert_eq!(
            fire(|info| nodegraph_duplicate_node(nd.clone(), info)),
            Update::DoNothing,
        );
        assert_eq!(
            fire(|info| nodegraph_duplicate_node(RefAny::new(0_u16), info)),
            Update::DoNothing,
        );
    }

    #[test]
    fn delete_node_forwards_the_node_id_to_on_node_removed() {
        let (g, log) = graph_with_log();
        let nd = RefAny::new(NodeLocalDataset {
            node_id: N3,
            backref: graph_dataset(&g),
        });

        assert_eq!(
            fire(|info| nodegraph_delete_node(nd.clone(), info)),
            Update::RefreshDom,
            "the user callback's Update must be propagated verbatim",
        );
        log_of(&log, |l| assert_eq!(l.removed, vec![N3.inner]));
    }

    #[test]
    fn delete_node_without_a_user_callback_does_nothing() {
        let g = graph();
        let nd = RefAny::new(NodeLocalDataset {
            node_id: N3,
            backref: graph_dataset(&g),
        });
        assert_eq!(
            fire(|info| nodegraph_delete_node(nd.clone(), info)),
            Update::DoNothing,
        );
    }

    #[test]
    fn delete_node_reports_a_node_id_that_is_not_even_in_the_graph() {
        // Documented behaviour: the handler does not validate the id, it just forwards
        // it — removal is entirely the user callback's job.
        let (g, log) = graph_with_log();
        let nd = RefAny::new(NodeLocalDataset {
            node_id: MISSING,
            backref: graph_dataset(&g),
        });
        let _ = fire(|info| nodegraph_delete_node(nd.clone(), info));
        log_of(&log, |l| assert_eq!(l.removed, vec![MISSING.inner]));
    }

    #[test]
    fn delete_node_ignores_broken_payloads() {
        assert_eq!(
            fire(|info| nodegraph_delete_node(RefAny::new(0_u32), info)),
            Update::DoNothing,
        );
        let nd = RefAny::new(NodeLocalDataset {
            node_id: N1,
            backref: RefAny::new(0_u8),
        });
        assert_eq!(
            fire(|info| nodegraph_delete_node(nd.clone(), info)),
            Update::DoNothing,
        );
    }

    // ==================================================================
    // 15. nodegraph_drag_graph_or_nodes
    // ==================================================================

    #[test]
    fn drag_without_a_previous_window_state_does_nothing() {
        // The harness leaves `previous_window_state` as `None`, which is exactly the
        // very-first-event case: no delta can be computed, so nothing may move.
        let (g, _log) = graph_with_log();
        let gd = graph_dataset(&g);
        let before = wiring(&dataset_graph(&gd));

        assert_eq!(
            fire(|info| nodegraph_drag_graph_or_nodes(gd.clone(), info)),
            Update::DoNothing,
        );
        assert_eq!(wiring(&dataset_graph(&gd)), before);
        let after = dataset_graph(&gd);
        assert_eq!(after.offset.x, 0.0);
        assert_eq!(after.offset.y, 0.0);
    }

    #[test]
    fn drag_ignores_a_payload_of_the_wrong_type() {
        assert_eq!(
            fire(|info| nodegraph_drag_graph_or_nodes(RefAny::new(0_u64), info)),
            Update::DoNothing,
        );
    }

    #[test]
    fn drag_does_not_dereference_the_active_node_before_checking_the_mouse() {
        // An "active node" that is not in the graph would be an unwrap hazard if the
        // mouse-state guard were ever reordered after the lookup.
        let g = graph();
        let gd = graph_dataset(&g);
        {
            let mut probe = gd.clone();
            let mut d = probe.downcast_mut::<NodeGraphLocalDataset>().expect("gd");
            d.active_node_being_dragged = Some(MISSING);
        }
        assert_eq!(
            fire(|info| nodegraph_drag_graph_or_nodes(gd.clone(), info)),
            Update::DoNothing,
        );
    }

    // ==================================================================
    // 16. nodegraph_input_output_connect / _disconnect
    // ==================================================================

    fn io_dataset(gd: &RefAny, node_id: NodeGraphNodeId, io: InputOrOutput) -> RefAny {
        RefAny::new(NodeInputOutputLocalDataset {
            io_id: io,
            backref: RefAny::new(NodeLocalDataset {
                node_id,
                backref: gd.clone(),
            }),
        })
    }

    #[test]
    fn connect_click_one_only_arms_the_pending_port() {
        let g = graph();
        let gd = graph_dataset(&g);
        let first = io_dataset(&gd, N1, InputOrOutput::Output(0));

        assert_eq!(
            fire(|info| nodegraph_input_output_connect(first.clone(), info)),
            Update::DoNothing,
        );
        assert_eq!(pending_click(&gd), Some((N1.inner, (false, 0))));
        assert_eq!(
            wiring(&dataset_graph(&gd)),
            wiring(&graph()),
            "arming a port must not wire anything yet",
        );
    }

    #[test]
    fn connect_output_then_input_wires_the_graph_inside_the_dataset() {
        let (g, log) = graph_with_log();
        let gd = graph_dataset(&g);
        let out = io_dataset(&gd, N1, InputOrOutput::Output(0));
        let inn = io_dataset(&gd, N3, InputOrOutput::Input(0));

        let _ = fire(|info| nodegraph_input_output_connect(out.clone(), info));
        assert_eq!(
            fire(|info| nodegraph_input_output_connect(inn.clone(), info)),
            Update::RefreshDom,
        );

        let wired = dataset_graph(&gd);
        assert_eq!(inputs_of(&wired, N3), vec![(0, vec![(N1.inner, 0)])]);
        assert_eq!(outputs_of(&wired, N1), vec![(0, vec![(N3.inner, 0)])]);
        log_of(&log, |l| {
            assert_eq!(l.connected, vec![(N3.inner, 0, N1.inner, 0)]);
        });
        assert_eq!(
            pending_click(&gd),
            None,
            "a completed connection must disarm the pending port",
        );
    }

    #[test]
    fn connect_input_then_output_wires_the_same_edge_in_the_same_direction() {
        // Clicking input-first and output-first must produce identical graphs — the
        // handler swaps the roles itself.
        let (g, _log) = graph_with_log();

        let gd_a = graph_dataset(&g);
        let _ = fire(|info| {
            nodegraph_input_output_connect(io_dataset(&gd_a, N1, InputOrOutput::Output(0)), info)
        });
        let _ = fire(|info| {
            nodegraph_input_output_connect(io_dataset(&gd_a, N3, InputOrOutput::Input(0)), info)
        });

        let gd_b = graph_dataset(&g);
        let _ = fire(|info| {
            nodegraph_input_output_connect(io_dataset(&gd_b, N3, InputOrOutput::Input(0)), info)
        });
        let _ = fire(|info| {
            nodegraph_input_output_connect(io_dataset(&gd_b, N1, InputOrOutput::Output(0)), info)
        });

        assert_eq!(wiring(&dataset_graph(&gd_a)), wiring(&dataset_graph(&gd_b)));
    }

    #[test]
    fn connect_output_to_output_disarms_instead_of_wiring() {
        let (g, log) = graph_with_log();
        let gd = graph_dataset(&g);

        let _ = fire(|info| {
            nodegraph_input_output_connect(io_dataset(&gd, N1, InputOrOutput::Output(0)), info)
        });
        assert_eq!(
            fire(|info| {
                nodegraph_input_output_connect(io_dataset(&gd, N3, InputOrOutput::Output(0)), info)
            }),
            Update::DoNothing,
        );

        assert_eq!(pending_click(&gd), None);
        assert_eq!(wiring(&dataset_graph(&gd)), wiring(&graph()));
        log_of(&log, |l| assert!(l.connected.is_empty()));
    }

    #[test]
    fn connect_input_to_input_disarms_instead_of_wiring() {
        let (g, _log) = graph_with_log();
        let gd = graph_dataset(&g);

        let _ = fire(|info| {
            nodegraph_input_output_connect(io_dataset(&gd, N1, InputOrOutput::Input(0)), info)
        });
        assert_eq!(
            fire(|info| {
                nodegraph_input_output_connect(io_dataset(&gd, N3, InputOrOutput::Input(0)), info)
            }),
            Update::DoNothing,
        );
        assert_eq!(pending_click(&gd), None);
        assert_eq!(wiring(&dataset_graph(&gd)), wiring(&graph()));
    }

    #[test]
    fn connect_across_incompatible_types_disarms_and_leaves_the_graph_alone() {
        let (g, log) = graph_with_log();
        let gd = graph_dataset(&g);

        // N1 emits `int`, N2 consumes `float`.
        let _ = fire(|info| {
            nodegraph_input_output_connect(io_dataset(&gd, N1, InputOrOutput::Output(0)), info)
        });
        assert_eq!(
            fire(|info| {
                nodegraph_input_output_connect(io_dataset(&gd, N2, InputOrOutput::Input(0)), info)
            }),
            Update::DoNothing,
        );

        assert_eq!(pending_click(&gd), None);
        assert_eq!(wiring(&dataset_graph(&gd)), wiring(&graph()));
        log_of(&log, |l| assert!(l.connected.is_empty()));
    }

    #[test]
    fn connect_with_an_out_of_range_port_index_is_rejected() {
        let (g, _log) = graph_with_log();
        let gd = graph_dataset(&g);

        let _ = fire(|info| {
            nodegraph_input_output_connect(
                io_dataset(&gd, N1, InputOrOutput::Output(usize::MAX)),
                info,
            )
        });
        assert_eq!(
            fire(|info| {
                nodegraph_input_output_connect(io_dataset(&gd, N3, InputOrOutput::Input(0)), info)
            }),
            Update::DoNothing,
        );
        assert_eq!(wiring(&dataset_graph(&gd)), wiring(&graph()));
    }

    #[test]
    fn connect_clears_the_pending_port_when_no_user_callback_is_installed() {
        // The armed port is cleared once the wire is made, whether or not the graph has an `on_node_connected` callback.
        let g = graph(); // no callbacks
        let gd = graph_dataset(&g);

        let _ = fire(|info| {
            nodegraph_input_output_connect(io_dataset(&gd, N1, InputOrOutput::Output(0)), info)
        });
        let _ = fire(|info| {
            nodegraph_input_output_connect(io_dataset(&gd, N3, InputOrOutput::Input(0)), info)
        });

        let wired = dataset_graph(&gd);
        assert_eq!(inputs_of(&wired, N3), vec![(0, vec![(N1.inner, 0)])]);
        assert_eq!(pending_click(&gd), None, "N1's output is no longer armed once the wire was made");

        // The next input click arms that input only: no second edge comes from the first port.
        let _ = fire(|info| {
            nodegraph_input_output_connect(io_dataset(&gd, N4, InputOrOutput::Input(0)), info)
        });
        assert_eq!(
            inputs_of(&dataset_graph(&gd), N4),
            inputs_of(&g, N4),
            "no edge the user never armed",
        );
    }

    #[test]
    fn connect_ignores_broken_payloads_at_every_level_of_the_backref_chain() {
        assert_eq!(
            fire(|info| nodegraph_input_output_connect(RefAny::new(0_u32), info)),
            Update::DoNothing,
        );
        let bad_mid = RefAny::new(NodeInputOutputLocalDataset {
            io_id: InputOrOutput::Input(0),
            backref: RefAny::new(0_u8),
        });
        assert_eq!(
            fire(|info| nodegraph_input_output_connect(bad_mid.clone(), info)),
            Update::DoNothing,
        );
        let bad_tail = RefAny::new(NodeInputOutputLocalDataset {
            io_id: InputOrOutput::Input(0),
            backref: RefAny::new(NodeLocalDataset {
                node_id: N1,
                backref: RefAny::new(0_u16),
            }),
        });
        assert_eq!(
            fire(|info| nodegraph_input_output_connect(bad_tail.clone(), info)),
            Update::DoNothing,
        );
    }

    #[test]
    fn disconnect_notifies_the_input_or_the_output_callback_but_never_both() {
        let (g, log) = graph_with_log();
        let gd = graph_dataset(&g);

        assert_eq!(
            fire(|info| {
                nodegraph_input_output_disconnect(
                    io_dataset(&gd, N3, InputOrOutput::Input(4)),
                    info,
                )
            }),
            Update::RefreshDom,
        );
        log_of(&log, |l| {
            assert_eq!(l.input_disconnected, vec![(N3.inner, 4)]);
            assert!(l.output_disconnected.is_empty());
        });

        assert_eq!(
            fire(|info| {
                nodegraph_input_output_disconnect(
                    io_dataset(&gd, N1, InputOrOutput::Output(7)),
                    info,
                )
            }),
            Update::RefreshDomAllWindows,
        );
        log_of(&log, |l| {
            assert_eq!(l.input_disconnected, vec![(N3.inner, 4)]);
            assert_eq!(l.output_disconnected, vec![(N1.inner, 7)]);
        });
    }

    #[test]
    fn disconnect_notifies_but_does_not_actually_unwire_the_graph() {
        // BUG (characterised): the handler calls neither `disconnect_input` nor
        // `disconnect_output`, so the middle-click gesture fires the user callback while
        // the widget's own copy of the graph keeps the edge. Unless the user callback
        // rebuilds the graph, the connection stays on screen.
        let (mut g, _log) = graph_with_log();
        g.connect_input_output(N3, 0, N1, 0).expect("N1 -> N3");
        let gd = graph_dataset(&g);
        let before = wiring(&dataset_graph(&gd));

        let _ = fire(|info| {
            nodegraph_input_output_disconnect(io_dataset(&gd, N3, InputOrOutput::Input(0)), info)
        });

        assert_eq!(
            wiring(&dataset_graph(&gd)),
            before,
            "the model is untouched by the disconnect gesture",
        );
    }

    #[test]
    fn disconnect_without_user_callbacks_does_nothing() {
        let g = graph();
        let gd = graph_dataset(&g);
        assert_eq!(
            fire(|info| {
                nodegraph_input_output_disconnect(
                    io_dataset(&gd, N1, InputOrOutput::Input(0)),
                    info,
                )
            }),
            Update::DoNothing,
        );
        assert_eq!(
            fire(|info| nodegraph_input_output_disconnect(RefAny::new(0_u32), info)),
            Update::DoNothing,
        );
    }

    #[test]
    fn disconnect_forwards_usize_max_port_indices_unclamped() {
        let (g, log) = graph_with_log();
        let gd = graph_dataset(&g);
        let _ = fire(|info| {
            nodegraph_input_output_disconnect(
                io_dataset(&gd, N1, InputOrOutput::Output(usize::MAX)),
                info,
            )
        });
        log_of(&log, |l| {
            assert_eq!(l.output_disconnected, vec![(N1.inner, usize::MAX)]);
        });
    }

    // ==================================================================
    // 17. nodegraph_context_menu_click
    // ==================================================================

    #[test]
    fn context_menu_click_does_nothing_when_the_graph_is_not_in_the_dom() {
        // `get_node_id_by_marker` finds nothing in an empty window, so the handler
        // must bail out before touching the (still valid) backref.
        let (g, log) = graph_with_log();
        let cm = RefAny::new(ContextMenuEntryLocalDataset {
            node_type: TYPE_A,
            backref: graph_dataset(&g),
        });
        assert_eq!(
            fire(|info| nodegraph_context_menu_click(cm.clone(), info)),
            Update::DoNothing,
        );
        log_of(&log, |l| assert!(l.added.is_empty()));
    }

    #[test]
    fn context_menu_click_reports_a_fresh_node_id_at_the_cursor() {
        let (g, log) = graph_with_log();
        let dom = g.dom();
        let gd = dom.root.get_dataset().cloned().expect("root dataset");
        let styled = StyledDom::create_from_dom(dom);

        let cm = RefAny::new(ContextMenuEntryLocalDataset {
            node_type: TYPE_B,
            backref: gd,
        });

        let (update, _) = with_info(styled, hit_none(), |info| {
            nodegraph_context_menu_click(cm.clone(), *info)
        });

        assert_eq!(update, Update::RefreshDomAllWindows);
        log_of(&log, |l| {
            // Cursor is `Uninitialized` and there is no layout, so both the cursor and
            // the wrapper offset are (0, 0) — the position must be exactly zero, not NaN.
            assert_eq!(l.added, vec![(TYPE_B.inner, 5, 0.0, 0.0)]);
        });
    }

    #[test]
    fn context_menu_click_position_degrades_to_nan_at_a_zero_scale_factor() {
        // `1.0 / scale_factor` is `inf` at zero; `0 * inf` is NaN. This pins down what
        // the widget actually hands the user callback in that case.
        let (mut g, log) = graph_with_log();
        g.scale_factor = 0.0;
        let dom = g.dom();
        let gd = dom.root.get_dataset().cloned().expect("root dataset");
        let styled = StyledDom::create_from_dom(dom);

        let cm = RefAny::new(ContextMenuEntryLocalDataset {
            node_type: TYPE_A,
            backref: gd,
        });
        let (_, _) = with_info(styled, hit_none(), |info| {
            nodegraph_context_menu_click(cm.clone(), *info)
        });

        log_of(&log, |l| {
            assert_eq!(l.added.len(), 1);
            let (_, id, x, y) = l.added[0];
            assert_eq!(id, 5, "the id must still be generated normally");
            assert!(x.is_nan() && y.is_nan(), "0 * inf == NaN, got ({x}, {y})");
        });
    }

    #[test]
    fn context_menu_click_ignores_a_payload_of_the_wrong_type() {
        assert_eq!(
            fire(|info| nodegraph_context_menu_click(RefAny::new(0_u32), info)),
            Update::DoNothing,
        );
    }

    // ==================================================================
    // 18. field-edit callbacks
    // ==================================================================

    #[test]
    fn textinput_focus_lost_forwards_the_decoded_text() {
        let (g, log) = graph_with_log();
        let fd = RefAny::new(NodeFieldLocalDataset {
            field_idx: 2,
            backref: RefAny::new(NodeLocalDataset {
                node_id: N2,
                backref: graph_dataset(&g),
            }),
        });

        // 'H', a lone surrogate (never a valid char), then U+1F389 — `get_text` drops
        // the surrogate, so the callback must see exactly "H🎉".
        let state = TextInputState {
            text: vec![0x48_u32, 0xD800, 0x1F389].into(),
            ..TextInputState::default()
        };

        assert_eq!(
            fire(|info| nodegraph_on_textinput_focus_lost(fd.clone(), info, state.clone())),
            Update::RefreshDom,
        );
        log_of(&log, |l| {
            assert_eq!(l.edited, vec![(N2.inner, 2, TYPE_B.inner)]);
            assert_eq!(l.text_values, vec!["H\u{1F389}".to_string()]);
        });
    }

    #[test]
    fn textinput_focus_lost_handles_an_empty_and_an_out_of_range_scalar() {
        let (g, log) = graph_with_log();
        let fd = RefAny::new(NodeFieldLocalDataset {
            field_idx: 0,
            backref: RefAny::new(NodeLocalDataset {
                node_id: N1,
                backref: graph_dataset(&g),
            }),
        });

        for (raw, expected) in [
            (vec![], ""),
            (vec![0x11_0000_u32, 0xFFFF_FFFF], ""), // both above the Unicode range
            (vec![0x0041, 0x0301], "A\u{0301}"),    // combining mark survives
        ] {
            let state = TextInputState {
                text: raw.into(),
                ..TextInputState::default()
            };
            let _ = fire(|info| nodegraph_on_textinput_focus_lost(fd.clone(), info, state.clone()));
            log_of(&log, |l| {
                assert_eq!(l.text_values.last().map(String::as_str), Some(expected));
            });
        }
    }

    #[test]
    fn numberinput_focus_lost_forwards_nan_and_infinities_verbatim() {
        let (g, log) = graph_with_log();
        let fd = RefAny::new(NodeFieldLocalDataset {
            field_idx: 1,
            backref: RefAny::new(NodeLocalDataset {
                node_id: N1,
                backref: graph_dataset(&g),
            }),
        });

        for n in [
            0.0_f32,
            -0.0,
            f32::MAX,
            f32::MIN,
            f32::MIN_POSITIVE,
            f32::EPSILON,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
        ] {
            let state = NumberInputState {
                number: n,
                ..NumberInputState::default()
            };
            assert_eq!(
                fire(|info| nodegraph_on_numberinput_focus_lost(fd.clone(), info, state)),
                Update::RefreshDom,
            );
        }

        log_of(&log, |l| {
            assert_eq!(l.number_values.len(), 9);
            assert_eq!(l.number_values[0], 0.0);
            assert_eq!(l.number_values[2], f32::MAX);
            assert!(l.number_values[6].is_infinite());
            assert!(l.number_values[8].is_nan(), "NaN must not be normalised");
            assert!(l.edited.iter().all(|e| *e == (N1.inner, 1, TYPE_A.inner)));
        });
    }

    #[test]
    fn checkbox_change_forwards_both_states() {
        let (g, log) = graph_with_log();
        let fd = RefAny::new(NodeFieldLocalDataset {
            field_idx: 0,
            backref: RefAny::new(NodeLocalDataset {
                node_id: N1,
                backref: graph_dataset(&g),
            }),
        });
        for checked in [true, false, true] {
            let _ = fire(|info| {
                nodegraph_on_checkbox_value_changed(fd.clone(), info, CheckBoxState { checked, mixed: false })
            });
        }
        log_of(&log, |l| assert_eq!(l.bool_values, vec![true, false, true]));
    }

    #[test]
    fn colorinput_change_forwards_every_channel_including_alpha_extremes() {
        let (g, log) = graph_with_log();
        let fd = RefAny::new(NodeFieldLocalDataset {
            field_idx: 3,
            backref: RefAny::new(NodeLocalDataset {
                node_id: N1,
                backref: graph_dataset(&g),
            }),
        });
        // {1,2,3,4} catches a channel swap that greys would hide; 0 and 255 alpha are
        // the two extremes.
        for c in [
            ColorU {
                r: 1,
                g: 2,
                b: 3,
                a: 4,
            },
            ColorU {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            },
            ColorU {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            },
        ] {
            let _ = fire(|info| {
                nodegraph_on_colorinput_value_changed(
                    fd.clone(),
                    info,
                    ColorInputState { color: c },
                )
            });
        }
        log_of(&log, |l| {
            assert_eq!(
                l.color_values,
                vec![(1, 2, 3, 4), (0, 0, 0, 0), (255, 255, 255, 255)],
            );
        });
    }

    #[test]
    fn fileinput_click_forwards_both_a_missing_and_a_unicode_path() {
        let (g, log) = graph_with_log();
        let fd = RefAny::new(NodeFieldLocalDataset {
            field_idx: 4,
            backref: RefAny::new(NodeLocalDataset {
                node_id: N1,
                backref: graph_dataset(&g),
            }),
        });

        let _ = fire(|info| {
            nodegraph_on_fileinput_button_clicked(
                fd.clone(),
                info,
                FileInputState::default(),
            )
        });
        let _ = fire(|info| {
            nodegraph_on_fileinput_button_clicked(
                fd.clone(),
                info,
                FileInputState::create_with_paths(azul_css::StringVec::from_vec(vec![
                    AzString::from_const_str("/tmp/日本語/🎉.txt"),
                ])),
            )
        });

        log_of(&log, |l| {
            assert_eq!(
                l.file_values,
                vec![None, Some("/tmp/日本語/🎉.txt".to_string())],
            );
        });
    }

    #[test]
    fn field_callbacks_bail_out_when_the_node_is_not_in_the_graph() {
        // Every one of the five handlers looks the node type up first; a stale
        // `node_id` must return `DoNothing` instead of unwrapping.
        let (g, log) = graph_with_log();
        let fd = RefAny::new(NodeFieldLocalDataset {
            field_idx: 0,
            backref: RefAny::new(NodeLocalDataset {
                node_id: MISSING,
                backref: graph_dataset(&g),
            }),
        });

        assert_eq!(
            fire(|info| nodegraph_on_textinput_focus_lost(
                fd.clone(),
                info,
                TextInputState::default()
            )),
            Update::DoNothing,
        );
        assert_eq!(
            fire(|info| nodegraph_on_numberinput_focus_lost(
                fd.clone(),
                info,
                NumberInputState::default()
            )),
            Update::DoNothing,
        );
        assert_eq!(
            fire(|info| nodegraph_on_checkbox_value_changed(
                fd.clone(),
                info,
                CheckBoxState::default()
            )),
            Update::DoNothing,
        );
        assert_eq!(
            fire(|info| nodegraph_on_colorinput_value_changed(
                fd.clone(),
                info,
                ColorInputState::default()
            )),
            Update::DoNothing,
        );
        assert_eq!(
            fire(|info| nodegraph_on_fileinput_button_clicked(
                fd.clone(),
                info,
                FileInputState::default()
            )),
            Update::DoNothing,
        );

        log_of(&log, |l| assert!(l.edited.is_empty()));
    }

    #[test]
    fn field_callbacks_bail_out_on_a_payload_of_the_wrong_type() {
        assert_eq!(
            fire(|info| nodegraph_on_textinput_focus_lost(
                RefAny::new(0_u32),
                info,
                TextInputState::default()
            )),
            Update::DoNothing,
        );
        assert_eq!(
            fire(|info| nodegraph_on_numberinput_focus_lost(
                RefAny::new(0_u32),
                info,
                NumberInputState::default()
            )),
            Update::DoNothing,
        );
        assert_eq!(
            fire(|info| nodegraph_on_checkbox_value_changed(
                RefAny::new(0_u32),
                info,
                CheckBoxState::default()
            )),
            Update::DoNothing,
        );
        assert_eq!(
            fire(|info| nodegraph_on_colorinput_value_changed(
                RefAny::new(0_u32),
                info,
                ColorInputState::default()
            )),
            Update::DoNothing,
        );
        assert_eq!(
            fire(|info| nodegraph_on_fileinput_button_clicked(
                RefAny::new(0_u32),
                info,
                FileInputState::default()
            )),
            Update::DoNothing,
        );
    }

    #[test]
    fn field_callbacks_forward_a_usize_max_field_index_unclamped() {
        // The field index is an opaque token as far as the widget is concerned — it is
        // never used to index anything here, so even `usize::MAX` must pass through.
        let (g, log) = graph_with_log();
        let fd = RefAny::new(NodeFieldLocalDataset {
            field_idx: usize::MAX,
            backref: RefAny::new(NodeLocalDataset {
                node_id: N1,
                backref: graph_dataset(&g),
            }),
        });
        let _ = fire(|info| {
            nodegraph_on_checkbox_value_changed(fd.clone(), info, CheckBoxState { checked: true, mixed: false })
        });
        log_of(&log, |l| {
            assert_eq!(l.edited, vec![(N1.inner, usize::MAX, TYPE_A.inner)]);
        });
    }

    #[test]
    fn field_callbacks_without_a_user_callback_do_nothing() {
        let g = graph(); // no callbacks installed
        let fd = RefAny::new(NodeFieldLocalDataset {
            field_idx: 0,
            backref: RefAny::new(NodeLocalDataset {
                node_id: N1,
                backref: graph_dataset(&g),
            }),
        });
        assert_eq!(
            fire(|info| nodegraph_on_checkbox_value_changed(
                fd.clone(),
                info,
                CheckBoxState::default()
            )),
            Update::DoNothing,
        );
        assert_eq!(
            fire(|info| nodegraph_on_fileinput_button_clicked(
                fd.clone(),
                info,
                FileInputState::default()
            )),
            Update::DoNothing,
        );
    }

    /// The node graph has one look and no theme option: the fields it builds
    /// wear that look (`UiTheme::SINGLE_LOOK`), so a node renders the same
    /// under every app theme - the fields' classes (their theme markers) and
    /// styles included, and no app-theme block anywhere.
    #[test]
    fn a_nodes_fields_render_the_same_under_every_app_theme() {
        use crate::widgets::themes::{
            theme_blocks::checks::{theme_names, under},
            theme_checks::nodes,
            UiTheme,
        };
        fn outline(dom: &Dom) -> Vec<String> {
            nodes(dom)
                .into_iter()
                .map(|(path, n)| {
                    format!(
                        "{path} {:?} {:?} {:?}",
                        n.root.get_ids_and_classes(),
                        n.root.style,
                        n.css
                    )
                })
                .collect()
        }
        let mut g = graph();
        g.nodes.as_mut()[0].node.fields = vec![
            NodeTypeField {
                key: AzString::from_const_str("text"),
                value: NodeTypeFieldValue::TextInput(AzString::from_const_str("hello")),
            },
            NodeTypeField {
                key: AzString::from_const_str("number"),
                value: NodeTypeFieldValue::NumberInput(1.5),
            },
            NodeTypeField {
                key: AzString::from_const_str("check"),
                value: NodeTypeFieldValue::CheckBox(true),
            },
            NodeTypeField {
                key: AzString::from_const_str("color"),
                value: NodeTypeFieldValue::ColorInput(ColorU {
                    r: 9,
                    g: 8,
                    b: 7,
                    a: 6,
                }),
            },
            NodeTypeField {
                key: AzString::from_const_str("file"),
                value: NodeTypeFieldValue::FileInput(OptionString::None),
            },
        ]
        .into();
        let flat = under(UiTheme::Flat, || render_one(&g, N1, (0.0, 0.0), 1.0));
        let flora = under(UiTheme::Flora, || render_one(&g, N1, (0.0, 0.0), 1.0));
        assert!(
            theme_names(&flat).is_empty(),
            "a field follows the app theme: {:?}",
            theme_names(&flat)
        );
        assert_eq!(outline(&flat), outline(&flora));
    }
}

/// A3-solver-35a: the end of a pan of a culled graph asks for a rebuild of its
/// DOM only when the pan brought a node or a connection without DOM near the
/// box. Counted: the pans that ask for one (`pan_needs_rebuild`, which is what
/// `nodegraph_unset_active_node` returns `RefreshDom` for).
#[cfg(all(test, feature = "std"))]
mod audit_a3_solver_tests {
    use super::*;

    const KIND: NodeTypeId = NodeTypeId { inner: 1 };
    const PORT: InputOutputTypeId = InputOutputTypeId { inner: 10 };

    /// The box the graphs are culled to: nodes and connections get DOM from
    /// -615 to 1845 px across and from -350 to 1050 px down (`ViewWindow`).
    const VIEW: LogicalSize = LogicalSize {
        width: 1230.0,
        height: 700.0,
    };

    /// A graph of one node type (one input and one output of one port type,
    /// no field: a node's box is bound by 250 x 136 px) with a node at each
    /// of `at`, ids from 1.
    pub(super) fn graph_of(at: &[(f32, f32)]) -> NodeGraph {
        let mut g = NodeGraph {
            node_types: vec![NodeTypeIdInfoMap {
                node_type_id: KIND,
                node_type_info: NodeTypeInfo {
                    is_root: true,
                    node_type_name: AzString::from_const_str("kind"),
                    inputs: vec![PORT].into(),
                    outputs: vec![PORT].into(),
                },
            }]
            .into(),
            input_output_types: vec![InputOutputTypeIdInfoMap {
                io_type_id: PORT,
                io_info: InputOutputInfo {
                    data_type: AzString::from_const_str("port"),
                    color: ColorU {
                        r: 1,
                        g: 2,
                        b: 3,
                        a: 255,
                    },
                },
            }]
            .into(),
            ..NodeGraph::default()
        };
        for (id, (x, y)) in (1_u64..).zip(at.iter()) {
            g.nodes.push(NodeIdNodeMap {
                node_id: NodeGraphNodeId { inner: id },
                node: NodeGraphNode {
                    node_type: KIND,
                    position: NodeGraphNodePosition { x: *x, y: *y },
                    fields: NodeTypeFieldVec::new(),
                    connect_in: InputConnectionVec::new(),
                    connect_out: OutputConnectionVec::new(),
                },
            });
        }
        g
    }

    /// Wires output 0 of node `from` to input 0 of node `to`.
    pub(super) fn wire(g: &mut NodeGraph, from: u64, to: u64) {
        g.connect_input_output(
            NodeGraphNodeId { inner: to },
            0,
            NodeGraphNodeId { inner: from },
            0,
        )
        .expect("a node feeds another");
    }

    /// The map editor's graph in small: `count` nodes in a column at x = 100,
    /// 45 px apart from y = 200, each wired to the next. Node `i` (from 0)
    /// stands at y = 200 + 45 i, the connection from it at y = 271 + 45 i
    /// (250 x 60 px).
    fn column(count: u64) -> NodeGraph {
        let mut at = Vec::new();
        let mut y = 200.0_f32;
        for _ in 0..count {
            at.push((100.0_f32, y));
            y += 45.0;
        }
        let mut g = graph_of(&at);
        for id in 1..count {
            wire(&mut g, id, id + 1);
        }
        g
    }

    /// `g` as a pan leaves it at the offset `(x, y)`.
    fn panned(g: &NodeGraph, x: f32, y: f32) -> NodeGraph {
        NodeGraph {
            offset: LogicalPosition { x, y },
            ..g.clone()
        }
    }

    /// The nodes and the connections that have DOM in a render of the graph.
    fn with_dom(dom: &Dom) -> (usize, usize) {
        let graph_box = &dom.children.as_ref()[0];
        (
            graph_box.children.as_ref()[1].children.len(),
            graph_box.children.as_ref()[0].children.len(),
        )
    }

    /// How many of the pans of `g` to the offsets `ends` ask for a rebuild,
    /// when the DOM `g` has was built culled to `VIEW` where `g` stands.
    fn rebuilds(g: &NodeGraph, ends: &[(f32, f32)]) -> usize {
        let dom = g.clone().dom_in_view(VIEW);
        let mut data = dom.root.get_dataset().expect("the wrapper's dataset").clone();
        let local = data
            .downcast_ref::<NodeGraphLocalDataset>()
            .expect("the graph's dataset");
        let built = local
            .culled
            .as_ref()
            .expect("a culled render records what it gave DOM to");
        ends.iter()
            .filter(|end| pan_needs_rebuild(built, &panned(g, end.0, end.1), &local.index))
            .count()
    }

    /// The first 19 nodes of the column have DOM (node 19, from 0, stands at
    /// y = 1055, 5 px below the cull box). A pan that brings none of the
    /// others in - no move, down, sideways, right out of the box, 3 px up -
    /// asks for no rebuild; 100 px up brings node 19 in and asks for one.
    ///
    /// Mutation: a rebuild for every pan of a culled graph (`pan_needs_rebuild`
    /// answering `true`, the `graph_dragged && view_culling` of before) counts
    /// 7 for the first list.
    #[test]
    fn a_pan_asks_for_a_rebuild_only_when_it_brings_in_a_node_without_dom() {
        let g = column(60);
        let (nodes, connections) = with_dom(&g.clone().dom_in_view(VIEW));
        assert!(
            nodes > 0 && nodes < 60 && connections > 0 && connections < 59,
            "harness: the box shows a part of the column ({nodes} nodes, {connections} \
             connections of 60 and 59)"
        );
        let among: [(f32, f32); 7] = [
            (0.0, 0.0),
            (0.0, 3.0),
            (40.0, 0.0),
            (-40.0, 0.0),
            (0.0, 300.0),
            (0.0, 2000.0),
            (0.0, -3.0),
        ];
        assert_eq!(
            rebuilds(&g, &among),
            0,
            "pans among the nodes that have DOM asked for a rebuild"
        );
        let (nodes_up, _) = with_dom(&panned(&g, 0.0, -100.0).dom_in_view(VIEW));
        assert!(
            nodes_up > nodes,
            "harness: 100 px up the box shows more of the column ({nodes_up} for {nodes})"
        );
        assert_eq!(
            rebuilds(&g, &[(0.0, -100.0)]),
            1,
            "a pan that brought a node without DOM into the box asks for one rebuild"
        );
    }

    /// A connection between two nodes far left and far right of the box,
    /// 2071 px down: neither node ever has DOM, the connection has none
    /// where the graph is built. 500 px up it is still below the cull box;
    /// 1500 px up it is in it, and the pan asks for the rebuild that draws it.
    ///
    /// Mutation: `pan_needs_rebuild` looking at the nodes only counts 0.
    #[test]
    fn a_pan_that_brings_in_a_connection_without_dom_asks_for_a_rebuild() {
        let mut g = graph_of(&[(-3000.0, 2000.0), (4000.0, 2000.0)]);
        wire(&mut g, 1, 2);
        assert_eq!(
            with_dom(&g.clone().dom_in_view(VIEW)),
            (0, 0),
            "harness: built where it stands, the graph has no DOM"
        );
        assert_eq!(
            with_dom(&panned(&g, 0.0, -1500.0).dom_in_view(VIEW)),
            (0, 1),
            "harness: 1500 px up the box shows the connection and no node"
        );
        assert_eq!(rebuilds(&g, &[(0.0, -500.0)]), 0, "the connection is not in the box yet");
        assert_eq!(rebuilds(&g, &[(0.0, -1500.0)]), 1, "the connection came into the box");
    }

    /// What a culled render records it gave DOM to is what it gave DOM to:
    /// the builder and the record make the same tests (`node_in_view`,
    /// `connection_in_view` over `drawn_connections`).
    ///
    /// Mutation: the builder culling by another test than the record's (the
    /// cull box without its margin, say) differs at one of the offsets.
    #[test]
    fn a_culled_render_records_the_nodes_and_connections_it_gave_dom_to() {
        let g = column(60);
        for (x, y) in [(0.0, 0.0), (0.0, -700.0), (300.0, 100.0), (0.0, -2500.0), (5000.0, 0.0)] {
            let dom = panned(&g, x, y).dom_in_view(VIEW);
            let mut data = dom.root.get_dataset().expect("the wrapper's dataset").clone();
            let local = data
                .downcast_ref::<NodeGraphLocalDataset>()
                .expect("the graph's dataset");
            let built = local
                .culled
                .as_ref()
                .expect("a culled render records what it gave DOM to");
            assert_eq!(
                (
                    built.nodes.iter().filter(|has_dom| **has_dom).count(),
                    built.connections.len()
                ),
                with_dom(&dom),
                "at ({x}, {y})"
            );
        }
        let whole = g.dom();
        let mut data = whole.root.get_dataset().expect("the wrapper's dataset").clone();
        let local = data
            .downcast_ref::<NodeGraphLocalDataset>()
            .expect("the graph's dataset");
        assert!(local.culled.is_none(), "a graph rendered whole culled nothing");
    }

    /// A3-solver-35c. A step of a node drag wrote three properties on every
    /// connection of the dragged node, `width` and `height` among them: two
    /// relayouts of the window per connection per mouse move. It writes the
    /// `transform` of the box and of the pieces of the wire alone.
    ///
    /// Mutation: the `width` / `height` of the box pushed onto the list again
    /// makes it 3 writes, 2 of them layout properties.
    #[test]
    fn a_step_of_a_node_drag_writes_no_layout_property_on_a_connection() {
        let mut g = graph_of(&[(0.0, 0.0), (600.0, 300.0)]);
        wire(&mut g, 1, 2);
        g.offset = LogicalPosition { x: 7.0, y: 9.0 };
        for scale in [1.0_f32, 2.0] {
            g.scale_factor = scale;
            let drawn = drawn_connections(&g, &GraphIndex::of(&g));
            assert_eq!(drawn.len(), 1, "harness: the wire is drawn");
            let writes = connection_drag_writes(&g, &drawn[0].1, PanMode::Containers);
            assert_eq!(writes.len(), 1, "scale {scale}: one write a connection a step");
            let (cld, rect) = drawn[0];
            let writes = [writes, wire_piece_transforms(rect.size, cld.swap_vert, cld.swap_horz).to_vec()].concat();
            let batch: CssPropertyVec = writes.clone().into();
            assert!(
                !crate::callbacks::css_properties_need_relayout(&batch),
                "scale {scale}: a drag step wrote a layout property: {writes:?}"
            );
            assert!(
                writes
                    .iter()
                    .all(|p| p.get_type().is_gpu_only_property()),
                "scale {scale}: a write that leaves the value path: {writes:?}"
            );
        }
        // The box goes where the builder would put it: the output port of node 1
        // (250, 71) - in the graph's own coordinates when the containers carry the
        // offset (A3-solver-35b), under the offset (7, 9) when the boxes do.
        g.scale_factor = 1.0;
        let rect = drawn_connections(&g, &GraphIndex::of(&g))[0].1;
        for (mode, x, y) in [(PanMode::Containers, 250.0, 71.0), (PanMode::Nodes, 257.0, 80.0)] {
            assert_eq!(
                connection_drag_writes(&g, &rect, mode),
                vec![CssProperty::transform(
                    vec![StyleTransform::Translate(StyleTransformTranslate2D {
                        x: PixelValue::px(x),
                        y: PixelValue::px(y),
                    })]
                    .into()
                )],
                "{mode:?}"
            );
        }
    }

    /// The dataset a node box carries for the graph node `id`.
    fn box_of(id: u64) -> Option<RefAny> {
        Some(RefAny::new(NodeLocalDataset {
            node_id: NodeGraphNodeId { inner: id },
            backref: RefAny::new(0_u8),
        }))
    }

    /// A3-solver-35d. The pan's walk over the node boxes was a `loop` that
    /// took the next sibling at its end and `continue`d from two places
    /// before it - a box whose dataset is no node's, a node the graph does
    /// not have: the walk stood on that box for good, in the callback of
    /// every mouse move. The boxes are listed (each step takes the next
    /// sibling first) and `pan_node_writes` passes over what it cannot place.
    ///
    /// Five boxes: node 1, a dataset of another type, no dataset, a node the
    /// graph does not have, node 2. Two are written, the first and the last.
    ///
    /// Mutation: a walk that ends at the first box it cannot place (`break`
    /// for `continue` in `pan_node_writes`) writes 1.
    #[test]
    fn a_pan_passes_over_the_boxes_it_cannot_place_and_writes_the_rest() {
        let g = panned(&graph_of(&[(10.0, 20.0), (300.0, 40.0)]), 5.0, 7.0);
        let boxes = vec![
            (0_usize, box_of(1)),
            (1, Some(RefAny::new(0_u32))),
            (2, None),
            (3, box_of(99)),
            (4, box_of(2)),
        ];
        let writes = pan_node_writes(&g, &GraphIndex::of(&g), boxes);
        assert_eq!(
            writes.iter().map(|w| w.0).collect::<Vec<_>>(),
            vec![0, 4],
            "the boxes of the graph's two nodes, and no other"
        );
        // node 2 at (300, 40) under the offset (5, 7)
        assert_eq!(
            writes[1].1,
            CssProperty::transform(
                vec![StyleTransform::Translate(StyleTransformTranslate2D {
                    x: PixelValue::px(305.0),
                    y: PixelValue::px(47.0),
                })]
                .into()
            )
        );
    }

    /// How many nodes of `dom` carry the class `name`.
    fn with_class(dom: &Dom, name: &str) -> usize {
        let own = dom
            .root
            .get_ids_and_classes()
            .as_ref()
            .iter()
            .any(|c| matches!(c, IdOrClass::Class(s) if s.as_str() == name));
        usize::from(own)
            + dom
                .children
                .as_ref()
                .iter()
                .map(|child| with_class(child, name))
                .sum::<usize>()
    }

    /// A3-solver-35e. A render cloned the whole graph into its dataset (every
    /// node with its fields and connections, every type) and built the DOM
    /// from the original. The graph moves into the dataset and the DOM is
    /// built from it there. Counted: of the graph's three lists, how many the
    /// dataset holds in the allocation the caller made - 3, where a copy of
    /// the graph has none of them.
    ///
    /// The DOM is the same: the nodes still read their port types through the
    /// dataset while the builder borrows it (8 nodes, an input and an output
    /// port each).
    ///
    /// Mutation: `node_graph: self.clone()` in `dom_in_view` counts 0.
    #[test]
    fn a_render_moves_the_graph_into_its_dataset_and_copies_none_of_it() {
        let g = column(8);
        let made = [
            g.nodes.as_ref().as_ptr() as usize,
            g.node_types.as_ref().as_ptr() as usize,
            g.input_output_types.as_ref().as_ptr() as usize,
        ];
        let dom = g.dom_in_view(VIEW);
        let mut data = dom.root.get_dataset().expect("the wrapper's dataset").clone();
        let local = data
            .downcast_ref::<NodeGraphLocalDataset>()
            .expect("the graph's dataset");
        let held = [
            local.node_graph.nodes.as_ref().as_ptr() as usize,
            local.node_graph.node_types.as_ref().as_ptr() as usize,
            local.node_graph.input_output_types.as_ref().as_ptr() as usize,
        ];
        let moved = made.iter().zip(held.iter()).filter(|(a, b)| a == b).count();
        assert_eq!(moved, 3, "the render copied {} of the graph's three lists", 3 - moved);
        assert_eq!(local.node_graph.nodes.len(), 8);
        assert_eq!(with_dom(&dom), (8, 7), "every node and wire of the column has DOM");
        assert_eq!(
            (with_class(&dom, "node_input"), with_class(&dom, "node_output")),
            (8, 8),
            "the ports a node renders from the dataset's port types"
        );
    }

    /// The ids `f`'s lookups in a graph's lists compared (`GRAPH_LOOKUP_STEPS`).
    fn lookup_steps(f: impl FnOnce()) -> usize {
        GRAPH_LOOKUP_STEPS.with(|n| n.set(0));
        f();
        GRAPH_LOOKUP_STEPS.with(core::cell::Cell::get)
    }

    /// A3-solver-35f. Every wire of a render looked its two nodes up by a
    /// search of the node list from the front (`get_rect`), every node its
    /// type, every output its port type: a column of n wired nodes compared
    /// n * n / 2 ids per render, and again for the record of a culled render
    /// and at the end of every pan. They are looked up in the graph's index.
    ///
    /// Mutation: `GraphIndex::node` as a search of `graph.nodes` from the
    /// front (counting each id it passes) grows 16x.
    #[test]
    fn the_wires_of_a_render_find_their_nodes_by_bisection() {
        let steps = |nodes: u64, wires: usize| {
            let g = column(nodes);
            let index = GraphIndex::of(&g);
            lookup_steps(|| assert_eq!(drawn_connections(&g, &index).len(), wires))
        };
        let (small, large) = (steps(500, 499), steps(2_000, 1_999));
        assert!(
            small >= 998,
            "harness: each of the 499 wires looked its two nodes up ({small})"
        );
        assert!(
            large < small * 6,
            "four times the wires took {large} comparisons for {small}: more than n log n"
        );
    }

    /// A3-solver-35f, the pan: every mouse move of a pan searched the node
    /// list from the front for the node of each box it moves.
    ///
    /// Mutation: as above, 16x.
    #[test]
    fn a_step_of_a_pan_finds_the_node_of_each_box_by_bisection() {
        let steps = |nodes: u64, count: usize| {
            let g = column(nodes);
            let index = GraphIndex::of(&g);
            let boxes: Vec<(u64, Option<RefAny>)> =
                (1..=nodes).map(|id| (id, box_of(id))).collect();
            lookup_steps(|| assert_eq!(pan_node_writes(&g, &index, boxes).len(), count))
        };
        let (small, large) = (steps(500, 500), steps(2_000, 2_000));
        assert!(small >= 500, "harness: each of the 500 boxes looked its node up ({small})");
        assert!(
            large < small * 6,
            "four times the boxes took {large} comparisons for {small}: more than n log n"
        );
    }

    /// A3-solver-35f, the result: the index finds what a search from the
    /// front finds - of two nodes with one id the first - and a wire's rect
    /// is the same by either way, for nodes that exist, for one that is the
    /// second of its id and for ones that do not exist.
    #[test]
    fn the_index_finds_what_a_search_from_the_front_finds() {
        // The ids 1, 1, 3: the node made as 2 is a second node 1.
        let mut g = graph_of(&[(0.0, 0.0), (500.0, 500.0), (900.0, 100.0)]);
        g.nodes.as_mut()[1].node_id = NodeGraphNodeId { inner: 1 };
        let index = GraphIndex::of(&g);
        let first = index
            .node(&g, NodeGraphNodeId { inner: 1 })
            .expect("a node 1");
        assert!(
            first.node.position.x == 0.0 && first.node.position.y == 0.0,
            "of two nodes with the id 1 the first is found"
        );
        assert!(index.node(&g, NodeGraphNodeId { inner: 2 }).is_none());
        assert!(index.node_type(&g, KIND).is_some());
        assert!(index.node_type(&g, NodeTypeId { inner: 9 }).is_none());
        assert!(index.io_type(&g, PORT).is_some());
        assert!(index.io_type(&g, InputOutputTypeId { inner: 9 }).is_none());
        let between = |out: u64, inn: u64| ConnectionLocalDataset {
            out_node_id: NodeGraphNodeId { inner: out },
            out_idx: 0,
            in_node_id: NodeGraphNodeId { inner: inn },
            in_idx: 1,
            swap_vert: false,
            swap_horz: false,
            color: ColorU {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            },
        };
        for (out, inn) in [(1, 3), (3, 1), (1, 1), (1, 2), (7, 3)] {
            assert_eq!(
                connection_rect(&g, &index, between(out, inn)),
                get_rect(&g, between(out, inn)),
                "the wire {out} -> {inn}"
            );
        }
        assert!(connection_rect(&g, &index, between(1, 3)).is_some());
        // An index asked about another graph finds nothing where a search
        // would find nothing: the one-node graph has no node 3.
        let other = graph_of(&[(1.0, 1.0)]);
        assert!(index.node(&other, NodeGraphNodeId { inner: 3 }).is_none());
    }

    /// The graph nodes that have DOM in a render, in order, each with the
    /// reconciliation key of its wrapper.
    fn node_keys(dom: &Dom) -> Vec<(u64, Option<u64>)> {
        dom.children.as_ref()[0].children.as_ref()[1]
            .children
            .as_ref()
            .iter()
            .filter_map(|wrapper| {
                let mut data = wrapper.children.as_ref().first()?.root.get_dataset()?.clone();
                let id = data.downcast_ref::<NodeLocalDataset>()?.node_id.inner;
                Some((id, wrapper.root.get_key()))
            })
            .collect()
    }

    /// As [`node_keys`] for the connections: the node a wire leaves, and the
    /// key of the wire's wrapper.
    fn connection_keys(dom: &Dom) -> Vec<(u64, Option<u64>)> {
        dom.children.as_ref()[0].children.as_ref()[0]
            .children
            .as_ref()
            .iter()
            .filter_map(|wrapper| {
                let mut data = wrapper.children.as_ref().first()?.root.get_dataset()?.clone();
                let out = data
                    .downcast_ref::<ConnectionLocalDataset>()?
                    .out_node_id
                    .inner;
                Some((out, wrapper.root.get_key()))
            })
            .collect()
    }

    /// How many of `keys` are set and unlike every other.
    fn distinct(keys: &[(u64, Option<u64>)]) -> usize {
        keys.iter()
            .filter_map(|k| k.1)
            .collect::<std::collections::BTreeSet<u64>>()
            .len()
    }

    /// A3-solver-35g. Nothing of a graph's DOM had a key, so a node was known
    /// by its place among the nodes that have DOM - and after a pan another
    /// graph node stands at that place: it took over the old one's state and
    /// the `transform` the pan had written on it. The wrapper of a node (and
    /// of a connection) carries a key made of the node's id (the wire's two
    /// ports).
    ///
    /// The column at the offset 0 has DOM for its nodes 1..=19, 1000 px up
    /// for the nodes 8..=42: node 8 is the first there and the eighth here.
    /// Twelve nodes are in both renders, each with one key in both; no two
    /// nodes of a render share a key; the same for the wires.
    ///
    /// Mutation: no `with_key` on the wrapper (every key `None`), or a key
    /// that takes the node's place or the graph's offset in, fails.
    #[test]
    fn a_node_and_a_wire_keep_their_key_from_render_to_render() {
        let g = column(60);
        let here = g.clone().dom_in_view(VIEW);
        let there = panned(&g, 0.0, -1000.0).dom_in_view(VIEW);
        for (what, a, b) in [
            ("node", node_keys(&here), node_keys(&there)),
            ("wire", connection_keys(&here), connection_keys(&there)),
        ] {
            assert!(
                a.len() > 5 && b.len() > 5 && a[0].0 != b[0].0,
                "harness ({what}s): the two renders show other parts of the column: {} and {}",
                a.len(),
                b.len()
            );
            assert_eq!(distinct(&a), a.len(), "every {what} of a render has a key of its own");
            assert_eq!(distinct(&b), b.len(), "every {what} of a render has a key of its own");
            let in_both: Vec<(Option<u64>, Option<u64>)> = a
                .iter()
                .filter_map(|(id, key)| {
                    let other = b.iter().find(|(other_id, _)| other_id == id)?;
                    Some((*key, other.1))
                })
                .collect();
            assert!(
                in_both.len() > 5,
                "harness ({what}s): {} are in both renders",
                in_both.len()
            );
            assert!(
                in_both.iter().all(|(one, other)| one == other),
                "a {what} has another key in another render: {in_both:?}"
            );
        }
        // A node's key is not a wire's.
        let nodes = node_keys(&here);
        let wires = connection_keys(&here);
        assert!(nodes.iter().all(|n| wires.iter().all(|w| w.1 != n.1)));
    }

    /// The properties a node of the DOM declares itself, in the order it
    /// declares them in.
    fn declared(node: &Dom) -> Vec<&CssProperty> {
        node.root
            .get_style()
            .rules
            .as_ref()
            .iter()
            .flat_map(|rule| rule.declarations.as_ref().iter())
            .filter_map(|declaration| match declaration {
                azul_css::css::CssDeclaration::Static(property) => Some(property),
                _ => None,
            })
            .collect()
    }

    /// How many box shadows the nodes of `dom` declare by a heap box.
    fn boxed_shadows(dom: &Dom) -> usize {
        let own = declared(dom)
            .into_iter()
            .filter(|property| match property {
                CssProperty::BoxShadowLeft(shadow)
                | CssProperty::BoxShadowRight(shadow)
                | CssProperty::BoxShadowTop(shadow)
                | CssProperty::BoxShadowBottom(shadow) => {
                    matches!(shadow.get_property(), Some(BoxOrStatic::Boxed(_)))
                }
                _ => false,
            })
            .count();
        own + dom
            .children
            .as_ref()
            .iter()
            .map(boxed_shadows)
            .sum::<usize>()
    }

    /// A3-solver-35h. The box of every node listed its 27 constant
    /// properties one by one per render, four of them shadows in a heap box
    /// each (an allocation per shadow per node, and again for every copy of
    /// the property the cascade makes). The constants are one `const` slice,
    /// the shadows references into it.
    ///
    /// Counted: the box shadows a render declares by a heap box - none, for
    /// 8 nodes (32 before). And the box declares what it declared, in the
    /// order it declared it in: the 27 constants, its transform, its width.
    ///
    /// Mutation: `BoxOrStatic::heap(..)` for a shadow of
    /// `NODE_BOX_PROPERTIES` cannot be written in a `const`; a shadow boxed
    /// where the list is made counts 1 per node. The transform pushed after
    /// the width, or a constant moved, fails the order.
    #[test]
    fn the_box_of_a_node_declares_its_constants_from_one_slice_and_boxes_no_shadow() {
        type T = CssPropertyType;
        let dom = column(8).dom_in_view(VIEW);
        assert_eq!(with_dom(&dom), (8, 7), "harness: the whole column has DOM");
        assert_eq!(boxed_shadows(&dom), 0, "box shadows of a render in a heap box each");
        // graph box > nodes container > the first node's wrapper > its box
        let node_box = &dom.children.as_ref()[0].children.as_ref()[1].children.as_ref()[0]
            .children
            .as_ref()[0];
        let order: Vec<CssPropertyType> =
            declared(node_box).iter().map(|p| p.get_type()).collect();
        assert_eq!(
            order,
            vec![
                T::OverflowX,
                T::Position,
                T::OverflowY,
                T::BackgroundContent,
                T::BorderTopColor,
                T::BorderRightColor,
                T::BorderLeftColor,
                T::BorderBottomColor,
                T::BorderTopStyle,
                T::BorderRightStyle,
                T::BorderLeftStyle,
                T::BorderBottomStyle,
                T::BorderTopWidth,
                T::BorderRightWidth,
                T::BorderLeftWidth,
                T::BorderBottomWidth,
                T::BoxShadowLeft,
                T::BoxShadowRight,
                T::BoxShadowTop,
                T::BoxShadowBottom,
                T::TextColor,
                T::Display,
                T::FontFamily,
                T::PaddingTop,
                T::PaddingBottom,
                T::PaddingLeft,
                T::PaddingRight,
                T::Transform,
                T::BoxSizing,
                T::Width,
            ],
            "the properties of a node's box, in the order of the cascade"
        );
        // The values: the first node of the column stands at (100, 200), and
        // its shadows are what they were (a shadow equals by value).
        let properties = declared(node_box);
        assert_eq!(
            *properties[27],
            CssProperty::Transform(StyleTransformVecValue::Exact(
                vec![StyleTransform::Translate(StyleTransformTranslate2D {
                    x: PixelValue::px(100.0),
                    y: PixelValue::px(200.0),
                })]
                .into()
            ))
        );
        assert_eq!(
            *properties[16],
            CssProperty::BoxShadowLeft(StyleBoxShadowValue::Exact(BoxOrStatic::heap(
                StyleBoxShadow {
                    offset_x: PixelValueNoPercent {
                        inner: PixelValue::const_px(0)
                    },
                    offset_y: PixelValueNoPercent {
                        inner: PixelValue::const_px(0)
                    },
                    color: ColorU {
                        r: 0,
                        g: 131,
                        b: 176,
                        a: 119,
                    },
                    blur_radius: PixelValueNoPercent {
                        inner: PixelValue::const_px(3),
                    },
                    spread_radius: PixelValueNoPercent {
                        inner: PixelValue::const_px(0),
                    },
                    clip_mode: BoxShadowClipMode::Outset,
                }
            )))
        );
    }

    /// The `transform` a node of the DOM declares itself, as a list.
    fn transform_of(node: &Dom) -> Option<Vec<StyleTransform>> {
        declared(node).into_iter().find_map(|property| match property {
            CssProperty::Transform(StyleTransformVecValue::Exact(list)) => {
                Some(list.as_ref().to_vec())
            }
            _ => None,
        })
    }

    /// `translate(x, y)` as one function of a transform list.
    fn shift(x: f32, y: f32) -> StyleTransform {
        StyleTransform::Translate(StyleTransformTranslate2D {
            x: PixelValue::px(x),
            y: PixelValue::px(y),
        })
    }

    /// A3-solver-35b, the builder. The graph's offset is declared once per container -
    /// the wires' and the nodes' - and a node box and a wire stand in the graph's own
    /// coordinates; with the offset on the boxes (`AZ_NODEGRAPH_PAN=nodes`) every box and
    /// wire declares it and the containers declare no transform.
    ///
    /// Example, offset (7, 9): node 1 at (300, 40), node 2 at (900, 400), the wire from
    /// node 1's output at (300 + 250, 40 + 71) = (550, 111). On the containers: both
    /// containers `translate(7px, 9px)`, node 1 `translate(300px, 40px)`, the wire
    /// `translate(550px, 111px)`. On the boxes: node 1 `translate(307px, 49px)`, the wire
    /// `translate(557px, 120px)`. And a graph at the offset (0, 0) declares
    /// `translate(0px, 0px)` on its containers: the frame a pan writes under is there
    /// before the first pan.
    /// Mutation: the offset left in the boxes as well (`offset_in_boxes` answering it for
    /// `Containers`) gives node 1 (307, 49) under a container at (7, 9): the offset twice.
    #[test]
    fn a_render_declares_the_offset_on_the_containers_and_the_model_on_the_boxes() {
        let mut g = graph_of(&[(300.0, 40.0), (900.0, 400.0)]);
        wire(&mut g, 1, 2);
        let g = panned(&g, 7.0, 9.0);
        // (the wires' container, the nodes' container, the box of node 1, the wire)
        let parts = |dom: &Dom| {
            let graph_box = &dom.children.as_ref()[0];
            let of_wires = &graph_box.children.as_ref()[0];
            let of_nodes = &graph_box.children.as_ref()[1];
            assert_eq!(with_dom(dom), (2, 1), "harness: two nodes and their wire have DOM");
            (
                transform_of(of_wires),
                transform_of(of_nodes),
                transform_of(&of_nodes.children.as_ref()[0].children.as_ref()[0]),
                transform_of(&of_wires.children.as_ref()[0].children.as_ref()[0])
                    .map(|list| list[0]),
            )
        };
        assert_eq!(
            parts(&g.clone().dom_in_view_as(LogicalSize::zero(), PanMode::Containers)),
            (
                Some(vec![shift(7.0, 9.0)]),
                Some(vec![shift(7.0, 9.0)]),
                Some(vec![shift(300.0, 40.0)]),
                Some(shift(550.0, 111.0)),
            ),
            "the offset on the containers"
        );
        assert_eq!(
            parts(&g.clone().dom_in_view_as(LogicalSize::zero(), PanMode::Nodes)),
            (
                None,
                None,
                Some(vec![shift(307.0, 49.0)]),
                Some(shift(557.0, 120.0)),
            ),
            "the offset on the boxes"
        );
        let at_rest = panned(&g, 0.0, 0.0).dom_in_view_as(LogicalSize::zero(), PanMode::Containers);
        let (of_wires, of_nodes, _, _) = parts(&at_rest);
        assert_eq!(
            (of_wires, of_nodes),
            (Some(vec![shift(0.0, 0.0)]), Some(vec![shift(0.0, 0.0)])),
            "a graph at rest: its containers have their frame"
        );
        // The culling reads the graph, not the DOM: the same nodes and wires have DOM
        // under either.
        let far = panned(&column(60), 0.0, -1000.0);
        assert_eq!(
            with_dom(&far.clone().dom_in_view_as(VIEW, PanMode::Containers)),
            with_dom(&far.dom_in_view_as(VIEW, PanMode::Nodes)),
        );
    }

    /// The window of the engine tests below: `g` built with its offset carried as `mode`
    /// says, in a graph box of 600 x 440 px at the window's corner, laid out at 640 x 480.
    #[cfg(feature = "cpurender")]
    fn window_of(g: &NodeGraph, mode: PanMode) -> crate::window::LayoutWindow {
        let mut page = Dom::create_body()
            .with_css("margin: 0px;")
            .with_child(g.clone().dom_in_view_as(LogicalSize::zero(), mode));
        let (css, _warnings) =
            azul_css::parser2::new_from_str(".nodegraph { width: 600px; height: 440px; }");
        let styled = azul_core::styled_dom::StyledDom::create(&mut page, css);
        let mut lw = crate::window::LayoutWindow::new(rust_fontconfig::FcFontCache::default())
            .expect("a layout window");
        let mut ws = crate::window_state::FullWindowState::default();
        ws.size.dimensions = LogicalSize::new(640.0, 480.0);
        lw.current_window_state = ws.clone();
        lw.layout_and_generate_display_list(
            styled,
            &ws,
            &azul_core::resources::RendererResources::default(),
            &crate::callbacks::ExternalSystemCallbacks::rust_internal(),
            &mut None,
        )
        .expect("the page lays out");
        lw
    }

    /// The nodes of the laid-out page that carry the class `class`, in document order.
    #[cfg(feature = "cpurender")]
    fn nodes_of_class(lw: &crate::window::LayoutWindow, class: &str) -> Vec<azul_core::dom::NodeId> {
        let nodes = lw.layout_results[&azul_core::dom::DomId::ROOT_ID]
            .styled_dom
            .node_data
            .as_container();
        (0..nodes.len())
            .map(azul_core::dom::NodeId::new)
            .filter(|n| nodes[*n].has_class(class))
            .collect()
    }

    /// The frame a backend that holds none paints of the window.
    #[cfg(feature = "cpurender")]
    fn frame_of(lw: &crate::window::LayoutWindow) -> crate::cpurender::AzulPixmap {
        let mut backend = crate::cpu_backend::CpuBackend::new();
        next_frame_of(&mut backend, lw)
    }

    /// The next frame of `backend`: the damage path after its first.
    #[cfg(feature = "cpurender")]
    fn next_frame_of(
        backend: &mut crate::cpu_backend::CpuBackend,
        lw: &crate::window::LayoutWindow,
    ) -> crate::cpurender::AzulPixmap {
        let _ = backend.render_frame(
            lw,
            &azul_core::resources::RendererResources::default(),
            640.0,
            480.0,
            1.0,
        );
        backend
            .last_frame
            .as_ref()
            .expect("harness: a frame")
            .clone_pixmap()
    }

    /// How many pixels of two frames of the window differ.
    #[cfg(feature = "cpurender")]
    fn differing(a: &crate::cpurender::AzulPixmap, b: &crate::cpurender::AzulPixmap) -> usize {
        assert_eq!((a.width, a.height), (b.width, b.height), "harness: two frames of one window");
        a.data()
            .as_chunks::<4>().0.iter()
            .zip(b.data().as_chunks::<4>().0.iter())
            .filter(|(one, other)| one != other)
            .count()
    }

    /// The node boxes (their places in `boxes`) the window is hit in at `(x, y)`, front
    /// to back, with the matrices its frames are painted with now.
    #[cfg(feature = "cpurender")]
    fn boxes_hit(
        lw: &crate::window::LayoutWindow,
        tester: &crate::headless::CpuHitTester,
        boxes: &[azul_core::dom::NodeId],
        x: f32,
        y: f32,
    ) -> Vec<usize> {
        let gpu = &lw.gpu_state_manager;
        let mut hit: Vec<usize> = tester
            .hit_test_scrolled(LogicalPosition::new(x, y), &|_, _| None, &|dom, node| {
                gpu.painted_transform_of(dom, node)
            })
            .iter()
            .filter_map(|(_, node, _)| boxes.iter().position(|b| b == node))
            .collect();
        // (a box listed for more than one of its areas counts once)
        hit.dedup();
        hit
    }

    /// The hit tester of the window as it was laid out.
    #[cfg(feature = "cpurender")]
    fn tester_of(lw: &crate::window::LayoutWindow) -> crate::headless::CpuHitTester {
        let mut tester = crate::headless::CpuHitTester::new();
        tester.rebuild_from_layout_with_gpu(&lw.layout_results, Some(&lw.gpu_state_manager));
        tester
    }

    /// Three nodes of 250 px width in a 600 x 440 graph box: (20, 30), (320, 60),
    /// (120, 260), node 1 wired to node 2.
    #[cfg(feature = "cpurender")]
    fn three_nodes() -> NodeGraph {
        let mut g = graph_of(&[(20.0, 30.0), (320.0, 60.0), (120.0, 260.0)]);
        wire(&mut g, 1, 2);
        g
    }

    /// The wire of [`three_nodes`] leaves node 1 at (270, 30 + 71 + 7) and meets node 2 at (320, 60 + 71 + 7). It is level at y = 108
    /// and 138, upright at x = 295, and 2 px thick.
    ///
    /// The label of a port is a strip of 15 px that lies over the wire and fades out to the side. The strip of node 1 covers the
    /// rows 111 to 125, the one of node 2 begins at row 141. How far they reach to the side depends on the font, so the upright
    /// piece is looked at above, between and beside them: in the rows 109, 128 and 134.
    ///
    /// Then node 2 is dragged by (15, 60). The new positions are written as transforms, and the frame has to be the same as
    /// the one of a graph that is built with node 2 at (335, 120).
    #[cfg(feature = "cpurender")]
    #[test]
    fn a_wire_is_seen_and_a_drag_paints_it_where_the_next_build_does() {
        let g = three_nodes();
        let mut lw = window_of(&g, PanMode::Containers);
        let colour = |frame: &crate::cpurender::AzulPixmap, x: usize, y: usize| {
            let at = (y * frame.width as usize + x) * 4;
            <[u8; 4]>::try_from(&frame.data()[at..at + 4]).expect("a pixel")
        };
        let at_rest = frame_of(&lw);
        for (x, y) in [(290, 108), (295, 109), (294, 128), (295, 134), (300, 138)] {
            assert_eq!(colour(&at_rest, x, y), [1, 2, 3, 255], "the wire at ({x}, {y})");
        }
        for (x, y) in [(280, 104), (290, 130), (300, 130), (310, 134)] {
            assert_ne!(colour(&at_rest, x, y), [1, 2, 3, 255], "beside the wire at ({x}, {y})");
        }

        let mut moved = g.clone();
        moved.nodes.as_mut()[1].node.position = NodeGraphNodePosition { x: 335.0, y: 120.0 };
        let (cld, rect) = drawn_connections(&moved, &GraphIndex::of(&moved))[0];
        let node_box = nodes_of_class(&lw, "node_graph_node")[1];
        let container = nodes_of_class(&lw, "nodegraph-connections-container")[0];
        let (wire_box, pieces) = {
            let hierarchy = lw.layout_results[&azul_core::dom::DomId::ROOT_ID].styled_dom.node_hierarchy.as_container();
            let first = |n: azul_core::dom::NodeId| hierarchy[n].first_child_id(n).expect("harness: a child");
            let wire_box = first(first(container));
            let pieces: Vec<_> = core::iter::successors(Some(first(wire_box)), |n| hierarchy[*n].next_sibling_id()).collect();
            (wire_box, pieces)
        };
        assert_eq!(pieces.len(), WIRE_RUNS.len());
        let to_node = CssProperty::transform(
            vec![StyleTransform::Translate(StyleTransformTranslate2D { x: PixelValue::px(335.0), y: PixelValue::px(120.0) })].into(),
        );
        let mut writes = vec![(node_box, to_node)];
        writes.extend(connection_drag_writes(&moved, &rect, PanMode::Containers).into_iter().map(|p| (wire_box, p)));
        writes.extend(pieces.into_iter().zip(wire_piece_transforms(rect.size, cld.swap_vert, cld.swap_horz)));
        for (node_id, transform) in writes {
            let tier = lw
                .apply_content_change(crate::overlay::ContentChange::NodeCss {
                    dom_id: azul_core::dom::DomId::ROOT_ID,
                    node_id,
                    props: vec![transform],
                    override_only: false,
                })
                .tier;
            assert_eq!(tier, crate::overlay::ContentDirtyTier::Paint, "a step of a drag is a value, not a layout");
        }
        let dragged = frame_of(&lw);
        assert_eq!(differing(&dragged, &frame_of(&window_of(&moved, PanMode::Containers))), 0);
        assert_eq!(colour(&dragged, 302, 138), [1, 2, 3, 255], "upright at x = 302.5 now");
    }

    /// A3-solver-35b, the picture and the hits (the CPU renderer and the hit tester, the
    /// product path: a laid-out window, its backend, its tester).
    ///
    /// The offset on the two containers is a reference frame around the frames of the
    /// node boxes. The window must be painted, pixel for pixel, and hit, node box for
    /// node box, as the window whose boxes carry the offset themselves - the way of
    /// before, which is what the eye knows.
    ///
    /// Example, offset (37, -21), the graph box at the window's corner (0, 0): node 2,
    /// at (320, 60) in the graph, is painted from (357, 39). The point (367, 49) is
    /// 10 px inside it: node 2 is hit there. The point (330, 100) is inside the place
    /// node 2 has without the offset and left of where it is painted (330 < 357), right
    /// of node 1 (57 + 250 = 307 < 330) and above node 3 (260 - 21 = 239 > 100): no
    /// node is hit there.
    /// Mutations: the containers built without their transform (the offset lost: node 2
    /// from (320, 60), the point (367, 49) above it) and the offset left in the boxes as
    /// well (twice: node 2 from (394, 18), the point left of it) each miss the first
    /// hit and paint another frame.
    #[cfg(feature = "cpurender")]
    #[test]
    fn a_graph_with_its_offset_on_the_containers_is_painted_and_hit_as_before() {
        let g = panned(&three_nodes(), 37.0, -21.0);
        let on_containers = window_of(&g, PanMode::Containers);
        let on_boxes = window_of(&g, PanMode::Nodes);
        let at_rest = window_of(&three_nodes(), PanMode::Containers);

        // The picture.
        let (painted, before, rest) =
            (frame_of(&on_containers), frame_of(&on_boxes), frame_of(&at_rest));
        assert!(
            differing(&painted, &rest) > 1000,
            "harness: the nodes are painted, and the offset moves them"
        );
        assert_eq!(
            differing(&painted, &before),
            0,
            "the offset on the containers paints another frame than the offset on the boxes"
        );

        // The hits.
        let boxes = nodes_of_class(&on_containers, "node_graph_node");
        assert_eq!(boxes.len(), 3, "harness: the three node boxes");
        assert_eq!(
            boxes,
            nodes_of_class(&on_boxes, "node_graph_node"),
            "harness: one DOM under either"
        );
        let graph_box = nodes_of_class(&on_containers, "nodegraph");
        assert_eq!(graph_box.len(), 1);
        let corner = {
            let lr = &on_containers.layout_results[&azul_core::dom::DomId::ROOT_ID];
            let index = *lr
                .layout_tree
                .dom_to_layout
                .get(&graph_box[0])
                .and_then(|v| v.first())
                .expect("the graph box is laid out");
            *lr.calculated_positions
                .get(index.index())
                .expect("the graph box has a position")
        };
        assert_eq!((corner.x, corner.y), (0.0, 0.0), "harness: the graph box at the corner");
        let (tester, tester_before) = (tester_of(&on_containers), tester_of(&on_boxes));
        assert_eq!(
            boxes_hit(&on_containers, &tester, &boxes, 367.0, 49.0),
            vec![1],
            "node 2 is hit 10 px inside where it is painted"
        );
        assert!(
            boxes_hit(&on_containers, &tester, &boxes, 330.0, 100.0).is_empty(),
            "no node is hit where node 2 stands without the offset"
        );
        let mut hit_somewhere = 0;
        for y in (4..480).step_by(12) {
            for x in (4..640).step_by(12) {
                let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
                let here = boxes_hit(&on_containers, &tester, &boxes, x, y);
                assert_eq!(
                    here,
                    boxes_hit(&on_boxes, &tester_before, &boxes, x, y),
                    "the node boxes hit at ({x}, {y})"
                );
                hit_somewhere += usize::from(!here.is_empty());
            }
        }
        assert!(hit_somewhere > 100, "harness: the lattice crosses the nodes ({hit_somewhere})");
    }

    /// A3-solver-35b, a pan without a rebuild. The graph is built and laid out at rest;
    /// the pan writes `translate(37px, -21px)` on its two containers (what
    /// `set_css_property` does after the callback: a value under each container's key,
    /// no restyle, no layout, no display list). The frame the window's backend paints
    /// next - its damage path - and the frame of a backend that holds none are the frame
    /// of the graph BUILT at that offset, and the tester made at rest hits node 2 where
    /// it is painted now.
    ///
    /// Mutation: a pan that writes one container only (the nodes') leaves the wires
    /// behind. The tier is checked per write: each of the two must be a paint, not a layout.
    #[cfg(feature = "cpurender")]
    #[test]
    fn a_pan_written_on_the_two_containers_paints_the_graph_built_at_that_offset() {
        use crate::overlay::{ContentChange, ContentDirtyTier};
        let g = three_nodes();
        let there = panned(&g, 37.0, -21.0);
        let built_there = frame_of(&window_of(&there, PanMode::Containers));

        let mut lw = window_of(&g, PanMode::Containers);
        let mut backend = crate::cpu_backend::CpuBackend::new();
        let at_rest = next_frame_of(&mut backend, &lw);
        assert!(differing(&at_rest, &built_there) > 1000, "harness: the pan moves the nodes");
        let boxes = nodes_of_class(&lw, "node_graph_node");
        let tester = tester_of(&lw);
        assert_eq!(boxes_hit(&lw, &tester, &boxes, 330.0, 100.0), vec![1], "at rest: node 2");

        let containers = [
            nodes_of_class(&lw, "nodegraph-connections-container"),
            nodes_of_class(&lw, "nodegraph-nodes-container"),
        ];
        for container in &containers {
            assert_eq!(container.len(), 1, "harness: one container of each kind");
            let tier = lw
                .apply_content_change(ContentChange::NodeCss {
                    dom_id: azul_core::dom::DomId::ROOT_ID,
                    node_id: container[0],
                    props: vec![container_transform(&there)],
                    override_only: false,
                })
                .tier;
            assert_eq!(
                tier,
                ContentDirtyTier::Paint,
                "a pan step is a value under the container's key, not a rebuild"
            );
        }

        assert_eq!(
            differing(&next_frame_of(&mut backend, &lw), &built_there),
            0,
            "the frame after the pan (the damage path) is not the graph built at the offset"
        );
        assert_eq!(
            differing(&frame_of(&lw), &built_there),
            0,
            "the panned window, painted from nothing, is not the graph built at the offset"
        );
        assert_eq!(
            boxes_hit(&lw, &tester, &boxes, 367.0, 49.0),
            vec![1],
            "after the pan node 2 is hit where it is painted"
        );
        assert!(
            boxes_hit(&lw, &tester, &boxes, 330.0, 100.0).is_empty(),
            "after the pan no node is hit where node 2 stood"
        );
    }
}

#[cfg(test)]
#[path = "node_graph_layout_test.rs"]
mod layout_tests;

#[cfg(test)]
#[path = "node_graph_a11y_test.rs"]
mod a11y_tests;
